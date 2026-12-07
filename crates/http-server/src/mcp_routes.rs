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
use botflow_application_services::{
    args_hash, builtin_tool_specs, error_envelope, safe_error_message, success_envelope,
    mcp_ui, tool_spec_by_name, EgressClass, ToolRisk,
};
use botflow_storage::{self as storage};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Instant;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::routes::{audit_actor, error_response, require_permission, HttpState};

pub fn router() -> Router<HttpState> {
    Router::new()
        .route(
            "/api/settings/mcp",
            get(get_mcp_settings).patch(patch_mcp_settings),
        )
        .route("/api/settings/mcp/clients", get(list_mcp_clients))
        .route(
            "/api/settings/mcp/clients/{id}/rotate",
            post(rotate_mcp_client_credentials),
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
        // RFC 9728-style protected resource metadata for MCP connectors (Otto1890 Flow auth spike)
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth_protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(oauth_protected_resource),
        )
}

/// OAuth protected-resource metadata for Claude/ChatGPT MCP connectors.
/// Authorization is Otto1890 Flow JWT / API Integration — Azure AD federation is a later phase.
async fn oauth_protected_resource(headers: HeaderMap) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("https");
    let base = format!("{proto}://{host}");
    Json(json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "bearer_methods_supported": ["header"],
        "scopes_supported": [
            "api.invoke",
            "execute",
            "workflows.read"
        ],
        "resource_documentation": format!("{base}/mcp"),
        "botflow_auth": {
            "methods": [
                "Authorization: Bearer <session JWT or API key>",
                "X-Api-Key",
                "X-Client-Id + X-Client-Password"
            ],
            "note": "Phase 6 spike uses Otto1890 Flow-issued credentials. Azure AD IdP federation is deferred."
        }
    }))
    .into_response()
}

async fn get_mcp_settings(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(resp) = require_permission(&state, &user, "settings.manage").await {
        return resp;
    }
    match state.app.get_mcp_settings().await {
        Ok(settings) => Json(json!({ "settings": settings })).into_response(),
        Err(e) => error_response(e),
    }
}

/// API Integration clients with MCP access, plus decrypted credentials when stored.
async fn list_mcp_clients(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(resp) = require_permission(&state, &user, "settings.manage").await {
        return resp;
    }
    match storage::list_mcp_api_clients(&state.app.db).await {
        Ok(rows) => {
            let clients: Vec<Value> = rows
                .into_iter()
                .map(|mut row| {
                    let secrets = row
                        .get("secretEnc")
                        .and_then(|v| v.as_str())
                        .and_then(|enc| state.app.secrets.decrypt_json(enc).ok());
                    if let Some(obj) = row.as_object_mut() {
                        obj.remove("secretEnc");
                        let get = |k: &str| {
                            secrets
                                .as_ref()
                                .and_then(|s| s.get(k))
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .map(|s| Value::String(s.to_string()))
                                .unwrap_or(Value::Null)
                        };
                        obj.insert("apiKey".into(), get("apiKey"));
                        obj.insert("clientPassword".into(), get("clientPassword"));
                    }
                    row
                })
                .collect();
            Json(json!({ "clients": clients })).into_response()
        }
        Err(e) => error_response(e),
    }
}

/// Issue new API key + password for an API client. Old credentials stop working immediately.
async fn rotate_mcp_client_credentials(
    State(state): State<HttpState>,
    user: AuthUser,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    if let Err(resp) = require_permission(&state, &user, "keys.manage").await {
        return resp;
    }
    let rotated = match storage::rotate_instance_api_key_credentials(&state.app.db, &id).await {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(e) => return error_response(e),
    };
    let (api_key, client_password) = rotated;
    let enc = match state.app.secrets.encrypt_json(&json!({
        "apiKey": api_key,
        "clientPassword": client_password,
    })) {
        Ok(enc) => enc,
        Err(e) => return error_response(e),
    };
    if let Err(e) = storage::set_instance_api_key_secret_enc(&state.app.db, &id, &enc).await {
        return error_response(e);
    }
    let client_id = storage::list_instance_api_keys(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|k| {
            k.get("id")
                .or_else(|| k.get("_id"))
                .and_then(|v| v.as_str())
                == Some(id.as_str())
        })
        .and_then(|k| k.get("clientId").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_default();
    let (aid, alabel) = audit_actor(&user);
    let _ = storage::record_change(
        &state.app.db,
        aid,
        alabel,
        "apiKey",
        "rotate",
        &id,
        &client_id,
        None,
        None,
    )
    .await;
    Json(json!({
        "id": id,
        "clientId": client_id,
        "apiKey": api_key,
        "clientPassword": client_password,
    }))
    .into_response()
}

async fn patch_mcp_settings(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    if let Err(resp) = require_permission(&state, &user, "settings.manage").await {
        return resp;
    }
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
    if let Err(resp) = require_permission(&state, &user, "workflows.write").await {
        return resp;
    }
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
    apply_mcp_cors(res.headers_mut(), &[]);
    res
}

async fn mcp_http_get() -> Response {
    // Spec allows 405 when the server does not offer a standalone SSE stream.
    let mut res = (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({ "error": "SSE stream not offered; use POST" })),
    )
        .into_response();
    apply_mcp_cors(res.headers_mut(), &[]);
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
    /// Full projectMappings from the user/API client (empty = unscoped admin-style).
    project_mappings: Vec<Value>,
    /// Project ids/slugs whose accessTypes include `mcp`.
    /// When `project_mappings` is non-empty, MCP is limited to this set.
    project_scope: Vec<String>,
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

    fn allows_tool_perm(&self, permission: &str, alt: Option<&str>) -> bool {
        self.has("*")
            || self.has(permission)
            || alt.is_some_and(|a| self.has(a))
    }

    fn is_scoped(&self) -> bool {
        !self.project_mappings.is_empty()
    }

    fn scope_allows_project_ids(&self, ids: &[Option<&str>]) -> bool {
        if !self.is_scoped() {
            return true;
        }
        ids.iter().flatten().any(|id| {
            let id = id.trim();
            !id.is_empty()
                && self
                    .project_scope
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(id))
        })
    }
}

fn mcp_caller_from_principal(actor_id: String, actor: String, permissions: Vec<String>, principal: &Value) -> McpCaller {
    let project_mappings = storage::principal_project_mappings(principal);
    let project_scope = storage::mcp_project_scope_from_mappings(&project_mappings);
    McpCaller {
        actor_id,
        actor,
        permissions,
        project_mappings,
        project_scope,
    }
}

fn deny_scope() -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({
                "error": "outside API client project scope",
                "hint": "This API Integration client is limited to mapped API projects. Request access or use a client mapped to the target project."
            })).unwrap_or_else(|_| "outside API client project scope".into())
        }],
        "isError": true
    })
}

async fn ensure_workflow_in_scope(
    state: &HttpState,
    caller: &McpCaller,
    workflow_id: &str,
) -> Result<(), Value> {
    if !caller.is_scoped() {
        return Ok(());
    }
    let wf = match state.app.get_workflow(workflow_id).await {
        Ok(Some(w)) => w,
        Ok(None) => {
            return Err(json!({
                "content": [{ "type": "text", "text": "{\"error\":\"workflow not found\"}" }],
                "isError": true
            }));
        }
        Err(e) => {
            return Err(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string(&json!({ "error": safe_error_message(&e.to_string()) }))
                        .unwrap_or_else(|_| "{\"error\":\"lookup failed\"}".into())
                }],
                "isError": true
            }));
        }
    };
    let api_project_id = wf.api_project_id.as_deref().unwrap_or("");
    let flow_id = wf.id.as_deref().or(Some(workflow_id));
    let mut slug = String::new();
    let mut project_ok =
        caller.scope_allows_project_ids(&[Some(api_project_id).filter(|s| !s.is_empty())]);
    if let Some(pid) = wf.api_project_id.as_deref() {
        if let Ok(Some(project)) = storage::get_api_project(&state.app.db, pid).await {
            slug = project
                .get("slug")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !project_ok {
                project_ok = caller.scope_allows_project_ids(&[
                    Some(pid),
                    Some(slug.as_str()).filter(|s| !s.is_empty()),
                ]);
            }
        }
    }
    if !project_ok {
        return Err(deny_scope());
    }
    // Level 3: mcp access type + same allowlist as HTTP Mapping.
    if !storage::project_mapping_allows_mcp(
        &caller.project_mappings,
        api_project_id,
        slug.as_str(),
        None,
        flow_id,
    ) {
        return Err(json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string(&json!({
                    "error": "Principal mapping does not allow this workflow via MCP. Enable access type mcp and allow the flow (or leave Allow flows empty for all) on the user/API client Mapping page."
                })).unwrap_or_else(|_| "{\"error\":\"mcp mapping denied\"}".into())
            }],
            "isError": true
        }));
    }
    Ok(())
}

fn filter_api_projects_by_scope(caller: &McpCaller, projects: Value) -> Value {
    if !caller.is_scoped() {
        return projects;
    }
    let mut out = projects;
    let Some(arr) = out
        .get_mut("projects")
        .and_then(|v| v.as_array_mut())
    else {
        return out;
    };
    arr.retain(|p| {
        let id = p
            .get("_id")
            .or_else(|| p.get("id"))
            .and_then(|v| v.as_str());
        let slug = p.get("slug").and_then(|v| v.as_str());
        caller.scope_allows_project_ids(&[id, slug])
    });
    let count = arr.len();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("count".into(), json!(count));
    }
    out
}

fn filter_workflow_search_by_scope(caller: &McpCaller, data: Value) -> Value {
    if !caller.is_scoped() {
        return data;
    }
    let mut out = data;
    let Some(arr) = out.get_mut("data").and_then(|v| v.as_array_mut()) else {
        return out;
    };
    arr.retain(|row| {
        let api_project_id = row.get("apiProjectId").and_then(|v| v.as_str());
        caller.scope_allows_project_ids(&[api_project_id])
    });
    let count = arr.len();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("count".into(), json!(count));
    }
    out
}

async fn ensure_api_project_in_scope(
    state: &HttpState,
    caller: &McpCaller,
    project_id: &str,
) -> Result<(), Value> {
    if !caller.is_scoped() {
        return Ok(());
    }
    if caller.scope_allows_project_ids(&[Some(project_id)]) {
        return Ok(());
    }
    match storage::get_api_project(&state.app.db, project_id).await {
        Ok(Some(project)) => {
            let slug = project.get("slug").and_then(|v| v.as_str());
            let id = project
                .get("_id")
                .or_else(|| project.get("id"))
                .and_then(|v| v.as_str());
            if caller.scope_allows_project_ids(&[id, slug]) {
                Ok(())
            } else {
                Err(deny_scope())
            }
        }
        Ok(None) => Err(json!({
            "content": [{ "type": "text", "text": "{\"error\":\"API project not found\"}" }],
            "isError": true
        })),
        Err(e) => Err(json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string(&json!({ "error": safe_error_message(&e.to_string()) }))
                    .unwrap_or_else(|_| "{\"error\":\"lookup failed\"}".into())
            }],
            "isError": true
        })),
    }
}

async fn mcp_http(
    State(state): State<HttpState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if method == Method::OPTIONS {
        return mcp_http_options_with_state(&state).await;
    }

    let request_id = Uuid::new_v4().to_string();
    let mcp_settings = state.app.get_mcp_settings().await.unwrap_or_else(|_| json!({}));
    let cors_origins = mcp_cors_origins(&mcp_settings);

    let max_body = mcp_settings
        .get("maxBodyBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(1_048_576) as usize;
    if body.len() > max_body {
        let mut res = (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({
                "jsonrpc": "2.0",
                "error": { "code": -32000, "message": "Request body too large" },
                "id": Value::Null
            })),
        )
            .into_response();
        apply_mcp_cors(res.headers_mut(), &cors_origins);
        return res;
    }

    let caller = match authorize_mcp(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => {
            let mut r = resp;
            apply_mcp_cors(r.headers_mut(), &cors_origins);
            return r;
        }
    };

    let rate_limit = mcp_settings
        .get("rateLimitPerMinute")
        .and_then(|v| v.as_u64())
        .unwrap_or(60) as u32;
    if let Err(msg) = state
        .mcp_rate_limiter
        .check(&format!("mcp:{}", caller.actor_id), rate_limit)
    {
        let mut res = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "jsonrpc": "2.0",
                "error": { "code": -32000, "message": msg },
                "id": Value::Null
            })),
        )
            .into_response();
        apply_mcp_cors(res.headers_mut(), &cors_origins);
        return res;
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
            apply_mcp_cors(res.headers_mut(), &cors_origins);
            return res;
        }
        Err(e) => {
            let mut res = error_response(e);
            apply_mcp_cors(res.headers_mut(), &cors_origins);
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
            apply_mcp_cors(res.headers_mut(), &cors_origins);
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
        apply_mcp_cors(res.headers_mut(), &cors_origins);
        return res;
    }

    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let method_name = parsed
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    let params = parsed.get("params").cloned().unwrap_or(json!({}));

    let prefs_on = state.app.context_is_enabled().await.unwrap_or(false);
    let allow_third_party = mcp_settings
        .get("allowThirdPartyEgress")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let tool_flags = mcp_settings.get("tools").cloned().unwrap_or(json!({}));

    let result = match method_name {
        "initialize" => Ok(initialize_result(&caller, prefs_on)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list_from_registry(
            &caller,
            prefs_on,
            &tool_flags,
            allow_third_party,
        )),
        "tools/call" => {
            call_tool_gated(
                &state,
                &caller,
                &params,
                prefs_on,
                &request_id,
                &tool_flags,
                allow_third_party,
            )
            .await
        }
        "resources/list" => Ok(resources_list(&caller, &tool_flags)),
        "resources/read" => resources_read(&caller, &tool_flags, &params),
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
    apply_mcp_cors(res.headers_mut(), &cors_origins);
    if let Ok(v) = HeaderValue::from_str(&session) {
        res.headers_mut().insert(
            HeaderName::from_static("mcp-session-id"),
            v,
        );
    }
    if let Ok(v) = HeaderValue::from_str(&request_id) {
        res.headers_mut().insert(
            HeaderName::from_static("x-request-id"),
            v,
        );
    }
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    res
}

async fn mcp_http_options_with_state(state: &HttpState) -> Response {
    let mcp_settings = state.app.get_mcp_settings().await.unwrap_or_else(|_| json!({}));
    let cors_origins = mcp_cors_origins(&mcp_settings);
    let mut res = StatusCode::NO_CONTENT.into_response();
    apply_mcp_cors(res.headers_mut(), &cors_origins);
    res
}

fn mcp_cors_origins(settings: &Value) -> Vec<String> {
    if let Some(arr) = settings.get("corsOrigins").and_then(|v| v.as_array()) {
        let from_settings: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        if !from_settings.is_empty() {
            return from_settings;
        }
    }
    std::env::var("MCP_CORS_ORIGINS")
        .ok()
        .map(|s| {
            s.split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_default()
}

fn tool_enabled(flags: &Value, name: &str, default_enabled: bool) -> bool {
    match flags.get(name) {
        Some(Value::Bool(b)) => *b,
        Some(obj) if obj.is_object() => obj
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(default_enabled),
        _ => default_enabled,
    }
}

fn tools_list_from_registry(
    caller: &McpCaller,
    prefs_on: bool,
    tool_flags: &Value,
    allow_third_party: bool,
) -> Value {
    let mut tools = Vec::new();
    for spec in builtin_tool_specs() {
        if spec.requires_context_prefs && !prefs_on {
            continue;
        }
        if !tool_enabled(tool_flags, spec.name, spec.default_enabled) {
            continue;
        }
        if !caller.allows_tool_perm(spec.permission, spec.alt_permission) {
            continue;
        }
        if !allow_third_party && matches!(spec.egress, EgressClass::Restricted | EgressClass::Internal)
        {
            // Still list restricted tools — egress filtering applies to result shaping.
            // Internal write tools remain listed when permitted; third-party hosts should
            // set allowThirdPartyEgress and rely on role separation.
        }
        let _ = ToolRisk::Read; // keep import used alongside annotations
        tools.push(spec.to_mcp_tool());
    }
    json!({ "tools": tools })
}

/// The table view is only offered to callers who may run a tool that links to it.
fn can_use_ui_resource(caller: &McpCaller, tool_flags: &Value, uri: &str) -> bool {
    builtin_tool_specs().iter().any(|spec| {
        mcp_ui::ui_resource_uri_for_tool(spec.name) == Some(uri)
            && tool_enabled(tool_flags, spec.name, spec.default_enabled)
            && caller.allows_tool_perm(spec.permission, spec.alt_permission)
    })
}

fn resources_list(caller: &McpCaller, tool_flags: &Value) -> Value {
    let mut resources = Vec::new();
    if can_use_ui_resource(caller, tool_flags, mcp_ui::TABLE_RESOURCE_URI) {
        resources.push(mcp_ui::table_resource_descriptor());
    }
    json!({ "resources": resources })
}

fn resources_read(caller: &McpCaller, tool_flags: &Value, params: &Value) -> Result<Value, Value> {
    let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
    if uri == mcp_ui::TABLE_RESOURCE_URI && can_use_ui_resource(caller, tool_flags, uri) {
        return Ok(json!({ "contents": [mcp_ui::table_resource_contents()] }));
    }
    // Same answer for unknown and not-permitted URIs so resources are not enumerable.
    Err(rpc_err(-32002, "Resource not found"))
}

async fn call_tool_gated(
    state: &HttpState,
    caller: &McpCaller,
    params: &Value,
    prefs_on: bool,
    request_id: &str,
    tool_flags: &Value,
    allow_third_party: bool,
) -> Result<Value, Value> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let started = Instant::now();

    let Some(spec) = tool_spec_by_name(name) else {
        let payload = error_envelope(request_id, "UNKNOWN_TOOL", &format!("Unknown tool: {name}"));
        return Ok(text_result_envelope(false, payload));
    };

    if !tool_enabled(tool_flags, spec.name, spec.default_enabled) {
        let payload = error_envelope(request_id, "TOOL_DISABLED", "This MCP tool is disabled");
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            spec.permission,
            &args,
            "disabled",
            None,
            started,
            Some("TOOL_DISABLED"),
            None,
        )
        .await;
        return Ok(text_result_envelope(false, payload));
    }

    if !caller.allows_tool_perm(spec.permission, spec.alt_permission) {
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            spec.permission,
            &args,
            "denied",
            None,
            started,
            Some("PERMISSION_DENIED"),
            None,
        )
        .await;
        return Ok(deny_perm(spec.permission));
    }

    if spec.requires_context_prefs && !prefs_on {
        let payload = error_envelope(
            request_id,
            "CONTEXT_DISABLED",
            "Context preferences are disabled",
        );
        return Ok(text_result_envelope(false, payload));
    }

    // Sensitive credential binding also requires credentials.manage
    if name == "bind_credential"
        && !(caller.has("credentials.manage") || caller.has("*"))
    {
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            "credentials.manage",
            &args,
            "denied",
            None,
            started,
            Some("PERMISSION_DENIED"),
            None,
        )
        .await;
        return Ok(deny_perm("credentials.manage"));
    }

    if name == "create_approval_intent" {
        let capability_id = args
            .get("capabilityId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let payload = args.get("payload").cloned().unwrap_or(json!({}));
        let ttl = args
            .get("ttlSeconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(300)
            .clamp(30, 3600);
        if capability_id.is_empty() {
            let err = error_envelope(request_id, "INVALID_ARGS", "capabilityId is required");
            return Ok(text_result_envelope(false, err));
        }
        let intent =
            state
                .approval_store
                .create(capability_id, &payload, &caller.actor_id, ttl);
        let data = success_envelope(request_id, json!({ "approval": intent }), Some(1));
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            spec.permission,
            &args,
            "ok",
            Some(1),
            started,
            None,
            None,
        )
        .await;
        return Ok(text_result_envelope(true, data));
    }

    let result = call_tool(state, caller, params, prefs_on, request_id).await;

    let (outcome, err_code, result_count, resource_id) = match &result {
        Ok(v) => {
            let is_err = v.get("isError").and_then(|x| x.as_bool()).unwrap_or(false);
            if is_err {
                ("error", Some("TOOL_ERROR"), None, None)
            } else {
                ("ok", None, Some(1i64), None)
            }
        }
        Err(_) => ("rpc_error", Some("RPC_ERROR"), None, None),
    };

    // Egress: strip restricted payloads for third-party when disallowed
    let result = if let Ok(mut v) = result {
        if !allow_third_party && matches!(spec.egress, EgressClass::Restricted | EgressClass::Internal)
        {
            if let Some(content) = v.get_mut("content").and_then(|c| c.as_array_mut()) {
                if let Some(first) = content.first_mut() {
                    if let Some(text) = first.get_mut("text") {
                        *text = json!(serde_json::to_string_pretty(&error_envelope(
                            request_id,
                            "EGRESS_RESTRICTED",
                            "This tool result is restricted from third-party model hosts"
                        ))
                        .unwrap_or_else(|_| "{\"success\":false}".into()));
                    }
                }
            }
            // The UI payload carries the same data; never leak it past the egress guard.
            if let Some(obj) = v.as_object_mut() {
                obj.remove("structuredContent");
            }
            v["isError"] = json!(true);
        }
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            spec.permission,
            &args,
            outcome,
            result_count,
            started,
            err_code,
            resource_id,
        )
        .await;
        Ok(v)
    } else {
        audit_tool_call(
            state,
            caller,
            request_id,
            spec.name,
            spec.permission,
            &args,
            outcome,
            result_count,
            started,
            err_code,
            resource_id,
        )
        .await;
        result
    };

    result
}

fn text_result_envelope(ok: bool, payload: Value) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
        }],
        "isError": !ok
    })
}

async fn audit_tool_call(
    state: &HttpState,
    caller: &McpCaller,
    request_id: &str,
    tool: &str,
    permission: &str,
    args: &Value,
    outcome: &str,
    result_count: Option<i64>,
    started: Instant,
    error_code: Option<&str>,
    resource_id: Option<&str>,
) {
    let duration_ms = started.elapsed().as_millis() as u64;
    let _ = storage::record_mcp_invocation(
        &state.app.db,
        &caller.actor_id,
        &caller.actor,
        request_id,
        tool,
        permission,
        &args_hash(args),
        outcome,
        result_count,
        duration_ms,
        error_code,
        resource_id,
    )
    .await;
}

fn initialize_result(caller: &McpCaller, prefs_on: bool) -> Value {
    let mut lines = vec![
        "Otto1890 Flow instance MCP. Tools inherit the authenticated user or API Integration client's roles — you may only perform actions those roles allow.".to_string(),
        "Auth: Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password.".to_string(),
        "Permission map:".to_string(),
        "- workflows.read → search_workflows, get_workflow_details, list_api_projects, get_api_project, list_variables, list_credentials, list_node_types, get_node_schema".to_string(),
        "- workflows.write → create/update_workflow, create/update_api_project, create_api_endpoints (any runtime-ready steps), bind_credential".to_string(),
        "- execute → execute_workflow (Mapping access type mcp + allowlist; unscoped needs execute only)".to_string(),
        "- settings.manage → Context preferences; list_api_clients; upsert/delete variables".to_string(),
        "- api.invoke → published API projects (incl. Data Api /apis/{slug}; branch ACL on each call)".to_string(),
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
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "extensions": {
                "io.modelcontextprotocol/ui": { "mimeTypes": [mcp_ui::TABLE_MIME] }
            }
        },
        "serverInfo": {
            "name": "botflow",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": lines.join("\n")
    })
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
    request_id: &str,
) -> Result<Value, Value> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    let text_result = |ok: bool, payload: Value| {
        let enveloped = if ok {
            success_envelope(request_id, payload, None)
        } else {
            let msg = payload
                .get("error")
                .and_then(|v| v.as_str())
                .map(safe_error_message)
                .unwrap_or_else(|| "tool failed".into());
            let code = payload
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("TOOL_ERROR");
            error_envelope(request_id, code, &msg)
        };
        text_result_envelope(ok, enveloped)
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
                Ok(data) => Ok(text_result(true, filter_workflow_search_by_scope(caller, data))),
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
            if let Err(deny) = ensure_workflow_in_scope(state, caller, id).await {
                return Ok(deny);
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
            if let Err(deny) = ensure_workflow_in_scope(state, caller, id).await {
                return Ok(deny);
            }
            let input = args
                .get("inputs")
                .cloned()
                .unwrap_or_else(|| json!({ "from": "mcp" }));
            // Optional version-bound approval for mutating / SQL-write workflows.
            if let Some(token) = args.get("approvalToken").and_then(|v| v.as_str()) {
                let payload = json!({ "workflowId": id, "inputs": input });
                if let Err(msg) = state.approval_store.validate(
                    token,
                    "execute_workflow",
                    &payload,
                    &caller.actor_id,
                ) {
                    return Ok(text_result(false, json!({ "error": msg, "code": "APPROVAL_REQUIRED" })));
                }
            }
            match botflow_application_services::with_run_actor(
                &caller.actor_id,
                state
                    .app
                    .mcp_execute_workflow_for(id, input, &caller.permissions, Some(256_000)),
            )
            .await
            {
                Ok(data) => {
                    let ui = mcp_ui::structured_content(&data);
                    let mut res = text_result(true, data);
                    if let Some(sc) = ui {
                        res["structuredContent"] = sc;
                    }
                    Ok(res)
                }
                Err(e) => Ok(text_result(false, json!({ "error": e.to_string() }))),
            }
        }
        "create_workflow" => {
            if !(caller.has("workflows.write") || caller.has("*")) {
                return Ok(deny_perm("workflows.write"));
            }
            if caller.is_scoped() {
                return Ok(deny_scope());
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
            if let Err(deny) = ensure_workflow_in_scope(state, caller, id).await {
                return Ok(deny);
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
            // Scoped API clients cannot expand beyond mapped projects.
            if caller.is_scoped() {
                return Ok(deny_scope());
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
            if let Err(deny) = ensure_api_project_in_scope(state, caller, id).await {
                return Ok(deny);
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
                Ok(data) => Ok(text_result(true, filter_api_projects_by_scope(caller, data))),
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
            if let Err(deny) = ensure_api_project_in_scope(state, caller, id).await {
                return Ok(deny);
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
            if let Err(deny) = ensure_api_project_in_scope(state, caller, id).await {
                return Ok(deny);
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
            let include_values = caller.has("settings.manage") || caller.has("*");
            match state.app.mcp_list_variables(include_values).await {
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
        "list_api_clients" => {
            if !(caller.has("settings.manage") || caller.has("*")) {
                return Ok(deny_perm("settings.manage"));
            }
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(100) as usize;
            match state.app.mcp_list_api_clients(query, limit).await {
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
            if let Err(deny) = ensure_workflow_in_scope(state, caller, workflow_id).await {
                return Ok(deny);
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

fn apply_mcp_cors(headers: &mut HeaderMap, origins: &[String]) {
    // Never emit Access-Control-Allow-Origin: * while credential headers are allowed.
    let concrete: Vec<&String> = origins.iter().filter(|o| o.as_str() != "*").collect();
    let origin = concrete.first().map(|s| (*s).clone());
    if let Some(o) = origin {
        if let Ok(v) = HeaderValue::from_str(&o) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        }
    }
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, GET, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "authorization, content-type, accept, mcp-session-id, mcp-protocol-version, x-api-key, x-client-id, x-client-password, x-request-id",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("mcp-session-id, x-request-id"),
    );
}

fn admin_caller(sub: &str, label: &str) -> McpCaller {
    McpCaller {
        actor_id: sub.to_string(),
        actor: label.to_string(),
        permissions: vec!["*".into()],
        project_mappings: vec![],
        project_scope: vec![],
    }
}

/// Explicit local-only escape hatch. Never rely on BOTFLOW_AUTH_DISABLED alone for MCP.
fn mcp_allow_unauth() -> bool {
    std::env::var("MCP_ALLOW_UNAUTH")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

async fn authorize_mcp(state: &HttpState, headers: &HeaderMap) -> Result<McpCaller, Response> {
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
                // Always resolve permissions from DB — never trust JWT role alone for MCP.
                return authorize_user(state, &claims.sub).await;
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

    // Unauthenticated MCP only when explicitly opted in for local testing.
    if state.auth_disabled && mcp_allow_unauth() {
        return Ok(admin_caller("local", "local"));
    }

    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "Authorization required. Use Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password. MCP inherits that principal's roles."
        })),
    )
        .into_response())
}

async fn authorize_user(state: &HttpState, user_id: &str) -> Result<McpCaller, Response> {
    let user = match storage::find_user_by_id(&state.app.db, user_id).await {
        Ok(Some(u)) => u,
        Ok(None) => match storage::find_user_by_identity(&state.app.db, user_id).await {
            Ok(Some(u)) => u,
            Ok(None) => {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(json!({
                        "error": "JWT subject is not a known user; re-authenticate or use an API Integration client."
                    })),
                )
                    .into_response());
            }
            Err(e) => return Err(error_response(e)),
        },
        Err(e) => return Err(error_response(e)),
    };

    let perms = match storage::permissions_for_principal(&state.app.db, &user).await {
        Ok(p) => p,
        Err(e) => return Err(error_response(e)),
    };
    let resolved_id = user
        .get("id")
        .or_else(|| user.get("_id"))
        .and_then(|v| v.as_str())
        .unwrap_or(user_id)
        .to_string();
    let label = user
        .get("username")
        .or_else(|| user.get("email"))
        .or_else(|| user.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(user_id)
        .to_string();
    let caller = mcp_caller_from_principal(resolved_id, label, perms, &user);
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
    let caller = mcp_caller_from_principal(id, label, perms, &key);
    if !caller.can_use_mcp() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "API client has no Otto1890 Flow capabilities to use via MCP. Assign roles with workflows.read, workflows.write, execute, and/or api.invoke in API Integration."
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
            "error": "Principal has no Otto1890 Flow capabilities usable via MCP. MCP inherits user/API Integration roles (workflows.read/write, execute, api.invoke, …)."
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scoped_caller(scope: &[&str]) -> McpCaller {
        let project_scope: Vec<String> = scope.iter().map(|s| (*s).to_string()).collect();
        let project_mappings = project_scope
            .iter()
            .map(|id| {
                json!({
                    "projectId": id,
                    "mapped": true,
                    "accessTypes": ["public", "mcp"],
                    "allowedEndpointIds": [],
                    "allowedFlowIds": [],
                })
            })
            .collect();
        McpCaller {
            actor_id: "client".into(),
            actor: "client".into(),
            permissions: vec!["workflows.read".into(), "execute".into()],
            project_mappings,
            project_scope,
        }
    }

    fn caller_with(perms: &[&str]) -> McpCaller {
        let mut c = scoped_caller(&[]);
        c.permissions = perms.iter().map(|p| (*p).to_string()).collect();
        c
    }

    #[test]
    fn ui_resource_listed_only_for_callers_who_can_execute() {
        let flags = json!({});
        let runner = caller_with(&["execute"]);
        let listed = resources_list(&runner, &flags);
        let arr = listed["resources"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["uri"], mcp_ui::TABLE_RESOURCE_URI);
        assert_eq!(arr[0]["mimeType"], mcp_ui::TABLE_MIME);

        let reader = caller_with(&["workflows.read"]);
        assert!(resources_list(&reader, &flags)["resources"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn ui_resource_read_is_gated_like_the_tool() {
        let flags = json!({});
        let params = json!({ "uri": mcp_ui::TABLE_RESOURCE_URI });
        let ok = resources_read(&caller_with(&["execute"]), &flags, &params).unwrap();
        assert_eq!(ok["contents"][0]["mimeType"], mcp_ui::TABLE_MIME);
        assert!(ok["contents"][0]["text"].as_str().unwrap().contains("Content-Security-Policy"));

        // No execute permission -> same error as an unknown URI.
        let denied = resources_read(&caller_with(&["workflows.read"]), &flags, &params).unwrap_err();
        let unknown = resources_read(&caller_with(&["*"]), &flags, &json!({ "uri": "ui://nope" })).unwrap_err();
        assert_eq!(denied["code"], unknown["code"]);

        // Disabling the tool also hides the view.
        let off = json!({ "execute_workflow": false });
        assert!(resources_read(&caller_with(&["execute"]), &off, &params).is_err());
    }

    #[test]
    fn tools_list_links_ui_only_on_execute_workflow() {
        let listed = tools_list_from_registry(&caller_with(&["*"]), true, &json!({}), true);
        for tool in listed["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            if name == "execute_workflow" {
                assert_eq!(tool["_meta"]["ui"]["resourceUri"], mcp_ui::TABLE_RESOURCE_URI);
            } else {
                assert!(tool.get("_meta").is_none(), "{name} must not link a UI");
            }
        }
    }

    #[test]
    fn initialize_advertises_resources_and_ui_extension() {
        let init = initialize_result(&caller_with(&["*"]), false);
        assert!(init["capabilities"]["resources"].is_object());
        assert!(init["capabilities"]["extensions"]["io.modelcontextprotocol/ui"].is_object());
    }

    #[test]
    fn project_scope_matches_id_or_slug() {
        let caller = scoped_caller(&["proj-a", "wealth-api"]);
        assert!(caller.scope_allows_project_ids(&[Some("proj-a")]));
        assert!(caller.scope_allows_project_ids(&[Some("wealth-api")]));
        assert!(!caller.scope_allows_project_ids(&[Some("other")]));
        assert!(!caller.scope_allows_project_ids(&[None]));
    }

    #[test]
    fn empty_scope_allows_all() {
        let caller = scoped_caller(&[]);
        assert!(!caller.is_scoped());
        assert!(caller.scope_allows_project_ids(&[Some("anything")]));
    }

    #[test]
    fn filter_api_projects_keeps_only_scoped() {
        let caller = scoped_caller(&["keep-me"]);
        let data = json!({
            "projects": [
                { "id": "keep-me", "slug": "a" },
                { "id": "drop-me", "slug": "b" },
                { "_id": "x", "slug": "keep-me" }
            ],
            "count": 3
        });
        let filtered = filter_api_projects_by_scope(&caller, data);
        assert_eq!(filtered["count"], 2);
        assert_eq!(filtered["projects"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn filter_workflows_requires_api_project_id_in_scope() {
        let caller = scoped_caller(&["p1"]);
        let data = json!({
            "data": [
                { "id": "w1", "apiProjectId": "p1" },
                { "id": "w2", "apiProjectId": "p2" },
                { "id": "w3", "apiProjectId": null }
            ],
            "count": 3
        });
        let filtered = filter_workflow_search_by_scope(&caller, data);
        assert_eq!(filtered["count"], 1);
        assert_eq!(filtered["data"][0]["id"], "w1");
    }

    #[test]
    fn mcp_allow_unauth_defaults_off() {
        // Ensure the helper is not accidentally true without env (unit env is clean).
        std::env::remove_var("MCP_ALLOW_UNAUTH");
        assert!(!mcp_allow_unauth());
    }
}
