//! MCP capability registry, response contracts, approvals, rate limits, and SQL risk helpers.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolRisk {
    Read,
    Write,
    Execute,
    Sensitive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EgressClass {
    /// Safe to return to third-party model hosts.
    AiExportable,
    /// Prefer private / Otto AI only.
    Restricted,
    Internal,
}

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub permission: &'static str,
    pub risk: ToolRisk,
    pub egress: EgressClass,
    pub input_schema: Value,
    pub default_enabled: bool,
    pub timeout_ms: u64,
    pub max_results: Option<u32>,
    /// When true, tool is only listed if context preferences are enabled.
    pub requires_context_prefs: bool,
    /// Alternate permission that also grants access (OR).
    pub alt_permission: Option<&'static str>,
}

impl ToolSpec {
    pub fn to_mcp_tool(&self) -> Value {
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema,
            "annotations": {
                "risk": self.risk,
                "egress": self.egress,
            }
        });
        // MCP Apps: link the tool to its `ui://` view (plus legacy MCP-UI key).
        if let Some(meta) = crate::mcp_ui::tool_meta(self.name) {
            tool["_meta"] = meta;
        }
        tool
    }
}

pub fn builtin_tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "search_workflows",
            description: "Search workflows (requires workflows.read). Returns previews including availableInMCP.",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::AiExportable,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional name/id/description filter" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                }
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(100),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "get_workflow_details",
            description: "Get workflow details including nodes and triggers (requires workflows.read).",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::Restricted,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string", "description": "Workflow id" }
                },
                "required": ["workflowId"]
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "list_api_projects",
            description: "List API projects (requires workflows.read). Optional name/slug/id filter.",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::AiExportable,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 50 }
                }
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(100),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "get_api_project",
            description: "Get an API project with its endpoints and endpoint workflows (requires workflows.read).",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::Restricted,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string" }
                },
                "required": ["apiProjectId"]
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "list_credentials",
            description: "List credentials (id/name/type only — no secrets). Use bind_credential to attach to a node (requires workflows.read).",
            permission: "workflows.read",
            risk: ToolRisk::Sensitive,
            egress: EgressClass::Restricted,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                }
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(200),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "list_api_clients",
            description: "List all API Integration clients (id/name/clientId/enabled/expiry/roles/MCP projects — no keys or passwords). Optional name/clientId/id filter (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Sensitive,
            egress: EgressClass::Restricted,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 100 }
                }
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(200),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "list_node_types",
            description: "List runtime-ready node types for endpoint steps / workflows (requires workflows.read).",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::AiExportable,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "includeStubs": { "type": "boolean" }
                }
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: None,
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "get_node_schema",
            description: "Get parameter schema/defaults for a node type (requires workflows.read).",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::AiExportable,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "type": { "type": "string" }
                },
                "required": ["type"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "list_variables",
            description: "List instance variables available as $vars.KEY (requires workflows.read or settings.manage).",
            permission: "workflows.read",
            risk: ToolRisk::Read,
            egress: EgressClass::Restricted,
            input_schema: json!({ "type": "object", "properties": {} }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(500),
            requires_context_prefs: false,
            alt_permission: Some("settings.manage"),
        },
        ToolSpec {
            name: "execute_workflow",
            description: "Run a workflow allowed by Mapping access type mcp (or unscoped execute) and wait up to 120s (requires execute).",
            permission: "execute",
            risk: ToolRisk::Execute,
            egress: EgressClass::Restricted,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "inputs": { "type": "object" },
                    "approvalToken": {
                        "type": "string",
                        "description": "Required when the workflow needs version-bound approval"
                    }
                },
                "required": ["workflowId"]
            }),
            default_enabled: true,
            timeout_ms: 120_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "create_workflow",
            description: "Create a new workflow/flow (requires workflows.write).",
            permission: "workflows.write",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "workflow": { "type": "object" }
                }
            }),
            default_enabled: true,
            timeout_ms: 15_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "update_workflow",
            description: "Update an existing workflow by id (requires workflows.write).",
            permission: "workflows.write",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "workflow": { "type": "object" }
                },
                "required": ["workflowId", "workflow"]
            }),
            default_enabled: true,
            timeout_ms: 15_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "create_api_project",
            description: "Create a new API project / HTTP API surface (requires workflows.write).",
            permission: "workflows.write",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "slug": { "type": "string" },
                    "version": { "type": "string" },
                    "description": { "type": "string" }
                }
            }),
            default_enabled: true,
            timeout_ms: 15_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "update_api_project",
            description: "Update an API project (requires workflows.write).",
            permission: "workflows.write",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string" },
                    "name": { "type": "string" },
                    "slug": { "type": "string" },
                    "description": { "type": "string" },
                    "version": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "auth": { "type": "object" },
                    "schemas": { "type": "object" }
                },
                "required": ["apiProjectId"]
            }),
            default_enabled: true,
            timeout_ms: 15_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "create_api_endpoints",
            description: "Bulk-create API endpoints under a project (requires workflows.write).",
            permission: "workflows.write",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string" },
                    "endpoints": { "type": "array", "minItems": 1 }
                },
                "required": ["apiProjectId", "endpoints"]
            }),
            default_enabled: true,
            timeout_ms: 30_000,
            max_results: None,
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "bind_credential",
            description: "Set parameters.credentialId on a workflow node (requires workflows.write and credentials.manage).",
            permission: "workflows.write",
            risk: ToolRisk::Sensitive,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "nodeId": { "type": "string" },
                    "credentialId": { "type": "string" }
                },
                "required": ["workflowId", "nodeId", "credentialId"]
            }),
            default_enabled: true,
            timeout_ms: 10_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "upsert_variable",
            description: "Create or update an instance variable (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "key": { "type": "string" },
                    "value": {}
                },
                "required": ["key", "value"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "delete_variable",
            description: "Delete an instance variable (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "variableId": { "type": "string" },
                    "key": { "type": "string" }
                }
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        ToolSpec {
            name: "get_user_preferences",
            description: "Read instance AI preferences. Call before creating or changing workflows.",
            permission: "workflows.write",
            risk: ToolRisk::Read,
            egress: EgressClass::AiExportable,
            input_schema: json!({ "type": "object", "properties": {} }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: None,
            requires_context_prefs: true,
            alt_permission: Some("settings.manage"),
        },
        ToolSpec {
            name: "save_user_preference",
            description: "Save a lasting instance preference (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string" }
                },
                "required": ["content"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: true,
            alt_permission: None,
        },
        ToolSpec {
            name: "update_user_preference",
            description: "Update an existing preference by id (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "preferenceId": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["preferenceId", "content"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: true,
            alt_permission: None,
        },
        ToolSpec {
            name: "undo_user_preference",
            description: "Delete a preference by id (requires settings.manage).",
            permission: "settings.manage",
            risk: ToolRisk::Write,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "preferenceId": { "type": "string" }
                },
                "required": ["preferenceId"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: true,
            alt_permission: None,
        },
        ToolSpec {
            name: "create_approval_intent",
            description: "Create a version-bound approval token for a mutating capability (requires execute).",
            permission: "execute",
            risk: ToolRisk::Execute,
            egress: EgressClass::Internal,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "capabilityId": { "type": "string" },
                    "payload": { "type": "object" },
                    "ttlSeconds": { "type": "integer", "minimum": 30, "maximum": 3600, "default": 300 }
                },
                "required": ["capabilityId", "payload"]
            }),
            default_enabled: true,
            timeout_ms: 5_000,
            max_results: Some(1),
            requires_context_prefs: false,
            alt_permission: None,
        },
        // Data Api tools are API Project endpoints (accessFilter → mssqlStoredProc → popiaScrub)
        // via Mapping access type mcp — not hardcoded builtins.
    ]
}

pub fn tool_spec_by_name(name: &str) -> Option<&'static ToolSpec> {
    // Leak once into a static map for O(1) — fine for process lifetime.
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<&'static str, &'static ToolSpec>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let specs = Box::leak(builtin_tool_specs().into_boxed_slice());
        specs.iter().map(|s| (s.name, s)).collect()
    });
    map.get(name).copied()
}

/// Success/error envelope for MCP tool payloads.
pub fn success_envelope(request_id: &str, data: Value, result_count: Option<u64>) -> Value {
    let mut metadata = json!({
        "requestId": request_id,
        "generatedAt": chrono::Utc::now().to_rfc3339(),
    });
    if let Some(c) = result_count {
        metadata["resultCount"] = json!(c);
    }
    if let Some(status) = data.get("dataStatus") {
        metadata["dataStatus"] = status.clone();
    }
    if let Some(as_of) = data.get("dataAsOf").or_else(|| data.get("data_as_of")) {
        metadata["dataAsOf"] = as_of.clone();
    }
    json!({
        "success": true,
        "data": data,
        "metadata": metadata
    })
}

pub fn error_envelope(request_id: &str, code: &str, message: &str) -> Value {
    json!({
        "success": false,
        "error": {
            "code": code,
            "message": message
        },
        "metadata": {
            "requestId": request_id
        }
    })
}

pub fn safe_error_message(err: &str) -> String {
    let lower = err.to_lowercase();
    if lower.contains("connection string")
        || lower.contains("password")
        || lower.contains("stack")
        || lower.contains("sql server")
            && (lower.contains("login failed") || lower.contains("cannot open"))
    {
        "The operation failed due to a data source error.".into()
    } else if err.len() > 400 {
        format!("{}…", &err[..400])
    } else {
        err.to_string()
    }
}

pub fn args_hash(args: &Value) -> String {
    let bytes = serde_json::to_vec(args).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    hex::encode(digest)
}

/// Pure SQL node types that need MCP query-override protection.
pub fn is_pure_sql_node(node_type: &str) -> bool {
    matches!(node_type, "mssql" | "postgres")
}

pub fn is_stored_proc_node(node_type: &str) -> bool {
    matches!(node_type, "mssqlStoredProc" | "postgresStoredProc")
}

pub fn sql_statement_is_mutating(query: &str) -> bool {
    let lower = query.trim().to_lowercase();
    // EXEC/EXECUTE can invoke arbitrary procedures (including writes) — treat as mutating
    // for MCP permission gating (`execute.sql.write`).
    if lower.starts_with("exec ")
        || lower.starts_with("execute ")
        || lower.starts_with("exec(")
        || lower.starts_with("execute(")
    {
        return true;
    }
    !(lower.starts_with("select") || lower.starts_with("with") || lower.starts_with("declare"))
        && (lower.contains(" insert ")
            || lower.starts_with("insert")
            || lower.contains(" update ")
            || lower.starts_with("update")
            || lower.contains(" delete ")
            || lower.starts_with("delete")
            || lower.contains(" merge ")
            || lower.starts_with("merge")
            || lower.contains(" drop ")
            || lower.starts_with("drop")
            || lower.contains(" alter ")
            || lower.starts_with("alter")
            || lower.contains(" truncate ")
            || lower.starts_with("truncate")
            || lower.contains(" create ")
            || lower.starts_with("create"))
}

pub fn workflow_sql_risk(nodes: &[botflow_workflow_model::WorkflowNode]) -> Value {
    let mut pure_sql = 0u32;
    let mut stored_proc = 0u32;
    let mut mutating_hint = false;
    for n in nodes {
        if is_pure_sql_node(&n.node_type) {
            pure_sql += 1;
            if let Some(q) = n.parameters.get("query").and_then(|v| v.as_str()) {
                if sql_statement_is_mutating(q) {
                    mutating_hint = true;
                }
            }
        } else if is_stored_proc_node(&n.node_type) {
            stored_proc += 1;
        }
    }
    json!({
        "pureSqlNodes": pure_sql,
        "storedProcNodes": stored_proc,
        "mutatingSqlHint": mutating_hint,
        "preferredForMcp": pure_sql == 0 || stored_proc > 0,
        "requiresExecuteSql": pure_sql > 0,
        "requiresExecuteSqlWrite": mutating_hint,
    })
}

// --- Rate limiting ---

#[derive(Default)]
struct RateBucket {
    window_start: Option<Instant>,
    count: u32,
}

#[derive(Clone, Default)]
pub struct McpRateLimiter {
    inner: Arc<Mutex<HashMap<String, RateBucket>>>,
}

impl McpRateLimiter {
    pub fn check(&self, key: &str, limit_per_minute: u32) -> Result<(), String> {
        // 0 means "use default", not unlimited (avoids accidental open limit via Mongo edits).
        let limit = if limit_per_minute == 0 {
            60
        } else {
            limit_per_minute
        };
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let bucket = map.entry(key.to_string()).or_default();
        match bucket.window_start {
            Some(start) if now.duration_since(start) < Duration::from_secs(60) => {
                if bucket.count >= limit {
                    return Err(format!("rate limit exceeded ({limit} requests/minute)"));
                }
                bucket.count += 1;
            }
            _ => {
                bucket.window_start = Some(now);
                bucket.count = 1;
            }
        }
        Ok(())
    }
}

// --- Version-bound approvals ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalIntent {
    pub token: String,
    pub capability_id: String,
    pub payload_hash: String,
    pub actor_id: String,
    pub expires_at: String,
}

#[derive(Clone, Default)]
pub struct ApprovalStore {
    inner: Arc<Mutex<HashMap<String, ApprovalIntent>>>,
}

impl ApprovalStore {
    pub fn create(
        &self,
        capability_id: &str,
        payload: &Value,
        actor_id: &str,
        ttl_secs: u64,
    ) -> ApprovalIntent {
        let payload_hash = args_hash(payload);
        let token = format!("appr_{}", uuid::Uuid::new_v4());
        let expires_at =
            (chrono::Utc::now() + chrono::Duration::seconds(ttl_secs as i64)).to_rfc3339();
        let intent = ApprovalIntent {
            token: token.clone(),
            capability_id: capability_id.to_string(),
            payload_hash,
            actor_id: actor_id.to_string(),
            expires_at,
        };
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(token, intent.clone());
        intent
    }

    pub fn validate(
        &self,
        token: &str,
        capability_id: &str,
        payload: &Value,
        actor_id: &str,
    ) -> Result<(), String> {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(intent) = map.get(token).cloned() else {
            return Err("approval token not found".into());
        };
        if intent.capability_id != capability_id {
            return Err("approval token capability mismatch".into());
        }
        if intent.actor_id != actor_id {
            return Err("approval token actor mismatch".into());
        }
        if intent.payload_hash != args_hash(payload) {
            return Err("approval token payload changed; create a new approval".into());
        }
        if let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&intent.expires_at) {
            if exp < chrono::Utc::now() {
                map.remove(token);
                return Err("approval token expired".into());
            }
        }
        // One-time use
        map.remove(token);
        Ok(())
    }
}

pub const BOTFLOW_TRIGGER_KEY: &str = "_botflowTrigger";
pub const TRIGGER_MCP: &str = "mcp";
pub const TRIGGER_API: &str = "api";
pub const TRIGGER_STUDIO: &str = "studio";

pub fn extract_run_trigger(input: &Value) -> String {
    input
        .get(BOTFLOW_TRIGGER_KEY)
        .and_then(|v| v.as_str())
        .unwrap_or(TRIGGER_STUDIO)
        .to_string()
}

pub fn with_mcp_trigger(mut input: Value) -> Value {
    if let Some(obj) = input.as_object_mut() {
        obj.insert(BOTFLOW_TRIGGER_KEY.to_string(), json!(TRIGGER_MCP));
    } else {
        input = json!({
            "payload": input,
            BOTFLOW_TRIGGER_KEY: TRIGGER_MCP
        });
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_execute_and_search() {
        assert!(tool_spec_by_name("execute_workflow").is_some());
        assert!(tool_spec_by_name("search_workflows").is_some());
        assert!(tool_spec_by_name("create_approval_intent").is_some());
    }

    #[test]
    fn approval_round_trip() {
        let store = ApprovalStore::default();
        let payload = json!({ "workflowId": "w1", "amount": 10 });
        let intent = store.create("execute_workflow", &payload, "user-a", 300);
        assert!(store
            .validate(&intent.token, "execute_workflow", &payload, "user-a")
            .is_ok());
        // one-time
        assert!(store
            .validate(&intent.token, "execute_workflow", &payload, "user-a")
            .is_err());
    }

    #[test]
    fn approval_rejects_payload_change() {
        let store = ApprovalStore::default();
        let payload = json!({ "workflowId": "w1" });
        let intent = store.create("execute_workflow", &payload, "user-a", 300);
        let changed = json!({ "workflowId": "w1", "x": 1 });
        assert!(store
            .validate(&intent.token, "execute_workflow", &changed, "user-a")
            .is_err());
    }

    #[test]
    fn rate_limiter_blocks() {
        let lim = McpRateLimiter::default();
        assert!(lim.check("u1", 2).is_ok());
        assert!(lim.check("u1", 2).is_ok());
        assert!(lim.check("u1", 2).is_err());
    }

    #[test]
    fn sql_mutating_detect() {
        assert!(!sql_statement_is_mutating("SELECT 1"));
        assert!(sql_statement_is_mutating("DELETE FROM t"));
        assert!(sql_statement_is_mutating("UPDATE t SET x=1"));
        assert!(sql_statement_is_mutating("EXEC dbo.DoThing"));
        assert!(sql_statement_is_mutating("EXECUTE dbo.DoThing @id=1"));
    }

    #[test]
    fn rate_limit_zero_uses_default() {
        let lim = McpRateLimiter::default();
        // limit 0 must not disable limiting
        for _ in 0..60 {
            assert!(lim.check("zero-default", 0).is_ok());
        }
        assert!(lim.check("zero-default", 0).is_err());
    }

    #[test]
    fn envelope_shapes() {
        let ok = success_envelope("r1", json!({ "a": 1 }), Some(1));
        assert_eq!(ok["success"], true);
        let err = error_envelope("r1", "DENIED", "nope");
        assert_eq!(err["success"], false);
        assert_eq!(err["error"]["code"], "DENIED");
    }
}
