use anyhow::{anyhow, Result};
use botflow_storage::{self as storage};
use botflow_workflow_model::WorkflowDoc;
use serde_json::{json, Map, Value};
use std::time::Duration;

use crate::AppState;

/// Find a Respond-to-API item (`{ respond: true, … }` or `{ statusCode, body }`) inside a
/// run output and return the message response `{ status, body }`. Returns `None` when the
/// output has no Respond item.
fn respond_message_value(v: &Value) -> Option<Value> {
    fn find(v: &Value, depth: usize) -> Option<&Map<String, Value>> {
        if depth > 4 {
            return None;
        }
        match v {
            Value::Array(items) => items.iter().rev().find_map(|x| find(x, depth + 1)),
            Value::Object(map) => {
                if (map.contains_key("statusCode") && map.contains_key("body"))
                    || map.get("respond").and_then(|r| r.as_bool()) == Some(true)
                {
                    return Some(map);
                }
                ["outputs", "main", "items", "output", "json"]
                    .iter()
                    .find_map(|k| map.get(*k).and_then(|c| find(c, depth + 1)))
            }
            _ => None,
        }
    }
    find(v, 0).map(|m| {
        let status = m
            .get("status")
            .or_else(|| m.get("statusCode"))
            .cloned()
            .unwrap_or_else(|| json!(200));
        let body = m.get("body").cloned().unwrap_or(Value::Null);
        json!({ "status": status, "body": body })
    })
}

#[cfg(test)]
mod respond_message_tests {
    use super::*;

    #[test]
    fn returns_status_and_body_of_respond_item() {
        let v = json!([{
            "respond": true,
            "status": 200,
            "statusCode": 200,
            "body": [{ "client_ref": "a" }]
        }]);
        assert_eq!(
            respond_message_value(&v),
            Some(json!({ "status": 200, "body": [{ "client_ref": "a" }] }))
        );
    }

    #[test]
    fn finds_respond_under_outputs() {
        let v = json!({ "outputs": [{ "items": [{ "respond": true, "body": { "x": 1 } }] }] });
        assert_eq!(
            respond_message_value(&v),
            Some(json!({ "status": 200, "body": { "x": 1 } }))
        );
    }

    #[test]
    fn non_respond_output_is_none() {
        assert_eq!(respond_message_value(&json!({ "rows": [{ "a": 1 }] })), None);
    }
}

const NODE_SCHEMAS_JSON: &str = include_str!("../../desktop/assets/node-schemas.json");

impl AppState {
    pub async fn get_mcp_settings(&self) -> Result<Value> {
        let raw = storage::get_mcp_settings_raw(&self.db).await?;
        let enabled = raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let workflows = self.list_workflows().await?;
        let all: Vec<Value> = workflows.iter().map(workflow_mcp_summary).collect();
        Ok(json!({
            "enabled": enabled,
            "serverPath": "/mcp-server/http",
            "workflows": all,
            "permissionModel": "inherited",
            "permissionNotes": [
                "MCP inherits the authenticated user or API Integration client's roles — there is no separate mcp.invoke grant.",
                "Auth: Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password (from Settings → API Integration).",
                "workflows.read → search_workflows, get_workflow_details, list_api_projects, get_api_project, list_variables (keys only), list_credentials, list_node_types, get_node_schema",
                "workflows.write → create/update_workflow, create/update_api_project, create_api_endpoints (any runtime-ready steps)",
                "credentials.manage → bind_credential (also requires workflows.write)",
                "execute → execute_workflow (Mapping access type mcp + allowlist on the user/API client; unscoped principals need execute only)",
                "execute.sql / execute.sql.write → MCP workflows containing pure SQL / mutating SQL",
                "api.invoke → call published API projects including Data Api (same as /apis/{slug}; branch ACL per call)",
                "settings.manage → Context preferences; list_variables values; list_api_clients; upsert/delete variables",
                "allowThirdPartyEgress defaults false — opt in before sending tool results to external model hosts"
            ],
            "toolRegistry": crate::mcp_capability::builtin_tool_specs()
                .into_iter()
                .map(|t| json!({
                    "name": t.name,
                    "permission": t.permission,
                    "risk": t.risk,
                    "egress": t.egress,
                    "defaultEnabled": t.default_enabled,
                    "timeoutMs": t.timeout_ms
                }))
                .collect::<Vec<_>>(),
            "corsOrigins": raw.get("corsOrigins").cloned().unwrap_or(json!([])),
            "rateLimitPerMinute": raw.get("rateLimitPerMinute").cloned().unwrap_or(json!(60)),
            "tools": raw.get("tools").cloned().unwrap_or(json!({})),
            "allowThirdPartyEgress": raw.get("allowThirdPartyEgress").cloned().unwrap_or(json!(false)),
        }))
    }

    pub async fn update_mcp_settings(&self, patch: Value) -> Result<Value> {
        let mut current = storage::get_mcp_settings_raw(&self.db).await?;
        if let Some(enabled) = patch.get("enabled").and_then(|v| v.as_bool()) {
            if let Some(obj) = current.as_object_mut() {
                obj.insert("enabled".into(), json!(enabled));
            }
        }
        let _ = storage::save_mcp_settings_raw(&self.db, current).await?;
        self.get_mcp_settings().await
    }

    pub async fn mcp_is_enabled(&self) -> Result<bool> {
        let raw = storage::get_mcp_settings_raw(&self.db).await?;
        Ok(raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub async fn set_workflow_available_in_mcp(
        &self,
        id: &str,
        available: bool,
        actor_id: &str,
        actor: &str,
    ) -> Result<Option<WorkflowDoc>> {
        if available {
            if let Some(wf) = self.get_workflow(id).await? {
                let risk = crate::mcp_capability::workflow_sql_risk(&wf.nodes);
                tracing::info!(
                    workflow_id = %id,
                    sql_risk = %risk,
                    "marking workflow availableInMcp"
                );
            }
        }
        self.patch_workflow_as(
            id,
            json!({ "availableInMcp": available }),
            actor_id,
            actor,
        )
        .await
    }

    /// Preview search — workflows the caller can list (permission gated at the MCP route).
    pub async fn mcp_search_workflows(&self, query: Option<&str>, limit: usize) -> Result<Value> {
        let q = query.unwrap_or("").trim().to_lowercase();
        let rows: Vec<Value> = self
            .list_workflows()
            .await?
            .into_iter()
            .filter(|w| {
                if q.is_empty() {
                    return true;
                }
                let name = w.name.to_lowercase();
                let id = w.id.as_deref().unwrap_or("").to_lowercase();
                let desc = w.description.as_deref().unwrap_or("").to_lowercase();
                name.contains(&q) || id.contains(&q) || desc.contains(&q)
            })
            .take(limit.max(1).min(100))
            .map(|w| {
                json!({
                    "id": w.id,
                    "name": w.name,
                    "description": w.description,
                    "availableInMCP": w.available_in_mcp.unwrap_or(false),
                    "enabled": w.enabled,
                    "tags": w.tags,
                    "apiProjectId": w.api_project_id,
                    "kind": w.kind,
                })
            })
            .collect();
        let count = rows.len();
        Ok(json!({ "data": rows, "count": count }))
    }

    pub async fn mcp_get_workflow_details(&self, id: &str) -> Result<Value> {
        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let triggers: Vec<Value> = wf
            .nodes
            .iter()
            .filter(|n| is_trigger_type(&n.node_type))
            .map(|n| {
                json!({
                    "id": n.id,
                    "name": n.name,
                    "type": n.node_type,
                })
            })
            .collect();
        Ok(json!({
            "workflow": {
                "id": wf.id,
                "name": wf.name,
                "description": wf.description,
                "enabled": wf.enabled,
                "availableInMCP": wf.available_in_mcp.unwrap_or(false),
                "tags": wf.tags,
                "nodeCount": wf.nodes.len(),
                "triggers": triggers,
                "nodes": wf.nodes.iter().map(|n| json!({
                    "id": n.id,
                    "name": n.name,
                    "type": n.node_type,
                    "parameters": n.parameters,
                })).collect::<Vec<_>>(),
                "edges": wf.edges,
            }
        }))
    }

    pub async fn mcp_execute_workflow(&self, id: &str, input: Value) -> Result<Value> {
        self.mcp_execute_workflow_for(id, input, &[], None)
            .await
    }

    /// Execute a workflow over MCP with optional permission checks for SQL risk.
    /// Callers with project mappings must already pass Mapping (`mcp` access type +
    /// allowlist) at the MCP route; unscoped principals only need `execute`.
    pub async fn mcp_execute_workflow_for(
        &self,
        id: &str,
        input: Value,
        caller_permissions: &[String],
        max_output_bytes: Option<usize>,
    ) -> Result<Value> {
        use crate::mcp_capability::{
            with_mcp_trigger, workflow_sql_risk, TRIGGER_MCP,
        };
        use botflow_storage::permissions_include;

        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        if !wf.enabled {
            return Err(anyhow!("workflow is disabled"));
        }

        let risk = workflow_sql_risk(&wf.nodes);
        let has_star = permissions_include(caller_permissions, "*");
        if risk
            .get("requiresExecuteSqlWrite")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && !(has_star || permissions_include(caller_permissions, "execute.sql.write"))
        {
            return Err(anyhow!(
                "workflow contains mutating SQL; requires execute.sql.write permission"
            ));
        }
        if risk
            .get("requiresExecuteSql")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && !(has_star
                || permissions_include(caller_permissions, "execute.sql")
                || permissions_include(caller_permissions, "execute.sql.write"))
        {
            return Err(anyhow!(
                "workflow contains pure SQL nodes; requires execute.sql permission (prefer stored-procedure nodes for MCP)"
            ));
        }

        let input = with_mcp_trigger(input);
        let _ = TRIGGER_MCP;
        let run = self
            .run_workflow_and_wait(id, input, Duration::from_secs(120))
            .await?;

        // Respond to API output is wrapped as `{ respond, status, statusCode, body }`.
        // MCP callers get the message response `{ status, body }` (HTTP status + payload).
        let mut output = run
            .output
            .as_ref()
            .and_then(respond_message_value)
            .or_else(|| {
                run.node_states
                    .iter()
                    .rev()
                    .find_map(|n| n.output.as_ref().and_then(respond_message_value))
            })
            .or_else(|| run.output.clone());
        if let Some(max) = max_output_bytes {
            if let Some(ref out) = output {
                let bytes = serde_json::to_vec(out).map(|b| b.len()).unwrap_or(0);
                if bytes > max {
                    output = Some(json!({
                        "_truncated": true,
                        "message": "Output omitted because it exceeded the MCP size limit",
                        "approxBytes": bytes,
                        "dataStatus": "partial"
                    }));
                }
            }
        }

        Ok(json!({
            "executionId": run.id,
            "status": run.status,
            "finishedAt": run.finished_at,
            "error": run.error.as_ref().map(|e| crate::mcp_capability::safe_error_message(e)),
            "output": output,
            "sqlRisk": risk,
            "dataStatus": "complete",
            "trigger": "mcp"
        }))
    }

    pub async fn mcp_create_workflow(
        &self,
        name: &str,
        workflow: Option<Value>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let name = name.trim();
        let name = if name.is_empty() { "My workflow" } else { name };
        let mut seed: WorkflowDoc = if let Some(raw) = workflow {
            let mut base: WorkflowDoc = serde_json::from_value(json!({ "name": name }))
                .unwrap_or_else(|_| {
                    serde_json::from_value(json!({ "name": "My workflow" }))
                        .expect("minimal workflow")
                });
            if let Ok(partial) = serde_json::from_value::<WorkflowDoc>(raw.clone()) {
                base = partial;
                if base.name.trim().is_empty() {
                    base.name = name.to_string();
                }
            } else if let Some(obj) = raw.as_object() {
                if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
                    base.name = n.to_string();
                }
                if let Ok(nodes) =
                    serde_json::from_value(obj.get("nodes").cloned().unwrap_or(json!([])))
                {
                    base.nodes = nodes;
                }
                if let Ok(edges) =
                    serde_json::from_value(obj.get("edges").cloned().unwrap_or(json!([])))
                {
                    base.edges = edges;
                }
            }
            base
        } else {
            serde_json::from_value(json!({ "name": name })).unwrap_or_else(|_| {
                serde_json::from_value(json!({ "name": "My workflow" })).expect("minimal workflow")
            })
        };
        if seed.name.trim().is_empty() {
            seed.name = "My workflow".into();
        }
        let saved = self.create_workflow_as(seed, actor_id, actor).await?;
        Ok(json!({
            "ok": true,
            "workflowId": saved.id,
            "name": saved.name,
            "nodeCount": saved.nodes.len(),
        }))
    }

    pub async fn mcp_update_workflow(
        &self,
        id: &str,
        patch: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let existing = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let mut base = serde_json::to_value(&existing)?;
        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                if k == "_id" || k == "id" {
                    continue;
                }
                // Slim node patches (no position) from get_workflow_details used to wipe layout /
                // fail deserialize. Merge by node id + deep-merge parameters instead.
                if k == "nodes" {
                    if merge_workflow_nodes_patch(&mut base, v) {
                        continue;
                    }
                }
                base[k] = v.clone();
            }
        }
        if let Some(wid) = &existing.id {
            base["_id"] = json!(wid);
        }
        let mut wf: WorkflowDoc = serde_json::from_value(base)?;
        wf.id = existing.id.clone();
        let saved = self
            .update_workflow_as(id, wf, actor_id, actor)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        Ok(json!({
            "ok": true,
            "workflowId": saved.id,
            "name": saved.name,
            "nodeCount": saved.nodes.len(),
            "edgeCount": saved.edges.len(),
            "enabled": saved.enabled,
        }))
    }

    pub async fn mcp_create_api_project(
        &self,
        name: &str,
        slug: Option<&str>,
        version: Option<&str>,
        description: Option<&str>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let project = self
            .create_api_project_as(name, slug, version, description, actor_id, actor)
            .await?;
        let id = project
            .get("_id")
            .or_else(|| project.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(json!({
            "ok": true,
            "apiProjectId": id,
            "project": project,
        }))
    }

    pub async fn mcp_update_api_project(
        &self,
        id: &str,
        patch: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let project = self
            .update_api_project_as(id, patch, actor_id, actor)
            .await?;
        Ok(json!({
            "ok": true,
            "apiProjectId": id,
            "project": project,
        }))
    }

    pub async fn mcp_list_api_projects(&self, query: Option<&str>, limit: usize) -> Result<Value> {
        let q = query.unwrap_or("").trim().to_lowercase();
        let projects: Vec<Value> = storage::list_api_projects(&self.db)
            .await?
            .into_iter()
            .filter(|p| {
                if q.is_empty() {
                    return true;
                }
                let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let slug = p.get("slug").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let id = p
                    .get("_id")
                    .or_else(|| p.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                let desc = p
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                name.contains(&q) || slug.contains(&q) || id.contains(&q) || desc.contains(&q)
            })
            .take(limit.max(1).min(100))
            .collect();
        let count = projects.len();
        Ok(json!({ "projects": projects, "count": count }))
    }

    pub async fn mcp_get_api_project(&self, id: &str) -> Result<Value> {
        let project = storage::get_api_project(&self.db, id)
            .await?
            .ok_or_else(|| anyhow!("API project not found"))?;
        let endpoints = storage::list_api_endpoints_for_project(&self.db, id).await?;
        let workflows = storage::list_api_endpoint_workflows(&self.db, id).await?;
        let workflow_summaries: Vec<Value> = workflows
            .iter()
            .map(|w| {
                json!({
                    "id": w.id,
                    "name": w.name,
                    "enabled": w.enabled,
                    "kind": w.kind,
                })
            })
            .collect();
        Ok(json!({
            "project": project,
            "endpoints": endpoints,
            "workflows": workflow_summaries,
            "endpointCount": endpoints.len(),
        }))
    }

    pub async fn mcp_create_api_endpoints(
        &self,
        api_project_id: &str,
        endpoints: &[Value],
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        if endpoints.is_empty() {
            return Err(anyhow!("endpoints array is required and must not be empty"));
        }
        // Ensure project exists up front
        let _ = storage::get_api_project(&self.db, api_project_id)
            .await?
            .ok_or_else(|| anyhow!("API project not found"))?;
        let mut created = Vec::new();
        let mut errors = Vec::new();
        for (i, ep) in endpoints.iter().enumerate() {
            match self
                .create_api_endpoint_as(api_project_id, ep, actor_id, actor)
                .await
            {
                Ok(wf) => {
                    let step_types: Vec<String> = wf
                        .nodes
                        .iter()
                        .filter(|n| n.node_type != "apiEndpoint" && n.node_type != "apiRespond")
                        .map(|n| n.node_type.clone())
                        .collect();
                    let mut row = json!({
                        "index": i,
                        "workflowId": wf.id,
                        "name": wf.name,
                        "path": ep.get("path"),
                        "method": ep.get("method").cloned().unwrap_or(json!("GET")),
                        "stepTypes": step_types,
                        "nodeCount": wf.nodes.len(),
                    });
                    if !ep
                        .get("steps")
                        .or_else(|| ep.get("nodes"))
                        .and_then(|v| v.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false)
                    {
                        row["warning"] = json!(
                            "No steps provided — only API Endpoint → Respond was created. Pass steps with any runtime-ready types from list_node_types (httpRequest, mssql, dynamics, set, if, …)."
                        );
                    }
                    created.push(row);
                }
                Err(e) => {
                    errors.push(json!({
                        "index": i,
                        "path": ep.get("path"),
                        "method": ep.get("method"),
                        "error": e.to_string(),
                    }));
                }
            }
        }
        Ok(json!({
            "ok": errors.is_empty(),
            "apiProjectId": api_project_id,
            "created": created,
            "createdCount": created.len(),
            "errors": errors,
        }))
    }

    pub async fn mcp_list_node_types(&self, include_stubs: bool) -> Result<Value> {
        let nodes: Vec<Value> = self
            .registry
            .list_metadata()
            .into_iter()
            .filter(|m| include_stubs || botflow_nodes_core::is_runtime_ready(&m.type_name))
            .map(|m| {
                let ready = botflow_nodes_core::is_runtime_ready(&m.type_name);
                json!({
                    "type": m.type_name,
                    "label": m.display_name,
                    "category": m.category,
                    "description": m.description,
                    "isTrigger": m.is_trigger,
                    "runtimeReady": ready,
                    "isAi": botflow_nodes_core::is_ai_node(&m.type_name),
                })
            })
            .collect();
        Ok(json!({ "nodes": nodes, "readyOnly": !include_stubs }))
    }

    pub async fn mcp_get_node_schema(&self, type_name: &str) -> Result<Value> {
        let ty = type_name.trim();
        if ty.is_empty() {
            return Err(anyhow!("type is required"));
        }
        let schemas: Value =
            serde_json::from_str(NODE_SCHEMAS_JSON).unwrap_or_else(|_| json!({}));
        match schemas.get(ty) {
            Some(s) => Ok(json!({ "type": ty, "schema": s })),
            None => Ok(json!({
                "type": ty,
                "schema": null,
                "note": "No UI schema for this type; use registry defaults / known parameters.",
                "runtimeReady": botflow_nodes_core::is_runtime_ready(ty),
            })),
        }
    }

    /// List instance variables. Values are included only when `include_values` is true
    /// (callers must have `settings.manage`); otherwise only id/key/ref metadata is returned.
    pub async fn mcp_list_variables(&self, include_values: bool) -> Result<Value> {
        let vars = storage::list_variables(&self.db).await?;
        let variables: Vec<Value> = vars
            .iter()
            .map(|v| {
                if include_values {
                    json!({
                        "id": v.id,
                        "key": v.key,
                        "value": v.value,
                        "ref": format!("$vars.{}", v.key),
                    })
                } else {
                    json!({
                        "id": v.id,
                        "key": v.key,
                        "ref": format!("$vars.{}", v.key),
                        "valueRedacted": true,
                    })
                }
            })
            .collect();
        let count = variables.len();
        Ok(json!({
            "variables": variables,
            "count": count,
            "valuesIncluded": include_values,
        }))
    }

    pub async fn mcp_upsert_variable(
        &self,
        key: &str,
        value: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let key = key.trim();
        if key.is_empty() {
            return Err(anyhow!("key is required"));
        }
        let key = key.strip_prefix("$vars.").unwrap_or(key).to_string();
        let before = storage::list_variables(&self.db)
            .await?
            .into_iter()
            .find(|v| v.key == key)
            .and_then(|v| serde_json::to_value(v).ok());
        let verb = if before.is_some() { "update" } else { "create" };
        let doc = storage::VariableDoc {
            id: None,
            key: key.clone(),
            value,
        };
        let saved = storage::upsert_variable(&self.db, doc).await?;
        let after = serde_json::to_value(&saved).unwrap_or_else(|_| json!({ "key": key }));
        let rid = saved.id.clone().unwrap_or_else(|| saved.key.clone());
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "variable",
            verb,
            &rid,
            &saved.key,
            before,
            Some(after),
        )
        .await;
        Ok(json!({
            "ok": true,
            "variable": saved,
            "ref": format!("$vars.{}", saved.key),
        }))
    }

    pub async fn mcp_delete_variable(
        &self,
        id_or_key: &str,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let id_or_key = id_or_key.trim().strip_prefix("$vars.").unwrap_or(id_or_key.trim());
        if id_or_key.is_empty() {
            return Err(anyhow!("variableId or key is required"));
        }
        let vars = storage::list_variables(&self.db).await?;
        let found = vars.into_iter().find(|v| {
            v.id.as_deref() == Some(id_or_key) || v.key == id_or_key
        });
        let Some(found) = found else {
            return Err(anyhow!("variable not found"));
        };
        let delete_id = found
            .id
            .clone()
            .unwrap_or_else(|| found.key.clone());
        let before = serde_json::to_value(&found).ok();
        let ok = storage::delete_variable(&self.db, &delete_id).await?;
        if !ok {
            return Err(anyhow!("variable not found"));
        }
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "variable",
            "delete",
            &delete_id,
            &found.key,
            before,
            None,
        )
        .await;
        Ok(json!({
            "ok": true,
            "deleted": true,
            "key": found.key,
            "ref": format!("$vars.{}", found.key),
        }))
    }

    pub async fn mcp_list_credentials(&self, query: Option<&str>) -> Result<Value> {
        let q = query.unwrap_or("").trim().to_lowercase();
        let credentials: Vec<Value> = storage::list_credentials(&self.db)
            .await?
            .into_iter()
            .filter(|c| {
                if q.is_empty() {
                    return true;
                }
                let name = c.name.to_lowercase();
                let ty = c.cred_type.to_lowercase();
                let id = c.id.as_deref().unwrap_or("").to_lowercase();
                name.contains(&q) || ty.contains(&q) || id.contains(&q)
            })
            .map(|c| {
                json!({
                    "id": c.id.clone().unwrap_or_default(),
                    "name": c.name,
                    "type": c.cred_type,
                })
            })
            .collect();
        let count = credentials.len();
        Ok(json!({ "credentials": credentials, "count": count }))
    }

    /// All API Integration clients (never returns keys, passwords, or hashes).
    pub async fn mcp_list_api_clients(&self, query: Option<&str>, limit: usize) -> Result<Value> {
        let q = query.unwrap_or("").trim().to_lowercase();
        let limit = limit.clamp(1, 200);
        let rows = storage::list_instance_api_keys(&self.db).await?;
        let total = rows.len();
        let str_field = |row: &Value, k: &str| -> String {
            row.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
        };
        let clients: Vec<Value> = rows
            .into_iter()
            .filter(|row| {
                if q.is_empty() {
                    return true;
                }
                ["id", "name", "clientId", "start"]
                    .iter()
                    .any(|k| str_field(row, k).to_lowercase().contains(&q))
            })
            .take(limit)
            .map(|row| {
                let mappings = row
                    .get("projectMappings")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mcp_projects = storage::mcp_project_scope_from_mappings(&mappings);
                json!({
                    "id": str_field(&row, "id"),
                    "name": str_field(&row, "name"),
                    "clientId": str_field(&row, "clientId"),
                    "enabled": row.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
                    "canConnect": storage::principal_can_connect(&row),
                    "expiresAt": row.get("expiresAt").cloned().unwrap_or(Value::Null),
                    "createdAt": row.get("createdAt").cloned().unwrap_or(Value::Null),
                    "roleIds": row.get("roleIds").cloned().unwrap_or(json!([])),
                    "companyId": row.get("companyId").cloned().unwrap_or(Value::Null),
                    "mcpProjects": mcp_projects,
                })
            })
            .collect();
        let count = clients.len();
        Ok(json!({ "clients": clients, "count": count, "total": total }))
    }

    pub async fn mcp_bind_credential(
        &self,
        workflow_id: &str,
        node_id: &str,
        credential_id: &str,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let cred = storage::get_credential(&self.db, credential_id)
            .await?
            .ok_or_else(|| anyhow!("credential not found"))?;
        let mut wf = self
            .get_workflow(workflow_id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let Some(node) = wf.nodes.iter_mut().find(|n| n.id == node_id) else {
            return Err(anyhow!("node not found: {node_id}"));
        };
        if let Some(obj) = node.parameters.as_object_mut() {
            obj.insert("credentialId".into(), json!(credential_id));
        } else {
            node.parameters = json!({ "credentialId": credential_id });
        }
        let saved = self
            .update_workflow_as(workflow_id, wf, actor_id, actor)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        Ok(json!({
            "ok": true,
            "workflowId": saved.id,
            "nodeId": node_id,
            "credentialId": credential_id,
            "credentialName": cred.name,
            "credentialType": cred.cred_type,
        }))
    }
}

fn workflow_mcp_summary(w: &WorkflowDoc) -> Value {
    json!({
        "id": w.id,
        "name": w.name,
        "description": w.description,
        "enabled": w.enabled,
        "availableInMcp": w.available_in_mcp.unwrap_or(false),
        "sqlRisk": crate::mcp_capability::workflow_sql_risk(&w.nodes),
    })
}

fn is_trigger_type(t: &str) -> bool {
    matches!(
        t,
        "manual"
            | "webhook"
            | "schedule"
            | "cron"
            | "apiEndpoint"
            | "chatTrigger"
            | "mcpServerTrigger"
            | "formTrigger"
            | "outlookTrigger"
            | "rabbitmqTrigger"
    )
}

/// Merge a partial `nodes` patch into `base.nodes` by id.
/// Returns true when the patch was applied (caller should skip wholesale replace).
fn merge_workflow_nodes_patch(base: &mut Value, patch_nodes: &Value) -> bool {
    let Some(patches) = patch_nodes.as_array() else {
        return false;
    };
    if patches.is_empty() {
        return false;
    }
    // Full replace only when every patch node looks complete (has position).
    let all_complete = patches.iter().all(|n| {
        n.get("id").and_then(|v| v.as_str()).is_some() && n.get("position").is_some()
    });
    if all_complete {
        return false;
    }

    let Some(existing) = base.get_mut("nodes").and_then(|v| v.as_array_mut()) else {
        return false;
    };

    let mut any = false;
    for patch in patches {
        let Some(id) = patch.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(node) = existing.iter_mut().find(|n| {
            n.get("id").and_then(|v| v.as_str()) == Some(id)
        }) else {
            continue;
        };
        let Some(dest) = node.as_object_mut() else {
            continue;
        };
        if let Some(name) = patch.get("name") {
            dest.insert("name".into(), name.clone());
        }
        if let Some(ty) = patch
            .get("type")
            .or_else(|| patch.get("nodeType"))
            .cloned()
        {
            dest.insert("type".into(), ty);
        }
        if let Some(pos) = patch.get("position") {
            dest.insert("position".into(), pos.clone());
        }
        if let Some(settings) = patch.get("settings") {
            dest.insert("settings".into(), settings.clone());
        }
        if let Some(params) = patch.get("parameters").and_then(|v| v.as_object()) {
            let entry = dest.entry("parameters".to_string()).or_insert_with(|| json!({}));
            if let Some(dest_params) = entry.as_object_mut() {
                for (k, v) in params {
                    dest_params.insert(k.clone(), v.clone());
                }
            } else {
                *entry = patch.get("parameters").cloned().unwrap_or(json!({}));
            }
        }
        any = true;
    }
    any
}
