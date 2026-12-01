//! Structured audit trail: who / when / what changed.

use anyhow::Result;
use futures::TryStreamExt;
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{document_to_json, Db};

/// Soft size cap for before/after snapshots stored on an event (bytes of JSON).
const MAX_SNAPSHOT_BYTES: usize = 48_000;

const SECRET_KEYS: &[&str] = &[
    "data",
    "password",
    "passwordHash",
    "token",
    "accessToken",
    "refreshToken",
    "secret",
    "apiKey",
    "api_key",
    "clientSecret",
    "privateKey",
    "rawKey",
    "keyHash",
    "tokenHash",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditChange {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct AuditRecord<'a> {
    pub actor_id: &'a str,
    pub actor: &'a str,
    pub action: &'a str,
    pub resource_type: &'a str,
    pub resource_id: &'a str,
    pub resource_name: &'a str,
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// Extra notes (optional); also used to seed legacy `detail`.
    pub detail: &'a str,
}

/// Redact secret-looking fields recursively.
pub fn redact_for_audit(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if SECRET_KEYS.iter().any(|s| s.eq_ignore_ascii_case(k)) {
                    out.insert(k.clone(), Value::String("[redacted]".into()));
                } else {
                    out.insert(k.clone(), redact_for_audit(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_for_audit).collect()),
        other => other.clone(),
    }
}

fn json_byte_len(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0)
}

fn maybe_truncate_snapshot(v: Value) -> Value {
    if json_byte_len(&v) <= MAX_SNAPSHOT_BYTES {
        return v;
    }
    json!({
        "_truncated": true,
        "message": "Snapshot omitted because it exceeded size limit; see changes for field-level detail.",
        "approxBytes": json_byte_len(&v),
    })
}

/// Compute field-level changes between two JSON values.
pub fn diff_values(before: Option<&Value>, after: Option<&Value>) -> Vec<AuditChange> {
    let empty = json!({});
    match (before, after) {
        (None, None) => vec![],
        (None, Some(a)) => vec![AuditChange {
            path: "".into(),
            from: None,
            to: Some(a.clone()),
        }],
        (Some(b), None) => vec![AuditChange {
            path: "".into(),
            from: Some(b.clone()),
            to: None,
        }],
        (Some(b), Some(a)) => {
            let mut changes = Vec::new();
            diff_into("", b, a, &mut changes);
            if changes.is_empty() && b != a {
                changes.push(AuditChange {
                    path: "".into(),
                    from: Some(b.clone()),
                    to: Some(a.clone()),
                });
            }
            // Prefer summarizing huge workflow node arrays.
            summarize_workflow_nodes(&mut changes, b, a);
            let _ = empty;
            changes
        }
    }
}

fn diff_into(path: &str, before: &Value, after: &Value, out: &mut Vec<AuditChange>) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::Object(bm), Value::Object(am)) => {
            let mut keys: Vec<&String> = bm.keys().chain(am.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                match (bm.get(k), am.get(k)) {
                    (Some(bv), Some(av)) => diff_into(&p, bv, av, out),
                    (Some(bv), None) => out.push(AuditChange {
                        path: p,
                        from: Some(bv.clone()),
                        to: None,
                    }),
                    (None, Some(av)) => out.push(AuditChange {
                        path: p,
                        from: None,
                        to: Some(av.clone()),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(ba), Value::Array(aa)) if path.ends_with("nodes") || path == "nodes" => {
            // Handled by summarize_workflow_nodes; still note length change if needed.
            if ba.len() != aa.len() {
                out.push(AuditChange {
                    path: format!("{path}.length"),
                    from: Some(json!(ba.len())),
                    to: Some(json!(aa.len())),
                });
            }
        }
        (Value::Array(ba), Value::Array(aa)) => {
            if ba.len() != aa.len() || ba != aa {
                // Cap large arrays in the change payload.
                let from = if ba.len() > 20 {
                    json!({ "_arrayLen": ba.len(), "_preview": ba.iter().take(5).cloned().collect::<Vec<_>>() })
                } else {
                    before.clone()
                };
                let to = if aa.len() > 20 {
                    json!({ "_arrayLen": aa.len(), "_preview": aa.iter().take(5).cloned().collect::<Vec<_>>() })
                } else {
                    after.clone()
                };
                out.push(AuditChange {
                    path: path.to_string(),
                    from: Some(from),
                    to: Some(to),
                });
            }
        }
        _ => out.push(AuditChange {
            path: path.to_string(),
            from: Some(before.clone()),
            to: Some(after.clone()),
        }),
    }
}

fn summarize_workflow_nodes(changes: &mut Vec<AuditChange>, before: &Value, after: &Value) {
    let Some(bn) = before.get("nodes").and_then(|v| v.as_array()) else {
        return;
    };
    let Some(an) = after.get("nodes").and_then(|v| v.as_array()) else {
        return;
    };
    // Remove noisy per-node deep diffs if we already have many; replace with summary.
    let node_related: Vec<_> = changes
        .iter()
        .filter(|c| c.path == "nodes" || c.path.starts_with("nodes.") || c.path == "nodes.length")
        .map(|c| c.path.clone())
        .collect();
    if node_related.is_empty() && bn == an {
        return;
    }

    let bid: std::collections::HashMap<&str, &Value> = bn
        .iter()
        .filter_map(|n| n.get("id").and_then(|i| i.as_str()).map(|id| (id, n)))
        .collect();
    let aid: std::collections::HashMap<&str, &Value> = an
        .iter()
        .filter_map(|n| n.get("id").and_then(|i| i.as_str()).map(|id| (id, n)))
        .collect();

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut updated = Vec::new();
    for (id, n) in &aid {
        if !bid.contains_key(id) {
            added.push(json!({
                "id": id,
                "name": n.get("name"),
                "type": n.get("type").or_else(|| n.get("nodeType")),
            }));
        } else if bid.get(id) != Some(n) {
            updated.push(json!({
                "id": id,
                "name": n.get("name"),
                "type": n.get("type").or_else(|| n.get("nodeType")),
            }));
        }
    }
    for (id, n) in &bid {
        if !aid.contains_key(id) {
            removed.push(json!({
                "id": id,
                "name": n.get("name"),
                "type": n.get("type").or_else(|| n.get("nodeType")),
            }));
        }
    }

    if added.is_empty() && removed.is_empty() && updated.is_empty() {
        return;
    }

    changes.retain(|c| {
        !(c.path == "nodes"
            || c.path.starts_with("nodes.")
            || c.path == "nodes.length")
    });
    changes.push(AuditChange {
        path: "nodes".into(),
        from: Some(json!({ "count": bn.len() })),
        to: Some(json!({
            "count": an.len(),
            "added": added,
            "removed": removed,
            "updated": updated,
        })),
    });
}

/// Insert a structured audit event.
pub async fn record_audit(db: &Db, rec: AuditRecord<'_>) -> Result<()> {
    let before_redacted = rec.before.as_ref().map(redact_for_audit);
    let after_redacted = rec.after.as_ref().map(redact_for_audit);
    let changes = diff_values(before_redacted.as_ref(), after_redacted.as_ref());

    let before_store = before_redacted.map(maybe_truncate_snapshot);
    let after_store = after_redacted.map(maybe_truncate_snapshot);

    let resource_label = if !rec.resource_name.is_empty() {
        rec.resource_name
    } else {
        rec.resource_id
    };

    let mut doc = doc! {
        "at": mongodb::bson::DateTime::now(),
        "actorId": rec.actor_id,
        "actor": rec.actor,
        "action": rec.action,
        "resourceType": rec.resource_type,
        "resourceId": rec.resource_id,
        "resourceName": rec.resource_name,
        // Legacy fields for older UI / filters
        "resource": resource_label,
        "detail": rec.detail,
    };

    match mongodb::bson::to_bson(&changes) {
        Ok(b) => {
            doc.insert("changes", b);
        }
        Err(e) => tracing::warn!(error = %e, action = rec.action, "audit changes bson encode failed"),
    }
    if let Some(before) = before_store {
        match mongodb::bson::to_bson(&before) {
            Ok(b) => {
                doc.insert("before", b);
            }
            Err(e) => tracing::warn!(error = %e, action = rec.action, "audit before bson encode failed"),
        }
    }
    if let Some(after) = after_store {
        match mongodb::bson::to_bson(&after) {
            Ok(b) => {
                doc.insert("after", b);
            }
            Err(e) => tracing::warn!(error = %e, action = rec.action, "audit after bson encode failed"),
        }
    }
    // UI-friendly details object
    let details = json!({
        "changes": changes,
        "detail": if rec.detail.is_empty() { Value::Null } else { Value::String(rec.detail.into()) },
    });
    match mongodb::bson::to_bson(&details) {
        Ok(b) => {
            doc.insert("details", b);
        }
        Err(e) => tracing::warn!(error = %e, action = rec.action, "audit details bson encode failed"),
    }

    db.audit_events.insert_one(doc).await?;
    Ok(())
}

/// Record an MCP `tools/call` invocation (redacted args hash only).
pub async fn record_mcp_invocation(
    db: &Db,
    actor_id: &str,
    actor: &str,
    request_id: &str,
    tool_name: &str,
    permission: &str,
    args_hash: &str,
    outcome: &str,
    result_count: Option<i64>,
    duration_ms: u64,
    error_code: Option<&str>,
    resource_id: Option<&str>,
) -> Result<()> {
    let detail = format!(
        "mcp tools/call tool={tool_name} outcome={outcome} durationMs={duration_ms}"
    );
    let after = json!({
        "requestId": request_id,
        "tool": tool_name,
        "permission": permission,
        "argumentsHash": args_hash,
        "outcome": outcome,
        "resultCount": result_count,
        "durationMs": duration_ms,
        "errorCode": error_code,
    });
    record_audit(
        db,
        AuditRecord {
            actor_id,
            actor,
            action: "mcp.tools_call",
            resource_type: "mcp_tool",
            resource_id: resource_id.unwrap_or(tool_name),
            resource_name: tool_name,
            before: None,
            after: Some(after),
            detail: &detail,
        },
    )
    .await
}

/// Convenience: record create/update/delete with JSON before/after.
pub async fn record_change(
    db: &Db,
    actor_id: &str,
    actor: &str,
    resource_type: &str,
    verb: &str,
    resource_id: &str,
    resource_name: &str,
    before: Option<Value>,
    after: Option<Value>,
) -> Result<()> {
    let action = format!("{resource_type}.{verb}");
    record_audit(
        db,
        AuditRecord {
            actor_id,
            actor,
            action: &action,
            resource_type,
            resource_id,
            resource_name,
            before,
            after,
            detail: "",
        },
    )
    .await
}

#[derive(Debug, Clone, Default)]
pub struct AuditListFilter<'a> {
    pub actor_id: Option<&'a str>,
    pub resource_type: Option<&'a str>,
    pub resource_id: Option<&'a str>,
    pub action: Option<&'a str>,
    pub limit: i64,
}

/// List audit events with Mongo filters. Returns normalized JSON values.
pub async fn list_audit_filtered(db: &Db, filter: AuditListFilter<'_>) -> Result<Vec<Value>> {
    let mut mongo_filter = Document::new();
    if let Some(aid) = filter.actor_id.map(str::trim).filter(|s| !s.is_empty()) {
        mongo_filter.insert(
            "$or",
            vec![doc! { "actorId": aid }, doc! { "actor": aid }],
        );
    }
    if let Some(rt) = filter.resource_type.map(str::trim).filter(|s| !s.is_empty()) {
        mongo_filter.insert("resourceType", rt);
    }
    if let Some(rid) = filter.resource_id.map(str::trim).filter(|s| !s.is_empty()) {
        // Match new resourceId or legacy resource containing id.
        let or_clause = vec![
            Bson::Document(doc! { "resourceId": rid }),
            Bson::Document(doc! { "resource": rid }),
            Bson::Document(doc! { "resource": { "$regex": rid, "$options": "i" } }),
        ];
        if mongo_filter.contains_key("$or") {
            // Combine with actor $or via $and
            let actor_or = mongo_filter.remove("$or").unwrap_or(Bson::Null);
            mongo_filter.insert(
                "$and",
                vec![
                    Bson::Document(doc! { "$or": actor_or }),
                    Bson::Document(doc! { "$or": or_clause }),
                ],
            );
        } else {
            mongo_filter.insert("$or", or_clause);
        }
    }
    if let Some(action) = filter.action.map(str::trim).filter(|s| !s.is_empty()) {
        mongo_filter.insert("action", action);
    }

    let limit = filter.limit.clamp(1, 5000);
    let mut cursor = db
        .audit_events
        .find(mongo_filter)
        .sort(doc! { "at": -1 })
        .limit(limit)
        .await?;
    let mut out = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        out.push(normalize_audit_event(doc)?);
    }
    Ok(out)
}

/// Normalize a raw Mongo audit document for the API/UI.
pub fn normalize_audit_event(doc: Document) -> Result<Value> {
    let mut v = document_to_json(doc)?;
    let obj = v.as_object_mut();
    if let Some(map) = obj {
        // Ensure id field
        if let Some(id) = map.get("_id").cloned() {
            map.entry("id".to_string()).or_insert(id);
        }
        // Fill resourceName / resourceId / resourceType from legacy `resource` when missing
        let resource = map
            .get("resource")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if map
            .get("resourceId")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .is_empty()
            && !resource.is_empty()
        {
            map.insert("resourceId".into(), Value::String(resource.clone()));
        }
        if map
            .get("resourceName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .is_empty()
            && !resource.is_empty()
        {
            map.insert("resourceName".into(), Value::String(resource));
        }
        if map
            .get("resourceType")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .is_empty()
        {
            let action = map.get("action").and_then(|x| x.as_str()).unwrap_or("");
            let rt = action.split('.').next().unwrap_or("unknown");
            map.insert("resourceType".into(), Value::String(rt.into()));
        }
        // Prefer details object; build from changes/before/after if needed
        if map.get("details").is_none() || map.get("details").map(|d| d.is_null()).unwrap_or(true) {
            let mut details = serde_json::Map::new();
            if let Some(c) = map.get("changes").cloned() {
                details.insert("changes".into(), c);
            }
            if let Some(d) = map.get("detail").cloned() {
                if !d.is_null() && d.as_str().map(|s| !s.is_empty()).unwrap_or(true) {
                    details.insert("detail".into(), d);
                }
            }
            if !details.is_empty() {
                map.insert("details".into(), Value::Object(details));
            }
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secret_keys() {
        let v = json!({ "name": "x", "data": "secret", "nested": { "password": "p" } });
        let r = redact_for_audit(&v);
        assert_eq!(r["data"], "[redacted]");
        assert_eq!(r["nested"]["password"], "[redacted]");
        assert_eq!(r["name"], "x");
    }

    #[test]
    fn diffs_objects() {
        let b = json!({ "a": 1, "b": "old" });
        let a = json!({ "a": 1, "b": "new", "c": true });
        let ch = diff_values(Some(&b), Some(&a));
        assert!(ch.iter().any(|c| c.path == "b"));
        assert!(ch.iter().any(|c| c.path == "c"));
    }

    #[test]
    fn summarizes_workflow_nodes() {
        let b = json!({
            "name": "wf",
            "nodes": [
                { "id": "1", "name": "A", "type": "manual" },
                { "id": "2", "name": "B", "type": "http" }
            ]
        });
        let a = json!({
            "name": "wf",
            "nodes": [
                { "id": "1", "name": "A2", "type": "manual" },
                { "id": "3", "name": "C", "type": "code" }
            ]
        });
        let ch = diff_values(Some(&b), Some(&a));
        let nodes = ch.iter().find(|c| c.path == "nodes").expect("nodes change");
        let to = nodes.to.as_ref().unwrap();
        assert_eq!(to["added"].as_array().unwrap().len(), 1);
        assert_eq!(to["removed"].as_array().unwrap().len(), 1);
        assert_eq!(to["updated"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn normalize_fills_legacy_fields() {
        let doc = doc! {
            "at": "2026-01-01T00:00:00Z",
            "actorId": "admin",
            "actor": "admin",
            "action": "workflow.update",
            "resource": "abc-123",
            "detail": "",
            "changes": [{"path": "name", "from": "Old", "to": "New"}],
        };
        let v = normalize_audit_event(doc).expect("normalize");
        assert_eq!(v["resourceId"], "abc-123");
        assert_eq!(v["resourceName"], "abc-123");
        assert_eq!(v["resourceType"], "workflow");
        assert!(v["details"]["changes"].as_array().unwrap().len() == 1);
    }

    #[test]
    fn create_diff_has_after_only() {
        let after = json!({ "name": "x", "role": "editor" });
        let ch = diff_values(None, Some(&after));
        assert_eq!(ch.len(), 1);
        assert!(ch[0].from.is_none());
        assert_eq!(ch[0].to.as_ref().unwrap()["name"], "x");
    }
}
