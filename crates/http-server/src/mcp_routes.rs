//! Instance-level MCP: settings API + streamable HTTP MCP endpoint.
//!
//! Auth inherits the user / API Integration client's roles. There is no separate
//! `mcp.invoke` grant — tools are filtered and enforced by the same permissions
//! used elsewhere (`workflows.read` / `workflows.write` / `execute` / …).
//!
//! Credentials (when auth is enabled): Bearer JWT or API key, `X-Api-Key`, or
//! `X-Client-Id` + `X-Client-Password` from Settings → API Integration.

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use botflow_storage::{self as storage};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::routes::{audit_actor, error_response, HttpState};

pub fn router() -> Router<HttpState> {
    Router::new()
        .route(
            "/api/settings/mcp",
            get(get_mcp_settings).patch(patch_mcp_settings),
        )
        .route(
            "/api/workflows/{id}/mcp",
            patch(patch_workflow_mcp),
        )
        .route(
            "/mcp-server/http",
            post(mcp_http).get(mcp_http_get).options(mcp_http_options),
        )
        .route(
            "/mcp",
            post(mcp_http).get(mcp_http_get).options(mcp_http_options),
        )
}

async fn get_mcp_settings(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match state.app.get_mcp_settings().await {
        Ok(settings) => Json(json!({ "settings": settings })).into_response(),
        Err(e) => error_response(e),
    }
}

async fn patch_mcp_settings(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state.app.update_mcp_settings(body).await {
        Ok(settings) => {
            let _ = storage::record_change(
                &state.app.db,
                &actor_id,
                &actor,
                "settings",
                "update",
                "mcp",
                "Instance-level MCP",
                None,
                Some(settings.clone()),
            )
            .await;
            Json(json!({ "settings": settings })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchWorkflowMcpBody {
    available_in_mcp: bool,
}

async fn patch_workflow_mcp(
    State(state): State<HttpState>,
    user: AuthUser,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<PatchWorkflowMcpBody>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state
        .app
        .set_workflow_available_in_mcp(&id, body.available_in_mcp, &actor_id, &actor)
        .await
    {
        Ok(Some(wf)) => Json(json!({ "workflow": wf })).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "workflow not found" })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

async fn mcp_http_options() -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    apply_mcp_cors(res.headers_mut());
    res
}

async fn mcp_http_get() -> Response {
    // Spec allows 405 when the server does not offer a standalone SSE stream.
    let mut res = (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({ "error": "SSE stream not offered; use POST" })),
    )
        .into_response();
    apply_mcp_cors(res.headers_mut());
    res.headers_mut().insert(
        header::ALLOW,
        HeaderValue::from_static("POST, OPTIONS"),
    );
    res
}

#[derive(Clone)]
struct McpCaller {
    actor_id: String,
    actor: String,
    permissions: Vec<String>,
}

impl McpCaller {
    fn has(&self, permission: &str) -> bool {
        storage::permissions_include(&self.permissions, permission)
    }

    fn can_use_mcp(&self) -> bool {
        self.has("*")
            || self.has("workflows.read")
            || self.has("workflows.write")
            || self.has("execute")
            || self.has("api.invoke")
            || self.has("settings.manage")
            || self.has("studio.access")
            || self.has("bff.invoke")
    }
}

async fn mcp_http(
    State(state): State<HttpState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if method == Method::OPTIONS {
        return mcp_http_options().await;
    }

    let caller = match authorize_mcp(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => {
            let mut r = resp;
            apply_mcp_cors(r.headers_mut());
            return r;
        }
    };

    match state.app.mcp_is_enabled().await {
        Ok(true) => {}
        Ok(false) => {
            let mut res = (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "jsonrpc": "2.0",
                    "error": {
                        "code": -32000,
                        "message": "Instance-level MCP is disabled. Enable it in Settings → Instance-level MCP."
                    },
                    "id": Value::Null
                })),
            )
                .into_response();
            apply_mcp_cors(res.headers_mut());
            return res;
        }
        Err(e) => {
            let mut res = error_response(e);
            apply_mcp_cors(res.headers_mut());
            return res;
        }
    }

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            let mut res = (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "error": { "code": -32700, "message": "Parse error" },
                    "id": Value::Null
                })),
            )
                .into_response();
            apply_mcp_cors(res.headers_mut());
            return res;
        }
    };

    // Notifications have no id → 202
    let is_notification = parsed.get("id").is_none()
        && parsed
            .get("method")
            .and_then(|m| m.as_str())
            .is_some_and(|m| m.starts_with("notifications/"));
    if is_notification {
        let mut res = StatusCode::ACCEPTED.into_response();
        apply_mcp_cors(res.headers_mut());
        return res;
    }

    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let method_name = parsed
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    let params = parsed.get("params").cloned().unwrap_or(json!({}));

    let prefs_on = state.app.context_is_enabled().await.unwrap_or(false);
    let result = match method_name {
        "initialize" => Ok(initialize_result(&caller, prefs_on)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(&caller, prefs_on)),
        "tools/call" => call_tool(&state, &caller, &params, prefs_on).await,
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "" => Err(rpc_err(-32600, "Invalid Request")),
        other => Err(rpc_err(-32601, &format!("Method not found: {other}"))),
    };

    let payload = match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(err) => json!({ "jsonrpc": "2.0", "id": id, "error": err }),
    };

    let session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let mut res = (StatusCode::OK, Json(payload)).into_response();
    apply_mcp_cors(res.headers_mut());
    if let Ok(v) = HeaderValue::from_str(&session) {
        res.headers_mut().insert(
            HeaderName::from_static("mcp-session-id"),
            v,
        );
    }
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    res
}

fn initialize_result(caller: &McpCaller, prefs_on: bool) -> Value {
    let mut lines = vec![
        "BotFlow instance MCP. Tools inherit the authenticated user or API Integration client's roles — you may only perform actions those roles allow.".to_string(),
        "Auth: Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password.".to_string(),
        "Permission map:".to_string(),
        "- workflows.read → search_workflows, get_workflow_details, list_api_projects, get_api_project, list_variables, list_credentials, list_node_types, get_node_schema".to_string(),
        "- workflows.write → create/update_workflow, create/update_api_project, create_api_endpoints (any runtime-ready steps), bind_credential".to_string(),
        "- execute → execute_workflow (target must be marked Available in MCP)".to_string(),
        "- settings.manage → Context preferences; upsert/delete variables".to_string(),
    ];
    if prefs_on && (caller.has("workflows.write") || caller.has("settings.manage") || caller.has("*"))
    {
        lines.push(
            "Call get_user_preferences before creating or changing workflows and apply those preferences unless the user overrides them.".into(),
        );
    }
    let allowed: Vec<&str> = [
        ("workflows.read", "workflows.read"),
        ("workflows.write", "workflows.write"),
        ("execute", "execute"),
        ("api.invoke", "api.invoke"),
        ("settings.manage", "settings.manage"),
    ]
    .into_iter()
    .filter(|(p, _)| caller.has("*") || caller.has(p))
    .map(|(_, label)| label)
    .collect();
    lines.push(format!("Your effective permissions: {}.", allowed.join(", ")));

    json!({
        "protocolVersion": "2025-03-26",
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "botflow",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": lines.join("\n")
    })
}

fn tools_list(caller: &McpCaller, prefs_on: bool) -> Value {
    let mut tools = Vec::new();

    if caller.has("workflows.read") || caller.has("*") {
        tools.push(json!({
            "name": "search_workflows",
            "description": "Search workflows (requires workflows.read). Returns previews including availableInMCP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional name/id/description filter" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                }
            }
        }));
        tools.push(json!({
            "name": "get_workflow_details",
            "description": "Get workflow details including nodes and triggers (requires workflows.read).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string", "description": "Workflow id" }
                },
                "required": ["workflowId"]
            }
        }));
        tools.push(json!({
            "name": "list_api_projects",
            "description": "List API projects (requires workflows.read). Optional name/slug/id filter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional name/slug/id/description filter" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 50 }
                }
            }
        }));
        tools.push(json!({
            "name": "get_api_project",
            "description": "Get an API project with its endpoints and endpoint workflows (requires workflows.read).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string", "description": "API project id" }
                },
                "required": ["apiProjectId"]
            }
        }));
        tools.push(json!({
            "name": "list_credentials",
            "description": "List credentials (id/name/type only — no secrets). Use bind_credential to attach to a node (requires workflows.read).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional name/type/id filter" }
                }
            }
        }));
        tools.push(json!({
            "name": "list_node_types",
            "description": "List runtime-ready node types for endpoint steps / workflows (requires workflows.read). Pass includeStubs=true for the full catalog.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "includeStubs": {
                        "type": "boolean",
                        "description": "If true, include non-ready / stub types"
                    }
                }
            }
        }));
        tools.push(json!({
            "name": "get_node_schema",
            "description": "Get parameter schema/defaults for a node type (requires workflows.read).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": {
                        "type": "string",
                        "description": "Node type id, e.g. httpRequest, mssql, dynamics, set, if"
                    }
                },
                "required": ["type"]
            }
        }));
    }

    if caller.has("workflows.read") || caller.has("settings.manage") || caller.has("*") {
        tools.push(json!({
            "name": "list_variables",
            "description": "List instance variables available as $vars.KEY in expressions (requires workflows.read or settings.manage).",
            "inputSchema": { "type": "object", "properties": {} }
        }));
    }

    if caller.has("execute") || caller.has("*") {
        tools.push(json!({
            "name": "execute_workflow",
            "description": "Run a workflow marked Available in MCP and wait up to 120s (requires execute).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "inputs": {
                        "type": "object",
                        "description": "Optional input payload passed to the workflow run"
                    }
                },
                "required": ["workflowId"]
            }
        }));
    }

    if caller.has("workflows.write") || caller.has("*") {
        tools.push(json!({
            "name": "create_workflow",
            "description": "Create a new workflow/flow (requires workflows.write). Optional full graph; otherwise seeds a Manual Trigger.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Workflow display name" },
                    "workflow": {
                        "type": "object",
                        "description": "Optional WorkflowDoc (nodes, edges, …)"
                    }
                }
            }
        }));
        tools.push(json!({
            "name": "update_workflow",
            "description": "Update an existing workflow by id (requires workflows.write). Patch name/description/nodes/edges/enabled.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "workflow": {
                        "type": "object",
                        "description": "Fields to merge onto the stored workflow"
                    }
                },
                "required": ["workflowId", "workflow"]
            }
        }));
        tools.push(json!({
            "name": "create_api_project",
            "description": "Create a new API project / HTTP API surface (requires workflows.write). Use update_api_project afterward for auth/schemas.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "slug": { "type": "string" },
                    "version": { "type": "string" },
                    "description": { "type": "string" }
                }
            }
        }));
        tools.push(json!({
            "name": "update_api_project",
            "description": "Update an API project after create — name, slug, description, version, enabled, auth, schemas (requires workflows.write).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string" },
                    "name": { "type": "string" },
                    "slug": { "type": "string" },
                    "description": { "type": "string" },
                    "version": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "auth": {
                        "type": "object",
                        "description": "Auth config, e.g. { \"mode\": \"jwt\", \"jwtSecret\": \"...\" } or { \"mode\": \"none\" }"
                    },
                    "schemas": {
                        "type": "object",
                        "description": "Shared OpenAPI/JSON Schema map for the project"
                    }
                },
                "required": ["apiProjectId"]
            }
        }));
        tools.push(json!({
            "name": "create_api_endpoints",
            "description": "Bulk-create API endpoints under a project (requires workflows.write). ALWAYS pass steps — any runtime-ready node types from list_node_types (httpRequest, mssql, postgres, dynamics, set, if, code, sendEmail, outlook, …) chained as apiEndpoint → steps… → apiRespond. Omitting steps yields an empty shell.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "apiProjectId": { "type": "string" },
                    "endpoints": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "method": { "type": "string", "description": "HTTP method, default GET" },
                                "name": { "type": "string" },
                                "tag": { "type": "string" },
                                "auth": { "type": "string", "description": "jwt | none (defaults from project)" },
                                "summary": { "type": "string" },
                                "requestQuerySchema": {
                                    "type": "object",
                                    "description": "JSON Schema for query parameters (OpenAPI / Execute). Use real types: boolean for is*/has*/enabled, integer for id/sequence/count/page, number for amount/rate/price — not string for everything. Example: {\"type\":\"object\",\"properties\":{\"isActive\":{\"type\":\"boolean\"},\"sequence\":{\"type\":\"integer\"},\"name\":{\"type\":\"string\"}},\"required\":[]}"
                                },
                                "requestBodySchema": {
                                    "type": "object",
                                    "description": "JSON Schema for request body (OpenAPI / Execute). Use real types: boolean for is*/has*/enabled, integer for id/sequence/count/page, number for amount/rate/price — not string for everything. Example: {\"type\":\"object\",\"properties\":{\"isActive\":{\"type\":\"boolean\"},\"sequence\":{\"type\":\"integer\"},\"name\":{\"type\":\"string\"}},\"required\":[]}"
                                },
                                "steps": {
                                    "type": "array",
                                    "description": "Middle nodes (any runtime-ready type). Call list_node_types / get_node_schema first. Top-level fields besides type/name/id merge into parameters.",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "type": {
                                                "type": "string",
                                                "description": "Node type id from list_node_types"
                                            },
                                            "name": { "type": "string" },
                                            "credentialId": {
                                                "type": "string",
                                                "description": "Existing credential id from list_credentials when the node needs one"
                                            },
                                            "parameters": {
                                                "type": "object",
                                                "description": "Full node parameters (prefer get_node_schema for shape)"
                                            }
                                        },
                                        "required": ["type"],
                                        "additionalProperties": true
                                    },
                                    "minItems": 1
                                }
                            }
                        },
                        "minItems": 1
                    }
                },
                "required": ["apiProjectId", "endpoints"]
            }
        }));
        tools.push(json!({
            "name": "bind_credential",
            "description": "Set parameters.credentialId on a workflow node (requires workflows.write). List credentials first — do not create secrets via MCP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string" },
                    "nodeId": { "type": "string" },
                    "credentialId": { "type": "string" }
                },
                "required": ["workflowId", "nodeId", "credentialId"]
            }
        }));
    }

    if caller.has("settings.manage") || caller.has("*") {
        tools.push(json!({
            "name": "upsert_variable",
            "description": "Create or update an instance variable ($vars.KEY) (requires settings.manage).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "Variable key (with or without $vars. prefix)" },
                    "value": { "description": "JSON value stored for $vars.KEY" }
                },
                "required": ["key", "value"]
            }
        }));
        tools.push(json!({
            "name": "delete_variable",
            "description": "Delete an instance variable by id or key (requires settings.manage).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "variableId": { "type": "string", "description": "Variable id or key (with or without $vars. prefix)" },
                    "key": { "type": "string", "description": "Alias for variableId" }
                }
            }
        }));
    }

    if prefs_on {
        if caller.has("workflows.write")
            || caller.has("settings.manage")
            || caller.has("*")
        {
            tools.push(json!({
                "name": "get_user_preferences",
                "description": "Read instance AI preferences. Call before creating or changing workflows.",
                "inputSchema": { "type": "object", "properties": {} }
            }));
        }
        if caller.has("settings.manage") || caller.has("*") {
            tools.extend([
                json!({
                    "name": "save_user_preference",
                    "description": "Save a lasting instance preference (requires settings.manage).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "content": { "type": "string", "description": "Preference text (1–2000 chars)" }
                        },
                        "required": ["content"]
                    }
                }),
                json!({
                    "name": "update_user_preference",
                    "description": "Update an existing preference by id (requires settings.manage).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "preferenceId": { "type": "string" },
                            "content": { "type": "string" }
                        },
                        "required": ["preferenceId", "content"]
                    }
                }),
                json!({
                    "name": "undo_user_preference",
                    "description": "Delete a preference by id (requires settings.manage).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "preferenceId": { "type": "string" }
                        },
                        "required": ["preferenceId"]
                    }
                }),
            ]);
        }
    }

    json!({ "tools": tools })
}

fn deny_perm(permission: &str) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({
                "error": format!("missing permission: {permission}"),
                "hint": "MCP inherits your user or API Integration roles. Assign a role that includes this permission."
            })).unwrap_or_else(|_| format!("missing permission: {permission}"))
        }],
        "isError": true
    })
}

async fn call_tool(
    state: &HttpState,
    caller: &McpCaller,
    params: &Value,
    prefs_on: bool,
) -> Result<Value, Value> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    let text_result = |ok: bool, payload: Value| {
        json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
            }],
            "isError": !ok
        })
    };

    match name {
        "search_workflows" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20) as usize;
            match state.app.mcp_search_workflows(query, limit).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "get_workflow_details" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let id = args
                .get("workflowId")
                .or_else(|| args.get("workflow_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "workflowId is required" }),
                ));
            }
            match state.app.mcp_get_workflow_details(id).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "execute_workflow" => {
            if !(caller.has("execute") || caller.has("*")) {
                return Ok(deny_perm("execute"));
            }
            let id = args
                .get("workflowId")
                .or_else(|| args.get("workflow_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "workflowId is required" }),
                ));
            }
            let input = args
                .get("inputs")
                .cloned()
                .unwrap_or_else(|| json!({ "from": "mcp" }));
            match state.app.mcp_execute_workflow(id, input).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "create_workflow" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("My workflow");
            let workflow = args.get("workflow").cloned();
            match state
                .app
                .mcp_create_workflow(name, workflow, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "update_workflow" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let id = args
                .get("workflowId")
                .or_else(|| args.get("workflow_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let patch = args
                .get("workflow")
                .cloned()
                .unwrap_or(Value::Null);
            if id.is_empty() || !patch.is_object() {
                return Ok(text_result(
                    false,
                    json!({ "error": "workflowId and workflow object are required" }),
                ));
            }
            match state
                .app
                .mcp_update_workflow(id, patch, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "create_api_project" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("New API");
            let slug = args.get("slug").and_then(|v| v.as_str());
            let version = args.get("version").and_then(|v| v.as_str());
            let description = args.get("description").and_then(|v| v.as_str());
            match state
                .app
                .mcp_create_api_project(
                    name,
                    slug,
                    version,
                    description,
                    &caller.actor_id,
                    &caller.actor,
                )
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "update_api_project" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let id = args
                .get("apiProjectId")
                .or_else(|| args.get("api_project_id"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "apiProjectId is required" }),
                ));
            }
            let mut patch = json!({});
            if let Some(obj) = patch.as_object_mut() {
                for key in [
                    "name",
                    "slug",
                    "description",
                    "version",
                    "enabled",
                    "auth",
                    "schemas",
                ] {
                    if let Some(v) = args.get(key) {
                        obj.insert(key.to_string(), v.clone());
                    }
                }
                if let Some(p) = args.get("project").and_then(|v| v.as_object()) {
                    for (k, v) in p {
                        if k != "_id" && k != "id" {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            match state
                .app
                .mcp_update_api_project(id, patch, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "list_api_projects" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50) as usize;
            match state.app.mcp_list_api_projects(query, limit).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "get_api_project" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let id = args
                .get("apiProjectId")
                .or_else(|| args.get("api_project_id"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "apiProjectId is required" }),
                ));
            }
            match state.app.mcp_get_api_project(id).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "create_api_endpoints" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let id = args
                .get("apiProjectId")
                .or_else(|| args.get("api_project_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "apiProjectId is required" }),
                ));
            }
            let endpoints = match args.get("endpoints").and_then(|v| v.as_array()) {
                Some(arr) if !arr.is_empty() => arr.clone(),
                _ => {
                    return Ok(text_result(
                        false,
                        json!({ "error": "endpoints array is required and must not be empty" }),
                    ));
                }
            };
            match state
                .app
                .mcp_create_api_endpoints(id, &endpoints, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => {
                    let ok = data.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                    Ok(text_result(ok, data))
                }
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "list_variables" => {
            if !(caller.has("workflows.read")
                || caller.has("settings.manage")
                || caller.has("*"))
            {
                return Ok(deny_perm("workflows.read"));
            }
            match state.app.mcp_list_variables().await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "upsert_variable" => {
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let key = args
                .get("key")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let value = args.get("value").cloned().unwrap_or(Value::Null);
            if key.is_empty() {
                return Ok(text_result(false, json!({ "error": "key is required" })));
            }
            match state
                .app
                .mcp_upsert_variable(key, value, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "delete_variable" => {
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let id_or_key = args
                .get("variableId")
                .or_else(|| args.get("key"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id_or_key.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "variableId or key is required" }),
                ));
            }
            match state
                .app
                .mcp_delete_variable(id_or_key, &caller.actor_id, &caller.actor)
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "list_credentials" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let query = args.get("query").and_then(|v| v.as_str());
            match state.app.mcp_list_credentials(query).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "list_node_types" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let include_stubs = args
                .get("includeStubs")
                .or_else(|| args.get("include_stubs"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match state.app.mcp_list_node_types(include_stubs).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "get_node_schema" => {
            if !(caller.has("workflows.read") || caller.has("*")) {
                return Ok(deny_perm("workflows.read"));
            }
            let ty = args
                .get("type")
                .or_else(|| args.get("nodeType"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if ty.is_empty() {
                return Ok(text_result(false, json!({ "error": "type is required" })));
            }
            match state.app.mcp_get_node_schema(ty).await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "bind_credential" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            let workflow_id = args
                .get("workflowId")
                .or_else(|| args.get("workflow_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let node_id = args
                .get("nodeId")
                .or_else(|| args.get("node_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let credential_id = args
                .get("credentialId")
                .or_else(|| args.get("credential_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if workflow_id.is_empty() || node_id.is_empty() || credential_id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "workflowId, nodeId, and credentialId are required" }),
                ));
            }
            match state
                .app
                .mcp_bind_credential(
                    workflow_id,
                    node_id,
                    credential_id,
                    &caller.actor_id,
                    &caller.actor,
                )
                .await
            {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "get_user_preferences" => {
            if !prefs_on {
                return Ok(text_result(
                    false,
                    json!({ "error": "Context preferences are disabled" }),
                ));
            }
            if !(caller.has("workflows.write")
                || caller.has("settings.manage")
                || caller.has("*"))
            {
                return Ok(deny_perm("workflows.write"));
            }
            match state.app.active_context_preferences().await {
                Ok(data) => Ok(text_result(true, data)),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "save_user_preference" => {
            if !prefs_on {
                return Ok(text_result(
                    false,
                    json!({ "error": "Context preferences are disabled" }),
                ));
            }
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let content = args
                .get("content")
                .or_else(|| args.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match state.app.create_context_preference(content).await {
                Ok(pref) => Ok(text_result(
                    true,
                    json!({ "saved": true, "preference": pref }),
                )),
                Err(e) => Ok(text_result(
                    false,
                    json!({ "saved": false, "error": e.to_string() }),
                )),
            }
        }
        "update_user_preference" => {
            if !prefs_on {
                return Ok(text_result(
                    false,
                    json!({ "error": "Context preferences are disabled" }),
                ));
            }
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let id = args
                .get("preferenceId")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let content = args
                .get("content")
                .or_else(|| args.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "preferenceId is required" }),
                ));
            }
            match state.app.update_context_preference(id, content).await {
                Ok(pref) => Ok(text_result(
                    true,
                    json!({ "updated": true, "preference": pref }),
                )),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "undo_user_preference" => {
            if !prefs_on {
                return Ok(text_result(
                    false,
                    json!({ "error": "Context preferences are disabled" }),
                ));
            }
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let id = args
                .get("preferenceId")
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if id.is_empty() {
                return Ok(text_result(
                    false,
                    json!({ "error": "preferenceId is required" }),
                ));
            }
            match state.app.delete_context_preference(id).await {
                Ok(true) => Ok(text_result(true, json!({ "undone": true, "id": id }))),
                Ok(false) => Ok(text_result(
                    false,
                    json!({ "error": "preference not found" }),
                )),
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "" => Err(rpc_err(-32602, "Missing tool name")),
        other => Ok(text_result(
            false,
            json!({ "error": format!("Unknown tool: {other}") }),
        )),
    }
}

fn rpc_err(code: i64, message: &str) -> Value {
    json!({ "code": code, "message": message })
}

fn apply_mcp_cors(headers: &mut HeaderMap) {
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, GET, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "authorization, content-type, accept, mcp-session-id, mcp-protocol-version, x-api-key, x-client-id, x-client-password",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("mcp-session-id"),
    );
}

fn admin_caller(sub: &str, label: &str) -> McpCaller {
    McpCaller {
        actor_id: sub.to_string(),
        actor: label.to_string(),
        permissions: vec!["*".into()],
    }
}

async fn authorize_mcp(state: &HttpState, headers: &HeaderMap) -> Result<McpCaller, Response> {
    if state.auth_disabled {
        return Ok(admin_caller("local", "local"));
    }

    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if let Some(token) = auth.strip_prefix("Bearer ") {
        let token = token.trim();
        if token.starts_with(storage::INSTANCE_API_KEY_PREFIX) {
            return authorize_api_key(state, token).await;
        }
        match state.jwt.verify(token) {
            Ok(claims) => {
                if claims.role == "admin" || claims.role == "owner" {
                    return Ok(admin_caller(&claims.sub, &claims.role));
                }
                return authorize_user(state, &claims.sub, &claims.role).await;
            }
            Err(_) => {
                // Fall through — maybe raw API key or client credentials
            }
        }
    }

    if let Some(key) = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return authorize_api_key(state, key).await;
    }

    // Also accept Bearer that looked like a non-prefixed API key after JWT failed.
    if let Some(token) = auth.strip_prefix("Bearer ") {
        let token = token.trim();
        if !token.is_empty() {
            if let Ok(Some(_)) = storage::verify_instance_api_key(&state.app.db, token).await {
                return authorize_api_key(state, token).await;
            }
        }
    }

    // API Integration clientId + clientPassword (for AI agents without Studio UI).
    let client_id = headers
        .get("x-client-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let client_password = headers
        .get("x-client-password")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let (Some(cid), Some(password)) = (client_id, client_password) {
        return authorize_api_client(state, cid, password).await;
    }

    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "Authorization required. Use Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password. MCP inherits that principal's roles."
        })),
    )
        .into_response())
}

async fn authorize_user(
    state: &HttpState,
    user_id: &str,
    role_hint: &str,
) -> Result<McpCaller, Response> {
    let user = match storage::find_user_by_id(&state.app.db, user_id).await {
        Ok(Some(u)) => u,
        Ok(None) => {
            // JWT valid but user missing — fall back to role claim only.
            let mut perms = storage::permissions_for_role(&state.app.db, role_hint)
                .await
                .unwrap_or_default();
            if role_hint == "admin" || role_hint == "owner" {
                perms = vec!["*".into()];
            }
            let caller = McpCaller {
                actor_id: user_id.to_string(),
                actor: role_hint.to_string(),
                permissions: perms,
            };
            if !caller.can_use_mcp() {
                return Err(forbidden_no_capability());
            }
            return Ok(caller);
        }
        Err(e) => return Err(error_response(e)),
    };

    let perms = match storage::permissions_for_principal(&state.app.db, &user).await {
        Ok(p) => p,
        Err(e) => return Err(error_response(e)),
    };
    let label = user
        .get("username")
        .or_else(|| user.get("email"))
        .or_else(|| user.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(user_id)
        .to_string();
    let caller = McpCaller {
        actor_id: user_id.to_string(),
        actor: label,
        permissions: perms,
    };
    if !caller.can_use_mcp() {
        return Err(forbidden_no_capability());
    }
    Ok(caller)
}

async fn authorize_api_key(state: &HttpState, raw: &str) -> Result<McpCaller, Response> {
    match storage::verify_instance_api_key(&state.app.db, raw).await {
        Ok(Some(key)) => mcp_caller_from_api_client(state, key).await,
        Ok(None) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid API key" })),
        )
            .into_response()),
        Err(e) => Err(error_response(e)),
    }
}

async fn authorize_api_client(
    state: &HttpState,
    client_id: &str,
    client_password: &str,
) -> Result<McpCaller, Response> {
    match storage::verify_instance_api_client(&state.app.db, client_id, client_password).await {
        Ok(Some(key)) => mcp_caller_from_api_client(state, key).await,
        Ok(None) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid clientId or clientPassword" })),
        )
            .into_response()),
        Err(e) => Err(error_response(e)),
    }
}

async fn mcp_caller_from_api_client(
    state: &HttpState,
    key: Value,
) -> Result<McpCaller, Response> {
    if !storage::principal_can_connect(&key) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "API client connect grant is disabled" })),
        )
            .into_response());
    }
    let perms = match storage::permissions_for_principal(&state.app.db, &key).await {
        Ok(p) => p,
        Err(e) => return Err(error_response(e)),
    };
    let id = key
        .get("id")
        .or_else(|| key.get("_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("api-key")
        .to_string();
    let label = key
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("api-client")
        .to_string();
    let caller = McpCaller {
        actor_id: id,
        actor: label,
        permissions: perms,
    };
    if !caller.can_use_mcp() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "API client has no BotFlow capabilities to use via MCP. Assign roles with workflows.read, workflows.write, execute, and/or api.invoke in API Integration."
            })),
        )
            .into_response());
    }
    Ok(caller)
}

fn forbidden_no_capability() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "Principal has no BotFlow capabilities usable via MCP. MCP inherits user/API Integration roles (workflows.read/write, execute, api.invoke, …)."
        })),
    )
        .into_response()
}
