//! Instance-level MCP: settings API + streamable HTTP MCP endpoint.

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

async fn mcp_http(
    State(state): State<HttpState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if method == Method::OPTIONS {
        return mcp_http_options().await;
    }

    if let Err(resp) = authorize_mcp(&state, &headers).await {
        let mut r = resp;
        apply_mcp_cors(r.headers_mut());
        return r;
    }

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
        "initialize" => Ok(initialize_result(prefs_on)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(prefs_on)),
        "tools/call" => call_tool(&state, &params, prefs_on).await,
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

fn initialize_result(prefs_on: bool) -> Value {
    let mut instructions = String::from(
        "BotFlow instance MCP. Use search_workflows to find flows, get_workflow_details for exposed flows, and execute_workflow to run them. Only workflows marked Available in MCP can be detailed or executed.",
    );
    if prefs_on {
        instructions.push_str(
            " Call get_user_preferences before creating or changing workflows and apply those preferences for the rest of the task unless the user overrides them.",
        );
    }
    json!({
        "protocolVersion": "2025-03-26",
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "botflow",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": instructions
    })
}

fn tools_list(prefs_on: bool) -> Value {
    let mut tools = vec![
        json!({
            "name": "search_workflows",
            "description": "Search workflows visible to this user. Returns previews including availableInMCP. Does not require Available in MCP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional name/id/description filter" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                }
            }
        }),
        json!({
            "name": "get_workflow_details",
            "description": "Get details for a workflow that is Available in MCP (nodes, triggers).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflowId": { "type": "string", "description": "Workflow id" }
                },
                "required": ["workflowId"]
            }
        }),
        json!({
            "name": "execute_workflow",
            "description": "Run a workflow that is Available in MCP and wait for completion (up to 120s).",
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
        }),
    ];
    if prefs_on {
        tools.extend([
            json!({
                "name": "get_user_preferences",
                "description": "Read instance AI preferences. Call before creating or changing workflows and apply them unless the user overrides.",
                "inputSchema": { "type": "object", "properties": {} }
            }),
            json!({
                "name": "save_user_preference",
                "description": "Save a lasting instance preference (not a one-off task instruction).",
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
                "description": "Update an existing preference by id.",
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
                "description": "Delete a preference by id.",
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
    json!({ "tools": tools })
}

async fn call_tool(state: &HttpState, params: &Value, prefs_on: bool) -> Result<Value, Value> {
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
        "get_user_preferences" => {
            if !prefs_on {
                return Ok(text_result(
                    false,
                    json!({ "error": "Context preferences are disabled" }),
                ));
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
            "authorization, content-type, accept, mcp-session-id, mcp-protocol-version, x-api-key",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("mcp-session-id"),
    );
}

async fn authorize_mcp(state: &HttpState, headers: &HeaderMap) -> Result<(), Response> {
    if state.auth_disabled {
        return Ok(());
    }

    // Prefer Bearer JWT or API key; also accept X-Api-Key.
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
                    return Ok(());
                }
                // Non-admin JWT: require mcp.invoke via principal roles when possible.
                if principal_has_mcp_invoke(state, &claims.sub).await {
                    return Ok(());
                }
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "missing mcp.invoke permission" })),
                )
                    .into_response());
            }
            Err(_) => {
                // Fall through — maybe raw API key without bf_ prefix mis-typed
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

    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "Authorization required. Use Bearer <JWT|API key> or X-Api-Key with mcp.invoke."
        })),
    )
        .into_response())
}

async fn authorize_api_key(state: &HttpState, raw: &str) -> Result<(), Response> {
    match storage::verify_instance_api_key(&state.app.db, raw).await {
        Ok(Some(key)) => {
            if api_key_has_mcp_invoke(state, &key).await {
                Ok(())
            } else {
                Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "error": "API key lacks mcp.invoke. Assign the MCP consumer role in API Integration."
                    })),
                )
                    .into_response())
            }
        }
        Ok(None) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid API key" })),
        )
            .into_response()),
        Err(e) => Err(error_response(e)),
    }
}

async fn api_key_has_mcp_invoke(state: &HttpState, key: &Value) -> bool {
    let roles = key
        .get("instanceRoleIds")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for rid in roles {
        let Some(id) = rid.as_str() else { continue };
        if id == "admin" || id == "owner" || id == "mcp_consumer" {
            return true;
        }
        if let Ok(perms) = storage::permissions_for_role(&state.app.db, id).await {
            if perms.iter().any(|p| p == "mcp.invoke") {
                return true;
            }
        }
    }
    false
}

async fn principal_has_mcp_invoke(state: &HttpState, user_id: &str) -> bool {
    match storage::find_user_by_id(&state.app.db, user_id).await {
        Ok(Some(user)) => {
            if let Ok(perms) = storage::permissions_for_principal(&state.app.db, &user).await {
                return perms.iter().any(|p| p == "mcp.invoke" || p == "*");
            }
            false
        }
        _ => false,
    }
}
