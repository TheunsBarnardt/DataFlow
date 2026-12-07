use crate::auth::AuthUser;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, patch, post},
    Json, Router,
};
use botflow_application_services::{
    export_data_api_csharp_zip, ApprovalStore, AppState, McpRateLimiter,
};
use botflow_security::{credentials, JwtAuth};
use botflow_workflow_model::WorkflowDoc;
use futures::stream::Stream;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

#[derive(Clone)]
pub struct HttpState {
    pub app: AppState,
    pub jwt: JwtAuth,
    pub auth_disabled: bool,
    pub mcp_rate_limiter: McpRateLimiter,
    pub approval_store: ApprovalStore,
}

pub fn router(app: AppState, cfg: crate::HttpConfig) -> Router {
    let state = HttpState {
        app,
        jwt: cfg.jwt,
        auth_disabled: cfg.auth_disabled,
        mcp_rate_limiter: McpRateLimiter::default(),
        approval_store: ApprovalStore::default(),
    };
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/health", get(health))
        .route("/api/v1/auth/login", post(login))
        .route("/api/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh_token))
        .route("/api/auth/refresh", post(refresh_token))
        .route("/api/project-access-types", get(list_project_access_types))
        .route("/api/v1/nodes", get(list_nodes))
        .route("/api/nodes", get(list_nodes))
        .route("/api/v1/workflows", get(list_workflows).post(create_workflow))
        .route("/api/workflows", get(list_workflows).post(create_workflow))
        .route("/api/v1/folders", get(list_folders).post(create_folder))
        .route("/api/folders", get(list_folders).post(create_folder))
        .route(
            "/api/v1/folders/{id}",
            get(get_folder).put(update_folder).delete(delete_folder),
        )
        .route(
            "/api/folders/{id}",
            get(get_folder).put(update_folder).delete(delete_folder),
        )
        .route(
            "/api/v1/workflows/{id}",
            get(get_workflow)
                .put(update_workflow)
                .patch(patch_workflow)
                .delete(delete_workflow),
        )
        .route(
            "/api/workflows/{id}",
            get(get_workflow)
                .put(update_workflow)
                .patch(patch_workflow)
                .delete(delete_workflow),
        )
        .route("/api/v1/workflows/{id}/validate", post(validate_workflow))
        .route("/api/workflows/{id}/validate", post(validate_workflow))
        .route(
            "/api/v1/workflows/{id}/readiness",
            get(workflow_readiness),
        )
        .route("/api/workflows/{id}/readiness", get(workflow_readiness))
        .route(
            "/api/v1/workflows/{id}/activate",
            post(activate_workflow),
        )
        .route("/api/workflows/{id}/activate", post(activate_workflow))
        .route("/api/v1/workflows/{id}/run", post(run_workflow))
        .route("/api/workflows/{id}/run", post(run_workflow))
        .route(
            "/api/v1/workflows/{id}/execute-node",
            post(execute_node),
        )
        .route("/api/workflows/{id}/execute-node", post(execute_node))
        .route("/api/v1/runs", get(list_runs))
        .route("/api/runs", get(list_runs))
        .route("/api/v1/runs/{id}", get(get_run))
        .route("/api/runs/{id}", get(get_run))
        .route("/api/v1/runs/{id}/steps/{index}", get(get_run_step))
        .route("/api/runs/{id}/steps/{index}", get(get_run_step))
        .route("/api/v1/runs/{id}/cancel", post(cancel_run))
        .route("/api/runs", axum::routing::delete(clear_runs))
        .route("/api/v1/events", get(sse_events))
        .route("/api/events", get(sse_events))
        .route("/api/v1/webhooks/{path}", post(webhook_ingress))
        .route("/hooks/{path}", post(webhook_ingress))
        .route("/form/{path}", get(form_get).post(form_post))
        .route("/form-test/{path}", get(form_get_test).post(form_post_test))
        .route("/api/v1/form/{path}", get(form_get).post(form_post))
        .route(
            "/api/v1/form-test/{path}",
            get(form_get_test).post(form_post_test),
        )
        .route("/api/credentials", get(list_credentials).post(create_credential))
        .route("/api/v1/credentials", get(list_credentials).post(create_credential))
        .route(
            "/api/credentials/test",
            post(test_credential_connection),
        )
        .route(
            "/api/v1/credentials/test",
            post(test_credential_connection),
        )
        .route(
            "/api/credentials/{id}",
            get(get_credential)
                .put(update_credential)
                .delete(delete_credential),
        )
        .route(
            "/api/credentials/{id}/mssql/procedures",
            post(mssql_list_procedures),
        )
        .route(
            "/api/credentials/{id}/mssql/procedures/signature",
            post(mssql_procedure_signature),
        )
        .route("/api/variables", get(list_variables).post(upsert_variable))
        .route("/api/v1/variables", get(list_variables).post(upsert_variable))
        .route(
            "/api/variables/{id}",
            axum::routing::put(upsert_variable).delete(delete_variable_by_id),
        )
        .route("/api/webhooks", get(list_webhooks).post(upsert_webhook))
        .route("/api/v1/webhooks", get(list_webhooks).post(upsert_webhook))
        .route("/api/schedules", get(list_schedules).post(upsert_schedule))
        .route("/api/v1/schedules", get(list_schedules).post(upsert_schedule))
        .route("/api/audit", get(list_audit))
        .route("/api/v1/audit", get(list_audit))
        .route("/api/insights", get(insights))
        .route("/api/v1/insights", get(insights))
        .route("/api/me", get(me).patch(patch_me))
        .route("/api/users", get(list_users_handler).post(create_user_handler))
        .route(
            "/api/users/{id}",
            patch(patch_user_handler).delete(delete_user_handler),
        )
        .route(
            "/api/settings/authentication",
            get(get_authentication_settings_handler).patch(patch_authentication_settings_handler),
        )
        .route(
            "/api/settings/agent",
            get(get_agent_settings_handler).patch(patch_agent_settings_handler),
        )
        .route("/api/settings/agent/test", post(test_agent_settings_handler))
        .route(
            "/api/settings/agent/models",
            post(list_agent_models_handler),
        )
        .route(
            "/api/settings/agent/cli-status",
            get(agent_cli_status_handler),
        )
        .route(
            "/api/settings/agent/cli-login",
            post(agent_cli_login_handler),
        )
        .route(
            "/api/settings/api-keys",
            get(list_api_keys_handler).post(create_api_key_handler),
        )
        .route(
            "/api/settings/api-keys/{key_id}",
            patch(patch_api_key_handler).delete(delete_api_key_handler),
        )
        .route(
            "/api/api-projects",
            get(list_api_projects).post(create_api_project),
        )
        .route(
            "/api/api-projects/{id}",
            get(get_api_project)
                .put(update_api_project)
                .delete(delete_api_project),
        )
        .route(
            "/api/api-projects/{id}/endpoints",
            post(create_api_endpoint),
        )
        .route(
            "/api/api-projects/{id}/export/csharp",
            get(export_api_project_csharp),
        )
        .merge(crate::platform_auth_routes::platform_auth_router())
        .merge(crate::agent_routes::router())
        .merge(crate::mcp_routes::router())
        .merge(crate::mongodb_routes::router())
        .merge(crate::context_routes::router())
        .with_state(state)
}

#[derive(Default, Clone)]
struct LocalProfileOverlay {
    name: Option<String>,
    company_name: Option<String>,
    email: Option<String>,
}

static LOCAL_PROFILE: LazyLock<Mutex<LocalProfileOverlay>> =
    LazyLock::new(|| Mutex::new(LocalProfileOverlay::default()));

fn default_local_user() -> Value {
    json!({
        "id": "local",
        "name": "Local",
        "email": "local@botflow",
        "username": "local",
        "role": "admin",
        "companyName": "",
        "status": "active",
    })
}

fn apply_local_overlay(mut user: Value) -> Value {
    let overlay = LOCAL_PROFILE.lock().ok();
    if let Some(overlay) = overlay {
        if let Some(name) = overlay.name.as_deref().filter(|s| !s.is_empty()) {
            user["name"] = json!(name);
        }
        if let Some(company) = overlay.company_name.as_ref() {
            user["companyName"] = json!(company);
        }
        if let Some(email) = overlay.email.as_deref().filter(|s| !s.is_empty()) {
            user["email"] = json!(email);
        }
    }
    user
}

const LOCAL_USER_ID: &str = "local";

/// Keep legacy `role` in sync with `instanceRoleIds[0]` for UI consumers.
fn normalize_me_user(mut u: Value) -> Value {
    let primary = botflow_storage::principal_instance_role_ids(&u)
        .into_iter()
        .next();
    if let Some(role) = primary {
        u["role"] = json!(role);
    }
    u
}

async fn resolve_me_user(state: &HttpState, user: &AuthUser) -> Value {
    if state.auth_disabled {
        if let Ok(Some(u)) = botflow_storage::find_user_by_id(&state.app.db, LOCAL_USER_ID).await {
            return apply_local_overlay(normalize_me_user(u));
        }
        return apply_local_overlay(normalize_me_user(default_local_user()));
    }
    if let Ok(Some(u)) = botflow_storage::find_user_by_identity(&state.app.db, &user.sub).await {
        return normalize_me_user(u);
    }
    normalize_me_user(json!({
        "id": user.sub,
        "name": user.sub,
        "email": format!("{}@botflow", user.sub),
        "username": user.sub,
        "role": user.role,
        "instanceRoleIds": [user.role],
        "companyName": "",
        "status": "active",
    }))
}

async fn me(State(state): State<HttpState>, user: AuthUser) -> Response {
    let mut u = resolve_me_user(&state, &user).await;
    // Effective permissions let the Studio hide nav entries the caller can't use.
    let permissions: Vec<String> = if state.auth_disabled {
        vec!["*".to_string()]
    } else {
        botflow_storage::build_auth_context(&state.app.db, &user.sub, &user.role)
            .await
            .ok()
            .and_then(|auth| {
                auth.get("permissions").and_then(|v| v.as_array()).map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default()
    };
    u["permissions"] = json!(permissions);
    Json(json!({ "user": u })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchMeBody {
    name: Option<String>,
    company_name: Option<String>,
    email: Option<String>,
    current_password: Option<String>,
    new_password: Option<String>,
}

fn env_admin_password_matches(identity: &str, password: &str) -> bool {
    let expected_user = std::env::var("BOTFLOW_ADMIN_USER").unwrap_or_else(|_| "admin".into());
    // No hardcoded default password — bootstrap only when BOTFLOW_ADMIN_PASSWORD is set.
    let Ok(expected_pass) = std::env::var("BOTFLOW_ADMIN_PASSWORD") else {
        return false;
    };
    if expected_pass.is_empty() {
        return false;
    }
    (identity == expected_user || identity == "admin" || identity == LOCAL_USER_ID)
        && password == expected_pass
}

async fn patch_me(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<PatchMeBody>,
) -> Response {
    let name = body.name.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let company = body.company_name.as_deref().map(str::trim);
    let email = body.email.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let new_password = body
        .new_password
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let current_password = body.current_password.as_deref().unwrap_or("");

    if name.is_none() && company.is_none() && email.is_none() && new_password.is_none() {
        let u = resolve_me_user(&state, &user).await;
        return Json(json!({ "user": u })).into_response();
    }

    if new_password.is_some() && current_password.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Current password is required to set a new password" })),
        )
            .into_response();
    }
    if let Some(pw) = new_password {
        if let Err(msg) = credentials::validate_password(pw) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": msg })),
            )
                .into_response();
        }
    }

    let identity = if state.auth_disabled {
        LOCAL_USER_ID.to_string()
    } else {
        user.sub.clone()
    };

    let existing = match botflow_storage::find_user_by_identity(&state.app.db, &identity).await {
        Ok(v) => v,
        Err(e) => return error_response(e),
    };
    let uid = existing
        .as_ref()
        .and_then(|u| u.get("id").and_then(|v| v.as_str()))
        .unwrap_or(&identity)
        .to_string();

    if let Some(e) = email {
        if let Err(msg) = credentials::validate_email(e) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": msg })),
            )
                .into_response();
        }
        match botflow_storage::email_taken_by_other(&state.app.db, e, &uid).await {
            Ok(true) => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": "Email is already in use" })),
                )
                    .into_response();
            }
            Ok(false) => {}
            Err(err) => return error_response(err),
        }
    }

    let mut password_hash: Option<String> = None;
    if let Some(pw) = new_password {
        let verified = match botflow_storage::verify_user_password(
            &state.app.db,
            &uid,
            current_password,
        )
        .await
        {
            Ok(true) => true,
            Ok(false) => {
                // Also try username/email identity, then env-admin bootstrap password.
                match botflow_storage::verify_user_password(
                    &state.app.db,
                    &identity,
                    current_password,
                )
                .await
                {
                    Ok(v) => v,
                    Err(e) => return error_response(e),
                }
            }
            Err(e) => return error_response(e),
        };
        let username = existing
            .as_ref()
            .and_then(|u| u.get("username").and_then(|v| v.as_str()))
            .unwrap_or(identity.as_str());
        if !verified
            && !env_admin_password_matches(&identity, current_password)
            && !env_admin_password_matches(username, current_password)
        {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Current password is incorrect" })),
            )
                .into_response();
        }
        password_hash = Some(botflow_storage::hash_local_password(pw));
    }

    if state.auth_disabled {
        if let Ok(mut overlay) = LOCAL_PROFILE.lock() {
            if let Some(n) = name {
                overlay.name = Some(n.to_string());
            }
            if let Some(c) = company {
                overlay.company_name = Some(c.to_string());
            }
            if let Some(e) = email {
                overlay.email = Some(e.to_string());
            }
        }
        let _ = botflow_storage::upsert_local_user_profile_ext(
            &state.app.db,
            LOCAL_USER_ID,
            name,
            company,
            email,
            password_hash.as_deref(),
        )
        .await;
        let u = resolve_me_user(&state, &user).await;
        return Json(json!({ "user": u })).into_response();
    }

    let mut set = mongodb::bson::Document::new();
    if let Some(n) = name {
        set.insert("name", n);
    }
    if let Some(c) = company {
        set.insert("companyName", c);
    }
    if let Some(e) = email {
        set.insert("email", e);
    }
    if let Some(hash) = password_hash {
        set.insert("password", hash);
    }
    set.insert("updatedAt", chrono::Utc::now().to_rfc3339());

    match existing {
        Some(_) => match botflow_storage::update_user_by_id(&state.app.db, &uid, set).await {
            Ok(Some(u)) => Json(json!({ "user": u })).into_response(),
            Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
            Err(e) => error_response(e),
        },
        None => {
            let u = resolve_me_user(&state, &user).await;
            Json(json!({ "user": u })).into_response()
        }
    }
}

async fn list_users_handler(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "roles.manage").await {
        return r;
    }
    match botflow_storage::list_users(&state.app.db).await {
        Ok(mut users) => {
            if users.is_empty() && state.auth_disabled {
                users.push(apply_local_overlay(default_local_user()));
            }
            Json(json!({ "users": users })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateUserBody {
    email: String,
    password: String,
    name: String,
    username: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    instance_role_ids: Option<Vec<String>>,
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    company_id: Option<String>,
    #[serde(default)]
    company_ids: Option<Vec<String>>,
    #[serde(default)]
    api_access: Option<Value>,
    #[serde(default)]
    project_mappings: Option<Value>,
    #[serde(default)]
    connect: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

async fn create_user_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<CreateUserBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "roles.manage").await {
        return r;
    }
    let email = body.email.trim();
    let name = body.name.trim();
    let username = body.username.trim();
    if email.is_empty() || body.password.is_empty() || name.is_empty() || username.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing required fields" })),
        )
            .into_response();
    }
    if let Err(msg) = credentials::validate_email(email) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": msg })),
        )
            .into_response();
    }
    if let Err(msg) = credentials::validate_password(&body.password) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": msg })),
        )
            .into_response();
    }
    match botflow_storage::email_taken_by_other(&state.app.db, email, "").await {
        Ok(true) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "Email is already in use" })),
            )
                .into_response();
        }
        Ok(false) => {}
        Err(err) => return error_response(err),
    }
    let role = body
        .role
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("editor");
    let role_ids = body
        .instance_role_ids
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![role.to_string()]);
    let company = body.company_name.as_deref().unwrap_or("");
    let company_id = body.company_id.as_deref().unwrap_or("");
    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let status = body.status.as_deref().unwrap_or("active");
    let connect = body.connect.as_deref().unwrap_or("grant");
    let mut doc = mongodb::bson::doc! {
        "id": &id,
        "kind": "user",
        "email": email,
        "name": name,
        "username": username.to_lowercase(),
        "displayUsername": username,
        "role": role_ids.first().map(|s| s.as_str()).unwrap_or(role),
        "instanceRoleIds": role_ids,
        "companyName": company,
        "companyId": company_id,
        "status": status,
        "connect": connect,
        "password": botflow_storage::hash_local_password(&body.password),
        "createdAt": &now,
        "updatedAt": &now,
    };
    if let Some(ids) = &body.company_ids {
        let arr: Vec<_> = ids
            .iter()
            .map(|s| mongodb::bson::Bson::String(s.clone()))
            .collect();
        doc.insert("companyIds", arr);
    }
    if let Some(mappings) = &body.project_mappings {
        match mongodb::bson::to_bson(mappings) {
            Ok(b) => {
                doc.insert("projectMappings", b);
            }
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
        }
    } else if let Some(access) = &body.api_access {
        let pids = botflow_storage::list_api_projects(&state.app.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| {
                p.get("_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| p.get("id").and_then(|v| v.as_str()))
                    .map(String::from)
            })
            .collect::<Vec<_>>();
        let mappings = botflow_storage::api_access_to_project_mappings(access, &pids);
        if let Ok(b) = mongodb::bson::to_bson(&mappings) {
            doc.insert("projectMappings", b);
        }
    } else {
        doc.insert("projectMappings", Vec::<mongodb::bson::Bson>::new());
    }
    match botflow_storage::insert_user(&state.app.db, doc).await {
        Ok(created) => {
            let (aid, alabel) = audit_actor(&user);
            let after = created.clone();
            let rname = created
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_string();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "user",
                "create",
                &id,
                &rname,
                None,
                Some(after),
            )
            .await;
            (StatusCode::CREATED, Json(json!({ "user": created }))).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchUserBody {
    role: Option<String>,
    #[serde(default)]
    instance_role_ids: Option<Vec<String>>,
    status: Option<String>,
    connect: Option<String>,
    company_name: Option<String>,
    company_id: Option<String>,
    company_ids: Option<Vec<String>>,
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    /// Optional password reset when editing a user (leave empty to keep current).
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    api_access: Option<Value>,
    #[serde(default)]
    project_mappings: Option<Value>,
    /// When true, clears user `apiAccess` so the role default applies again.
    #[serde(default)]
    clear_api_access: Option<bool>,
}

async fn patch_user_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PatchUserBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "roles.manage").await {
        return r;
    }
    let before = botflow_storage::find_user_by_id(&state.app.db, &id)
        .await
        .ok()
        .flatten();
    let mut set = mongodb::bson::Document::new();
    if let Some(role) = body.role.as_deref().filter(|s| !s.is_empty()) {
        set.insert("role", role);
        if body.instance_role_ids.is_none() {
            set.insert("instanceRoleIds", vec![role.to_string()]);
        }
    }
    if let Some(roles) = &body.instance_role_ids {
        let arr: Vec<_> = roles
            .iter()
            .map(|s| mongodb::bson::Bson::String(s.clone()))
            .collect();
        set.insert("instanceRoleIds", arr);
        if let Some(first) = roles.first() {
            set.insert("role", first.clone());
        }
    }
    if let Some(status) = body.status.as_deref().filter(|s| !s.is_empty()) {
        set.insert("status", status);
    }
    if let Some(connect) = body.connect.as_deref().filter(|s| !s.is_empty()) {
        set.insert("connect", connect);
    }
    if let Some(company) = body.company_name.as_ref() {
        set.insert("companyName", company);
    }
    if let Some(cid) = body.company_id.as_ref() {
        set.insert("companyId", cid);
    }
    if let Some(ids) = &body.company_ids {
        let arr: Vec<_> = ids
            .iter()
            .map(|s| mongodb::bson::Bson::String(s.clone()))
            .collect();
        set.insert("companyIds", arr);
    }
    if let Some(name) = body.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        set.insert("name", name);
    }
    let email = body
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(e) = email {
        if let Err(msg) = credentials::validate_email(e) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": msg })),
            )
                .into_response();
        }
        let unchanged = before
            .as_ref()
            .and_then(|u| u.get("email").and_then(|v| v.as_str()))
            .is_some_and(|cur| cur.trim().eq_ignore_ascii_case(e));
        if !unchanged {
            let self_id = before
                .as_ref()
                .and_then(|u| u.get("id").and_then(|v| v.as_str()))
                .unwrap_or(&id);
            match botflow_storage::email_taken_by_other(&state.app.db, e, self_id).await {
                Ok(true) => {
                    return (
                        StatusCode::CONFLICT,
                        Json(json!({ "error": "Email is already in use" })),
                    )
                        .into_response();
                }
                Ok(false) => {}
                Err(err) => return error_response(err),
            }
        }
        set.insert("email", e);
    }
    let new_password = body
        .password
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(pw) = new_password {
        if let Err(msg) = credentials::validate_password(pw) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": msg })),
            )
                .into_response();
        }
        set.insert("password", botflow_storage::hash_local_password(pw));
    }
    if let Some(mappings) = &body.project_mappings {
        match mongodb::bson::to_bson(mappings) {
            Ok(b) => {
                set.insert("projectMappings", b);
            }
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
        }
    } else if body.clear_api_access.unwrap_or(false) {
        // Handled via $unset below.
    } else if let Some(access) = &body.api_access {
        let pids = botflow_storage::list_api_projects(&state.app.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| {
                p.get("_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| p.get("id").and_then(|v| v.as_str()))
                    .map(String::from)
            })
            .collect::<Vec<_>>();
        let mappings = botflow_storage::api_access_to_project_mappings(access, &pids);
        if let Ok(b) = mongodb::bson::to_bson(&mappings) {
            set.insert("projectMappings", b);
        }
    }
    let clear_access = body.clear_api_access.unwrap_or(false);
    if set.is_empty() && !clear_access {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No updates" })),
        )
            .into_response();
    }
    set.insert("updatedAt", chrono::Utc::now().to_rfc3339());

    if id == "local" && state.auth_disabled {
        if let Ok(mut overlay) = LOCAL_PROFILE.lock() {
            if let Some(name) = body.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                overlay.name = Some(name.to_string());
            }
            if let Some(company) = body.company_name.as_ref() {
                overlay.company_name = Some(company.clone());
            }
            if let Some(e) = email {
                overlay.email = Some(e.to_string());
            }
        }
        let password_hash = new_password.map(botflow_storage::hash_local_password);
        let _ = botflow_storage::upsert_local_user_profile_ext(
            &state.app.db,
            "local",
            body.name.as_deref().map(str::trim),
            body.company_name.as_deref(),
            email,
            password_hash.as_deref(),
        )
        .await;
        let user = apply_local_overlay(default_local_user());
        return Json(json!({ "user": user })).into_response();
    }

    let unset = if clear_access {
        mongodb::bson::doc! { "apiAccess": "" }
    } else {
        mongodb::bson::Document::new()
    };
    match botflow_storage::update_user_by_id_with_unset(&state.app.db, &id, set, unset).await {
        Ok(Some(updated)) => {
            let (aid, alabel) = audit_actor(&user);
            let rname = updated
                .get("name")
                .and_then(|v| v.as_str())
                .or_else(|| before.as_ref().and_then(|b| b.get("name").and_then(|v| v.as_str())))
                .unwrap_or(&id)
                .to_string();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "user",
                "update",
                &id,
                &rname,
                before,
                Some(updated.clone()),
            )
            .await;
            Json(json!({ "user": updated })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn delete_user_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "roles.manage").await {
        return r;
    }
    if id == user.sub || (id == LOCAL_USER_ID && state.auth_disabled) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "cannot delete the signed-in user" })),
        )
            .into_response();
    }
    let before = botflow_storage::find_user_by_id(&state.app.db, &id)
        .await
        .ok()
        .flatten();
    let rname = before
        .as_ref()
        .and_then(|u| {
            u.get("username")
                .and_then(|v| v.as_str())
                .or_else(|| u.get("name").and_then(|v| v.as_str()))
        })
        .unwrap_or(&id)
        .to_string();
    match botflow_storage::delete_user(&state.app.db, &id).await {
        Ok(true) => {
            let (aid, alabel) = audit_actor(&user);
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "user",
                "delete",
                &id,
                &rname,
                before,
                None,
            )
            .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn get_authentication_settings_handler(
    State(state): State<HttpState>,
    _user: AuthUser,
) -> Response {
    match botflow_storage::get_authentication_settings(&state.app.db).await {
        Ok(settings) => {
            let public = botflow_storage::public_authentication_settings(&settings);
            Json(json!({ "settings": public })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn get_agent_settings_handler(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match state.app.public_agent_settings().await {
        Ok(settings) => Json(json!({ "settings": settings })).into_response(),
        Err(e) => error_response(e),
    }
}

async fn patch_agent_settings_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    match state.app.update_agent_settings(body).await {
        Ok(settings) => Json(json!({ "settings": settings })).into_response(),
        Err(e) => error_response(e),
    }
}

async fn test_agent_settings_handler(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match state.app.test_agent_settings().await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

async fn list_agent_models_handler(
    State(state): State<HttpState>,
    _user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    match state.app.list_agent_models(body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Debug, serde::Deserialize)]
struct AgentCliQuery {
    provider: Option<String>,
}

async fn agent_cli_status_handler(
    State(state): State<HttpState>,
    _user: AuthUser,
    Query(q): Query<AgentCliQuery>,
) -> Response {
    let provider = q.provider.as_deref().unwrap_or("cursor");
    match state.app.agent_cli_status(provider).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

async fn agent_cli_login_handler(
    State(state): State<HttpState>,
    _user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    let provider = body
        .get("provider")
        .and_then(|v| v.as_str())
        .unwrap_or("cursor");
    match state.app.agent_cli_login(provider).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

async fn list_api_keys_handler(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "keys.manage").await {
        return r;
    }
    match botflow_storage::list_instance_api_keys(&state.app.db).await {
        Ok(api_keys) => {
            let total = api_keys.len();
            Json(json!({ "apiKeys": api_keys, "total": total })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateApiKeyBody {
    name: Option<String>,
    expires_in: Option<i64>,
    metadata: Option<Value>,
}

async fn create_api_key_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<CreateApiKeyBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "keys.manage").await {
        return r;
    }
    let name = body.name.unwrap_or_default();
    let (aid, alabel) = audit_actor(&user);
    match botflow_storage::create_instance_api_key(
        &state.app.db,
        botflow_storage::CreateInstanceApiKeyInput {
            name: name.clone(),
            user_id: Some(user.sub.clone()),
            expires_in_secs: body.expires_in,
            metadata: body.metadata,
        },
    )
    .await
    {
        Ok(created) => {
            let mut key = created.public.clone();
            let kid = created
                .public
                .get("id")
                .or_else(|| created.public.get("_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // Keep an encrypted copy so Settings → MCP can show ready-to-paste credentials.
            let client_password = created
                .public
                .get("clientPassword")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !kid.is_empty() {
                if let Ok(enc) = state.app.secrets.encrypt_json(&json!({
                    "apiKey": created.secret,
                    "clientPassword": client_password,
                })) {
                    let _ =
                        botflow_storage::set_instance_api_key_secret_enc(&state.app.db, &kid, &enc)
                            .await;
                }
            }
            if let Some(obj) = key.as_object_mut() {
                obj.insert("key".into(), Value::String(created.secret));
            }
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiKey",
                "create",
                &kid,
                &name,
                None,
                Some(created.public),
            )
            .await;
            Json(json!({ "key": key })).into_response()
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("name required") {
                (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
            } else {
                error_response(e)
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchApiKeyBody {
    enabled: Option<bool>,
    name: Option<String>,
    metadata: Option<Value>,
    #[serde(default)]
    project_mappings: Option<Value>,
    #[serde(default)]
    instance_role_ids: Option<Vec<String>>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    connect: Option<String>,
}

async fn patch_api_key_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(key_id): Path<String>,
    Json(body): Json<PatchApiKeyBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "keys.manage").await {
        return r;
    }
    let before = botflow_storage::list_instance_api_keys(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|k| {
            k.get("id")
                .or_else(|| k.get("_id"))
                .and_then(|v| v.as_str())
                == Some(key_id.as_str())
        });
    let (aid, alabel) = audit_actor(&user);
    match botflow_storage::update_instance_api_key_ex(
        &state.app.db,
        &key_id,
        botflow_storage::UpdateInstanceApiKeyInput {
            enabled: body.enabled,
            name: body.name,
            metadata: body.metadata,
            project_mappings: body.project_mappings,
            instance_role_ids: body.instance_role_ids,
            status: body.status,
            connect: body.connect,
        },
    )
    .await
    {
        Ok(Some(key)) => {
            let rname = key
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&key_id)
                .to_string();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiKey",
                "update",
                &key_id,
                &rname,
                before,
                Some(key.clone()),
            )
            .await;
            Json(json!({ "key": key })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("No values to update") {
                (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
            } else {
                error_response(e)
            }
        }
    }
}

async fn delete_api_key_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(key_id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "keys.manage").await {
        return r;
    }
    let before = botflow_storage::list_instance_api_keys(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|k| {
            k.get("id")
                .or_else(|| k.get("_id"))
                .and_then(|v| v.as_str())
                == Some(key_id.as_str())
        });
    let rname = before
        .as_ref()
        .and_then(|k| k.get("name").and_then(|v| v.as_str()))
        .unwrap_or(&key_id)
        .to_string();
    match botflow_storage::delete_instance_api_key(&state.app.db, &key_id).await {
        Ok(true) => {
            let (aid, alabel) = audit_actor(&user);
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiKey",
                "delete",
                &key_id,
                &rname,
                before,
                None,
            )
            .await;
            Json(json!({ "success": true })).into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn patch_authentication_settings_handler(
    State(state): State<HttpState>,
    user: AuthUser,
    body: Option<Json<Value>>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let incoming = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    match botflow_storage::get_authentication_settings(&state.app.db).await {
        Ok(current) => {
            let before_public = botflow_storage::public_authentication_settings(&current);
            let mut next = current;
            if let Some(mfa) = incoming.get("mfaEnforced").and_then(|v| v.as_bool()) {
                next["mfaEnforced"] = json!(mfa);
            }
            if let Some(sso) = incoming.get("sso") {
                deep_merge_json(&mut next["sso"], sso);
            }
            if let Some(ldap) = incoming.get("ldap") {
                deep_merge_json(&mut next["ldap"], ldap);
            }
            match botflow_storage::save_authentication_settings(&state.app.db, next.clone()).await {
                Ok(saved) => {
                    let public = botflow_storage::public_authentication_settings(&saved);
                    let (aid, alabel) = audit_actor(&user);
                    let _ = botflow_storage::record_change(
                        &state.app.db,
                        aid,
                        alabel,
                        "authSettings",
                        "update",
                        "authentication",
                        "authentication",
                        Some(before_public),
                        Some(public.clone()),
                    )
                    .await;
                    Json(json!({ "settings": public })).into_response()
                }
                Err(e) => error_response(e),
            }
        }
        Err(e) => error_response(e),
    }
}

fn deep_merge_json(base: &mut Value, patch: &Value) {
    let Value::Object(base_map) = base else {
        return;
    };
    let Some(patch_map) = patch.as_object() else {
        return;
    };
    for (key, value) in patch_map {
        if let Some(existing) = base_map.get_mut(key) {
            if existing.is_object() && value.is_object() {
                deep_merge_json(existing, value);
                continue;
            }
        }
        base_map.insert(key.clone(), value.clone());
    }
}

async fn delete_variable_by_id(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let before = botflow_storage::list_variables(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|v| v.id.as_deref() == Some(id.as_str()) || v.key == id)
        .and_then(|v| serde_json::to_value(v).ok());
    let rname = before
        .as_ref()
        .and_then(|v| v.get("key").and_then(|k| k.as_str()))
        .unwrap_or(&id)
        .to_string();
    match botflow_storage::delete_variable(&state.app.db, &id).await {
        Ok(true) => {
            let (aid, alabel) = audit_actor(&user);
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "variable",
                "delete",
                &id,
                &rname,
                before,
                None,
            )
            .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn health(State(state): State<HttpState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "service": "botflow-server",
        "version": env!("CARGO_PKG_VERSION"),
        "rabbitmq": {
            "configured": state.app.mq.is_some(),
            "queue": botflow_application_services::JOBS_QUEUE,
        },
    }))
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
    /// When true (desktop Studio), require `studio.access`.
    #[serde(default)]
    studio: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshReq {
    refresh_token: String,
    #[serde(default)]
    studio: Option<bool>,
}

async fn issue_user_session(
    state: &HttpState,
    principal_id: &str,
    role: &str,
    for_studio: bool,
) -> Response {
    let auth = match botflow_storage::build_auth_context(&state.app.db, principal_id, role).await {
        Ok(a) => a,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };
    if !botflow_storage::principal_can_connect(&auth) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "login disabled or connect denied" })),
        )
            .into_response();
    }
    let studio_ok = auth
        .get("studioAccess")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if for_studio && !studio_ok {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "This account can call APIs only; it cannot open Otto1890 Flow Studio.",
                "code": "studio_access_required",
            })),
        )
            .into_response();
    }
    let primary_role = auth
        .get("role")
        .and_then(|v| v.as_str())
        .unwrap_or(role);
    let sub = auth
        .get("sub")
        .and_then(|v| v.as_str())
        .unwrap_or(principal_id);
    let token = match state.jwt.issue(sub, primary_role) {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };
    let refresh = botflow_storage::new_refresh_token();
    let exp = chrono::Utc::now() + chrono::Duration::days(30);
    let _ = botflow_storage::store_refresh_token(&state.app.db, sub, &refresh, exp).await;
    Json(json!({
        "token": token,
        "accessToken": token,
        "refreshToken": refresh,
        "role": primary_role,
        "auth": auth,
    }))
    .into_response()
}

async fn login(State(state): State<HttpState>, Json(body): Json<LoginReq>) -> Response {
    let for_studio = body.studio.unwrap_or(true);
    // Prefer Mongo user store; fall back to env admin for bootstrap.
    if let Ok(Some(u)) =
        botflow_storage::find_user_by_identity(&state.app.db, body.username.trim()).await
    {
        match botflow_storage::verify_user_password(
            &state.app.db,
            body.username.trim(),
            &body.password,
        )
        .await
        {
            Ok(true) => {
                let role = botflow_storage::principal_instance_role_ids(&u)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| {
                        u.get("role")
                            .and_then(|v| v.as_str())
                            .unwrap_or("editor")
                            .to_string()
                    });
                let sub = u
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or(body.username.trim());
                return issue_user_session(&state, sub, &role, for_studio).await;
            }
            Ok(false) => {}
            Err(e) => return error_response(e),
        }
    }
    // Env bootstrap only when BOTFLOW_ADMIN_PASSWORD is explicitly configured (no hardcoded default).
    let expected_user = std::env::var("BOTFLOW_ADMIN_USER").unwrap_or_else(|_| "admin".into());
    let Ok(expected_pass) = std::env::var("BOTFLOW_ADMIN_PASSWORD") else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid credentials" })),
        )
            .into_response();
    };
    if expected_pass.is_empty()
        || body.username != expected_user
        || body.password != expected_pass
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid credentials" })),
        )
            .into_response();
    }
    // Env bootstrap: if a matching user already exists, use their document id/role
    // so JWT sub + sidebar role match /api/me (not a synthetic "editor").
    if let Ok(Some(u)) =
        botflow_storage::find_user_by_identity(&state.app.db, body.username.trim()).await
    {
        let role = botflow_storage::principal_instance_role_ids(&u)
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                u.get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("admin")
                    .to_string()
            });
        let sub = u
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(body.username.trim());
        return issue_user_session(&state, sub, &role, for_studio).await;
    }
    issue_user_session(&state, &body.username, "admin", for_studio).await
}

async fn refresh_token(State(state): State<HttpState>, Json(body): Json<RefreshReq>) -> Response {
    let for_studio = body.studio.unwrap_or(true);
    let Some(principal_id) =
        botflow_storage::consume_refresh_token(&state.app.db, body.refresh_token.trim())
            .await
            .ok()
            .flatten()
    else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid refresh token" })),
        )
            .into_response();
    };
    // Resolve by id, then username/email (legacy env-bootstrap tokens used username as sub).
    let user = match botflow_storage::find_user_by_id(&state.app.db, &principal_id).await {
        Ok(Some(u)) => Some(u),
        _ => botflow_storage::find_user_by_identity(&state.app.db, &principal_id)
            .await
            .ok()
            .flatten(),
    };
    let (sub, role) = if let Some(u) = user {
        let role = botflow_storage::principal_instance_role_ids(&u)
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                u.get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("editor")
                    .to_string()
            });
        let sub = u
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(principal_id.as_str())
            .to_string();
        (sub, role)
    } else {
        (principal_id.clone(), "editor".into())
    };
    issue_user_session(&state, &sub, &role, for_studio).await
}

async fn list_project_access_types() -> Json<Value> {
    Json(json!({ "accessTypes": botflow_storage::project_access_types() }))
}

async fn require_studio(state: &HttpState, user: &AuthUser) -> Result<Value, Response> {
    if state.auth_disabled {
        return Ok(json!({
            "sub": user.sub,
            "role": "admin",
            "permissions": ["*"],
            "studioAccess": true,
            "auditViewAll": true,
        }));
    }
    let auth = botflow_storage::build_auth_context(&state.app.db, &user.sub, &user.role)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response()
        })?;
    let ok = auth
        .get("studioAccess")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !ok {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "Studio access required",
                "code": "studio_access_required",
            })),
        )
            .into_response());
    }
    Ok(auth)
}

/// Resolve permissions for a studio/JWT user and require `permission`.
///
/// Uses the same auth context as Studio (`build_auth_context`) so env-bootstrap
/// admins whose JWT role is `admin` but who have no Mongo user document still
/// get role permissions (including `credentials.manage`).
pub(crate) async fn require_permission(
    state: &HttpState,
    user: &AuthUser,
    permission: &str,
) -> Result<(), Response> {
    if state.auth_disabled {
        return Ok(());
    }
    let auth = botflow_storage::build_auth_context(&state.app.db, &user.sub, &user.role)
        .await
        .map_err(error_response)?;
    let perms: Vec<String> = auth
        .get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if botflow_storage::permissions_include(&perms, "*")
        || botflow_storage::permissions_include(&perms, permission)
    {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": format!("missing permission: {permission}"),
            "code": "permission_denied",
        })),
    )
        .into_response())
}

async fn list_nodes(State(state): State<HttpState>, _user: AuthUser) -> Json<Value> {
    let nodes: Vec<Value> = state
        .app
        .registry
        .list_metadata()
        .into_iter()
        .map(|m| {
            let ready = botflow_nodes_core::is_runtime_ready(&m.type_name);
            json!({
                "type": m.type_name,
                "label": m.display_name,
                "category": m.category,
                "description": m.description,
                "isTrigger": m.is_trigger,
                "version": m.version,
                "runtimeReady": ready,
                "isAi": botflow_nodes_core::is_ai_node(&m.type_name),
            })
        })
        .collect();
    Json(json!({ "nodes": nodes }))
}

async fn list_workflows(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.list_workflows().await {
        // Omit nodes/edges — list UIs only need metadata; open loads GET /api/workflows/{id}.
        Ok(list) => Json(json!({
            "workflows": list.iter().map(workflow_list_summary).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => error_response(e),
    }
}

async fn list_folders(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.list_folders().await {
        Ok(list) => Json(json!({ "folders": list })).into_response(),
        Err(e) => error_response(e),
    }
}

async fn get_folder(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.get_folder(&id).await {
        Ok(Some(folder)) => Json(json!({ "folder": folder })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn create_folder(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("New folder")
        .trim()
        .to_string();
    let parent_id = body
        .get("parentId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let sort_order = body
        .get("sortOrder")
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;
    let folder = botflow_workflow_model::FolderDoc {
        id: None,
        name: if name.is_empty() {
            "New folder".into()
        } else {
            name
        },
        parent_id,
        sort_order,
        created_at: None,
        updated_at: None,
    };
    match state.app.create_folder(folder).await {
        Ok(folder) => (StatusCode::CREATED, Json(json!({ "folder": folder }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn update_folder(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let existing = match state.app.get_folder(&id).await {
        Ok(Some(f)) => f,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(e) => return error_response(e),
    };
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(existing.name);
    let parent_id = if body.get("parentId").is_some() {
        body.get("parentId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    } else {
        existing.parent_id
    };
    let sort_order = body
        .get("sortOrder")
        .and_then(|v| v.as_i64())
        .map(|n| n as i32)
        .unwrap_or(existing.sort_order);
    let folder = botflow_workflow_model::FolderDoc {
        id: Some(id.clone()),
        name,
        parent_id,
        sort_order,
        created_at: existing.created_at,
        updated_at: None,
    };
    match state.app.update_folder(&id, folder).await {
        Ok(Some(folder)) => Json(json!({ "folder": folder })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn delete_folder(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    match state.app.delete_folder(&id).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn get_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.get_workflow(&id).await {
        Ok(Some(wf)) => Json(json!({ "workflow": wf })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn create_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(wf): Json<WorkflowDoc>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let (aid, alabel) = audit_actor(&user);
    match state.app.create_workflow_as(wf, aid, alabel).await {
        Ok(wf) => (StatusCode::CREATED, Json(json!({ "workflow": wf }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn update_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(wf): Json<WorkflowDoc>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let (aid, alabel) = audit_actor(&user);
    match state.app.update_workflow_as(&id, wf, aid, alabel).await {
        Ok(Some(wf)) => Json(json!({ "workflow": wf })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn patch_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(patch): Json<Value>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let (aid, alabel) = audit_actor(&user);
    match state.app.patch_workflow_as(&id, patch, aid, alabel).await {
        Ok(Some(wf)) => {
            let readiness = state.app.workflow_readiness(&wf);
            Json(json!({ "workflow": wf, "readiness": readiness.to_json() })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn workflow_readiness(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.get_workflow(&id).await {
        Ok(Some(wf)) => {
            let readiness = state.app.workflow_readiness(&wf);
            Json(json!({ "readiness": readiness.to_json() })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivateBody {
    cron: Option<String>,
}

async fn activate_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    body: Option<Json<ActivateBody>>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let (aid, alabel) = audit_actor(&user);
    let cron = body.and_then(|b| b.0.cron);
    match state.app.activate_workflow(&id, cron, aid, alabel).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

async fn delete_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let (aid, alabel) = audit_actor(&user);
    match state.app.delete_workflow_as(&id, aid, alabel).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn validate_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match state.app.get_workflow(&id).await {
        Ok(Some(wf)) => {
            let result = state.app.validate(&wf).await;
            let readiness = state.app.workflow_readiness(&wf);
            Json(json!({
                "ok": result.ok(),
                "issues": result.issues,
                "readiness": readiness.to_json(),
            }))
            .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct RunBody {
    /// Missing / null → `{}` so triggers are not fed `[null]`.
    #[serde(default)]
    input: Option<Value>,
}

/// Studio `/run` puts the session token in `headers.Authorization`, but Data Api
/// resolves the caller from a `jwt` envelope (same shape as public `/apis/...`).
/// Inject that envelope from the authenticated Studio user when missing.
async fn inject_studio_principal(state: &HttpState, user: &AuthUser, mut input: Value) -> Value {
    let me = resolve_me_user(state, user).await;
    let display = me
        .get("displayUsername")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| me.get("username").and_then(|v| v.as_str()))
        .unwrap_or(user.sub.as_str());
    let username = me
        .get("username")
        .and_then(|v| v.as_str())
        .unwrap_or(display);
    let email = me
        .get("email")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let botflow = botflow_storage::build_auth_context(&state.app.db, &user.sub, &user.role)
        .await
        .unwrap_or_else(|_| {
            json!({
                "sub": user.sub,
                "role": user.role,
                "username": username,
                "displayUsername": display,
                "permissions": [],
            })
        });
    // Ensure username fields exist even on older auth-context shapes.
    let mut botflow = botflow;
    if let Some(obj) = botflow.as_object_mut() {
        obj.entry("username".to_string())
            .or_insert_with(|| json!(username));
        obj.entry("displayUsername".to_string())
            .or_insert_with(|| json!(display));
    }
    let jwt = json!({
        "sub": user.sub,
        "role": user.role,
        "preferred_username": display,
        "unique_name": display,
        "upn": email,
        "botflow": botflow,
    });

    match input {
        Value::Null => json!({ "jwt": jwt }),
        Value::Object(ref mut obj) => {
            obj.entry("jwt".to_string()).or_insert(jwt);
            input
        }
        Value::Array(ref mut items) => {
            for item in items.iter_mut() {
                if let Value::Object(obj) = item {
                    obj.entry("jwt".to_string()).or_insert_with(|| jwt.clone());
                }
            }
            if items.is_empty() {
                items.push(json!({ "jwt": jwt }));
            }
            input
        }
        other => json!({ "payload": other, "jwt": jwt }),
    }
}

async fn run_workflow(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    body: Option<Json<RunBody>>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "execute").await {
        return r;
    }
    let input = match body {
        None => json!({ "from": "api" }),
        Some(Json(b)) => match b.input {
            None | Some(Value::Null) => json!({}),
            Some(v) => v,
        },
    };
    let input = inject_studio_principal(&state, &user, input).await;
    match botflow_application_services::with_run_actor(&user.sub, state.app.run_workflow(&id, input))
        .await
    {
        Ok(run) => Json(json!({ "run": run.to_ui_json() })).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct ExecuteNodeBody {
    #[serde(rename = "nodeId")]
    node_id: String,
    #[serde(default)]
    input: Option<Value>,
    #[serde(default)]
    parameters: Option<Value>,
}

async fn execute_node(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ExecuteNodeBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "execute").await {
        return r;
    }
    let input = match body.input {
        None | Some(Value::Null) => None,
        Some(v) => Some(inject_studio_principal(&state, &user, v).await),
    };
    // When the client omits input, still seed a jwt-only item for Data Api.
    let input = match input {
        Some(v) => Some(v),
        None => Some(inject_studio_principal(&state, &user, json!({})).await),
    };
    match state
        .app
        .execute_single_node(&id, &body.node_id, input, body.parameters)
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct RunsQuery {
    #[serde(default, rename = "workflowId", alias = "workflow_id")]
    workflow_id: Option<String>,
}

async fn list_runs(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<RunsQuery>,
) -> Response {
    // Run history is private: only runs started by the caller are listed.
    match state.app.list_runs(q.workflow_id.as_deref(), &user.sub).await {
        // Wrap to match TypeScript UI: { runs: [...] }
        // Summary only — full step I/O is fetched via GET /api/runs/:id.
        Ok(list) => {
            let runs: Vec<Value> = list.iter().map(|r| r.to_ui_json_summary()).collect();
            Json(json!({ "runs": runs })).into_response()
        }
        Err(e) => error_response(e),
    }
}

fn run_not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
}

async fn get_run(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if !state.app.run_owned_by(&id, &user.sub).await {
        return run_not_found();
    }
    match state.app.get_run_summary(&id).await {
        // Summary first — step I/O is loaded on demand via /steps/{index}.
        Ok(Some(run)) => Json(json!({ "run": run.to_ui_json_summary() })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn get_run_step(
    State(state): State<HttpState>,
    user: AuthUser,
    Path((id, index)): Path<(String, usize)>,
) -> Response {
    if !state.app.run_owned_by(&id, &user.sub).await {
        return run_not_found();
    }
    match state.app.get_run_step(&id, index).await {
        Ok(Some(step)) => Json(json!({
            "step": {
                "index": index,
                "nodeId": step.node_id,
                "nodeName": step.node_name.clone().unwrap_or_else(|| step.node_id.clone()),
                "status": step.status,
                "startedAt": step.started_at,
                "finishedAt": step.finished_at,
                "input": step.input,
                "output": step.output,
                "error": step.error,
            }
        }))
        .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "step not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn cancel_run(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if !state.app.run_owned_by(&id, &user.sub).await {
        return run_not_found();
    }
    match state.app.cancel_run(&id).await {
        Ok(true) => Json(json!({ "cancelled": true })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "run not active" })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct SseQuery {
    run_id: Option<String>,
}

async fn sse_events(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<SseQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.app.events.subscribe();
    let run_filter = q.run_id;
    let app = state.app.clone();
    let actor = user.sub.clone();
    // Per-stream ownership cache: run_id -> owned by this caller. Events for runs the
    // caller does not own are dropped, so one user can never observe another's runs.
    let owned: std::sync::Arc<tokio::sync::Mutex<std::collections::HashMap<String, bool>>> =
        Default::default();
    let stream = BroadcastStream::new(rx)
        .then(move |msg| {
            let app = app.clone();
            let actor = actor.clone();
            let owned = owned.clone();
            let run_filter = run_filter.clone();
            async move {
                let Ok(event) = msg else { return None };
                if let Some(rid) = &run_filter {
                    if &event.run_id != rid {
                        return None;
                    }
                }
                let cached = owned.lock().await.get(&event.run_id).copied();
                let allowed = match cached {
                    Some(v) => v,
                    None => {
                        let v = app.run_owned_by(&event.run_id, &actor).await;
                        // Only cache positives: a run may not be persisted yet when its first events fire.
                        if v {
                            owned.lock().await.insert(event.run_id.clone(), true);
                        }
                        v
                    }
                };
                if !allowed {
                    return None;
                }
                let data = serde_json::to_string(&event).unwrap_or_else(|_| "{}".into());
                Some(Ok(Event::default().event("run").data(data)))
            }
        })
        .filter_map(|item| item);
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

fn path_matches(node_path: &str, request_path: &str) -> bool {
    node_path.trim_matches('/') == request_path.trim_matches('/')
}

fn form_trigger_path(params: &Value) -> Option<String> {
    params
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            params
                .get("options")
                .and_then(|o| o.get("path"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            params
                .get("formId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(|s| s.to_string())
}

fn find_ingress_node<'a>(
    workflows: &'a [WorkflowDoc],
    path: &str,
    types: &[&str],
) -> Option<(&'a WorkflowDoc, &'a botflow_workflow_model::WorkflowNode)> {
    for wf in workflows {
        if let Some(node) = wf.nodes.iter().find(|n| {
            types.contains(&n.node_type.as_str())
                && form_trigger_path(&n.parameters)
                    .or_else(|| {
                        n.parameters
                            .get("path")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    })
                    .map(|p| path_matches(&p, path))
                    .unwrap_or(false)
        }) {
            return Some((wf, node));
        }
    }
    None
}

async fn webhook_ingress(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    let Ok(workflows) = state.app.list_workflows().await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response();
    };
    let payload = body.map(|b| b.0).unwrap_or(json!({}));
    if let Some((wf, node)) = find_ingress_node(
        &workflows,
        &path,
        &["webhook", "formTrigger", "whatsappTrigger"],
    ) {
        if let Some(id) = &wf.id {
            let trigger = node.node_type.as_str();
            return match state
                .app
                .run_workflow(
                    id,
                    json!({
                        trigger: { "path": path, "body": payload },
                        "form": payload,
                    }),
                )
                .await
            {
                Ok(run) => Json(run).into_response(),
                Err(e) => error_response(e),
            };
        }
    }
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "no webhook for path" })),
    )
        .into_response()
}

fn client_ip_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
        })
}

fn form_access_response(
    params: &Value,
    headers: &axum::http::HeaderMap,
) -> Option<Response> {
    let ip = client_ip_from_headers(headers);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    match botflow_nodes_core::evaluate_form_access(params, ip.as_deref(), ua, auth) {
        Ok(()) => None,
        Err(botflow_nodes_core::FormAccessDeny::IpForbidden) => Some(
            (
                StatusCode::FORBIDDEN,
                "IP is not allowed to access this form!",
            )
                .into_response(),
        ),
        Err(botflow_nodes_core::FormAccessDeny::BotIgnored) => Some(
            (
                StatusCode::UNAUTHORIZED,
                [(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Basic realm=\"Enter credentials\""),
                )],
                "",
            )
                .into_response(),
        ),
        Err(botflow_nodes_core::FormAccessDeny::Unauthorized) => Some(
            (
                StatusCode::UNAUTHORIZED,
                [(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Basic realm=\"Enter credentials\""),
                )],
                "",
            )
                .into_response(),
        ),
    }
}

fn form_html_response(html: String) -> Response {
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        )],
        html,
    )
        .into_response()
}

fn respond_after_form(
    params: &Value,
    mode: &str,
    item: &Value,
    run: &Value,
) -> Response {
    // Prefer Form Ending completion marker from run output when responseMode=lastNode.
    let completion = if mode == "lastNode" {
        run.pointer("/output")
            .or_else(|| run.get("result"))
            .or_else(|| run.get("outputs"))
            .and_then(|v| {
                // walk for _formCompletion
                fn find(v: &Value) -> Option<&Value> {
                    if let Some(c) = v.get("_formCompletion") {
                        return Some(c);
                    }
                    if let Some(j) = v.get("json").and_then(|j| j.get("_formCompletion")) {
                        return Some(j);
                    }
                    match v {
                        Value::Array(a) => a.iter().find_map(find),
                        Value::Object(o) => o.values().find_map(find),
                        _ => None,
                    }
                }
                find(v)
            })
            .or_else(|| {
                item.get("json")
                    .and_then(|j| j.get("_formCompletion"))
            })
    } else {
        None
    };

    if let Some(c) = completion {
        let respond_with = c
            .get("respondWith")
            .and_then(|v| v.as_str())
            .unwrap_or("text");
        match respond_with {
            "redirect" => {
                let url = c
                    .get("redirectUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("/");
                return (
                    StatusCode::FOUND,
                    [(header::LOCATION, HeaderValue::from_str(url).unwrap_or(HeaderValue::from_static("/")))],
                    "",
                )
                    .into_response();
            }
            "showText" => {
                let text = c
                    .get("responseText")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                return form_html_response(botflow_nodes_core::render_completion_html(
                    "",
                    text,
                    c.get("appendAttribution")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                ));
            }
            "returnBinary" => {
                let field = c
                    .get("inputDataFieldName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("data");
                // Prefer run item binary, fall back to submission item
                let source = run
                    .pointer("/output/0")
                    .or_else(|| run.get("output"))
                    .unwrap_or(item);
                if let Some((bytes, mime, name)) =
                    botflow_nodes_core::binary_payload_for_field(source, field)
                        .or_else(|| botflow_nodes_core::binary_payload_for_field(item, field))
                {
                    let mut headers = axum::http::HeaderMap::new();
                    if let Ok(v) = HeaderValue::from_str(&mime) {
                        headers.insert(header::CONTENT_TYPE, v);
                    }
                    let disp = format!("attachment; filename=\"{name}\"");
                    if let Ok(v) = HeaderValue::from_str(&disp) {
                        headers.insert(header::CONTENT_DISPOSITION, v);
                    }
                    return (StatusCode::OK, headers, bytes).into_response();
                }
                let title = c
                    .get("completionTitle")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Form submitted");
                let msg = c
                    .get("completionMessage")
                    .and_then(|v| v.as_str())
                    .unwrap_or("File not found on submission.");
                return form_html_response(botflow_nodes_core::render_completion_html(
                    title, msg, true,
                ));
            }
            _ => {
                let title = c
                    .get("completionTitle")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Form submitted");
                let msg = c
                    .get("completionMessage")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Your response has been recorded");
                return form_html_response(botflow_nodes_core::render_completion_html(
                    title,
                    msg,
                    c.get("appendAttribution")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                ));
            }
        }
    }

    let (respond_with, text, redirect) = botflow_nodes_core::trigger_respond_with(params);
    if respond_with == "redirect" && !redirect.is_empty() {
        return (
            StatusCode::FOUND,
            [(
                header::LOCATION,
                HeaderValue::from_str(&redirect).unwrap_or(HeaderValue::from_static("/")),
            )],
            "",
        )
            .into_response();
    }
    form_html_response(botflow_nodes_core::render_completion_html(
        "Form submitted",
        &text,
        true,
    ))
}

async fn form_get_inner(
    state: HttpState,
    path: String,
    headers: axum::http::HeaderMap,
    form_mode: &str,
) -> Response {
    let Ok(workflows) = state.app.list_workflows().await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response();
    };
    let Some((_wf, node)) = find_ingress_node(&workflows, &path, &["formTrigger"]) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no form for path" })),
        )
            .into_response();
    };
    if let Some(denied) = form_access_response(&node.parameters, &headers) {
        return denied;
    }
    let params = &node.parameters;
    let title = params
        .get("formTitle")
        .and_then(|v| v.as_str())
        .unwrap_or("Form");
    let desc = params
        .get("formDescription")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let button = params
        .get("buttonLabel")
        .and_then(|v| v.as_str())
        .unwrap_or("Submit");
    let fields = botflow_nodes_core::form_fields_from_params(params);
    let action = if form_mode == "test" {
        format!("/form-test/{path}")
    } else {
        format!("/form/{path}")
    };
    let html = botflow_nodes_core::render_form_html_with_options(
        title,
        desc,
        &fields,
        button,
        &action,
        botflow_nodes_core::FormRenderOptions::from_params(params),
    );
    form_html_response(html)
}

async fn form_get(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    form_get_inner(state, path, headers, "production").await
}

async fn form_get_test(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    form_get_inner(state, path, headers, "test").await
}

async fn form_post_inner(
    state: HttpState,
    path: String,
    headers: axum::http::HeaderMap,
    mut multipart: axum::extract::Multipart,
    form_mode: &str,
) -> Response {
    let Ok(workflows) = state.app.list_workflows().await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response();
    };
    let Some((wf, node)) = find_ingress_node(&workflows, &path, &["formTrigger"]) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no form for path" })),
        )
            .into_response();
    };
    if let Some(denied) = form_access_response(&node.parameters, &headers) {
        return denied;
    }
    let Some(id) = &wf.id else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "workflow missing id" })),
        )
            .into_response();
    };

    let fields = botflow_nodes_core::form_fields_from_params(&node.parameters);
    let mut body = serde_json::Map::new();
    let mut uploads: Vec<botflow_nodes_core::UploadedFile> = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        let file_name = field.file_name().map(|s| s.to_string());
        let content_type = field
            .content_type()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "application/octet-stream".into());
        let bytes = match field.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("multipart read: {e}") })),
                )
                    .into_response();
            }
        };
        if let Some(fname) = file_name {
            let index = name
                .strip_prefix("field-")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            uploads.push(botflow_nodes_core::UploadedFile {
                field_index: index,
                file_name: fname,
                mime_type: content_type,
                bytes,
            });
        } else {
            let text = String::from_utf8_lossy(&bytes).to_string();
            body.insert(name, json!(text));
        }
    }

    let item =
        botflow_nodes_core::prepare_form_return_item(&fields, &body, &uploads, form_mode);
    let trigger_payload = json!({
        "path": path,
        "item": item,
        "formMode": form_mode,
    });

    match state
        .app
        .run_workflow(
            id,
            json!({
                "formTrigger": trigger_payload,
                "form": item.get("json").cloned().unwrap_or(json!({})),
                "items": [item.clone()],
            }),
        )
        .await
    {
        Ok(run) => {
            let run_val = serde_json::to_value(&run).unwrap_or(json!({}));
            let response_mode = node
                .parameters
                .get("responseMode")
                .and_then(|v| v.as_str())
                .unwrap_or("onReceived");
            if response_mode == "onReceived" {
                respond_after_form(&node.parameters, "onReceived", &item, &run_val)
            } else {
                // Workflow finishes — use Form Ending if present, else trigger options.
                respond_after_form(&node.parameters, "lastNode", &item, &run_val)
            }
        }
        Err(e) => error_response(e),
    }
}

async fn form_post(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    headers: axum::http::HeaderMap,
    multipart: axum::extract::Multipart,
) -> Response {
    form_post_inner(state, path, headers, multipart, "production").await
}

async fn form_post_test(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    headers: axum::http::HeaderMap,
    multipart: axum::extract::Multipart,
) -> Response {
    form_post_inner(state, path, headers, multipart, "test").await
}

pub(crate) fn error_response(e: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
        .into_response()
}

/// Actor id + display label for audit events (principal subject).
pub(crate) fn audit_actor(user: &AuthUser) -> (&str, &str) {
    (user.sub.as_str(), user.sub.as_str())
}

async fn clear_runs(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<RunsQuery>,
) -> Response {
    // Only the caller's own runs are cleared; other users' history is never touched.
    match state.app.clear_runs(q.workflow_id.as_deref(), &user.sub).await {
        Ok(n) => Json(json!({ "ok": true, "deleted": n })).into_response(),
        Err(e) => error_response(e),
    }
}

fn credential_public_json(c: &botflow_storage::CredentialDoc) -> Value {
    json!({
        "id": c.id.clone().unwrap_or_default(),
        "name": c.name,
        "type": c.cred_type,
    })
}

#[derive(Deserialize)]
struct CredTestBody {
    #[serde(rename = "type")]
    cred_type: String,
    data: Value,
}

async fn test_credential_connection(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<CredTestBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "credentials.manage").await {
        return r;
    }
    let ty = body.cred_type.trim().to_lowercase();
    if ty == "microsoftsql" || ty == "mssql" {
        let result = botflow_integrations::test_mssql_connection(&body.data).await;
        return Json(json!({
            "ok": result.ok,
            "message": result.message,
            "databases": result.databases,
        }))
        .into_response();
    }
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "ok": false,
            "error": format!("connection test not supported for credential type '{}'", body.cred_type),
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct MssqlProceduresBody {
    #[serde(default)]
    schema: Option<String>,
}

#[derive(Deserialize)]
struct MssqlSignatureBody {
    procedure: String,
}

async fn load_mssql_credential_data(
    state: &HttpState,
    id: &str,
) -> Result<Value, Response> {
    match botflow_storage::get_credential(&state.app.db, id).await {
        Ok(Some(c)) => {
            let ty = c.cred_type.trim().to_lowercase();
            if ty != "microsoftsql" && ty != "mssql" {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": format!("credential '{id}' is type '{}', expected microsoftSql", c.cred_type),
                    })),
                )
                    .into_response());
            }
            Ok(decrypt_credential_data(&state.app.secrets, &c.data))
        }
        Ok(None) => Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()),
        Err(e) => Err(error_response(e)),
    }
}

async fn mssql_list_procedures(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<MssqlProceduresBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    let data = match load_mssql_credential_data(&state, &id).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    match botflow_integrations::list_mssql_procedures(&data, body.schema.as_deref()).await {
        Ok(procedures) => Json(json!({ "procedures": procedures })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn mssql_procedure_signature(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<MssqlSignatureBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    let procedure = body.procedure.trim();
    if procedure.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "procedure is required" })),
        )
            .into_response();
    }
    let data = match load_mssql_credential_data(&state, &id).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    match botflow_integrations::get_mssql_procedure_signature(&data, procedure).await {
        Ok(sig) => Json(sig).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn list_credentials(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match botflow_storage::list_credentials(&state.app.db).await {
        Ok(list) => {
            let credentials: Vec<Value> = list.iter().map(credential_public_json).collect();
            Json(json!({ "credentials": credentials })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct CredBody {
    name: String,
    #[serde(rename = "type")]
    cred_type: String,
    data: Value,
}

async fn create_credential(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<CredBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "credentials.manage").await {
        return r;
    }
    let enc = match state.app.secrets.encrypt_json(&body.data) {
        Ok(s) => s,
        Err(e) => return error_response(e),
    };
    let doc = botflow_storage::CredentialDoc {
        id: None,
        name: body.name,
        cred_type: body.cred_type,
        data: enc,
        created_at: None,
        updated_at: None,
    };
    match botflow_storage::upsert_credential(&state.app.db, doc).await {
        Ok(c) => {
            if let Some(ref rid) = c.id {
                state.app.invalidate_credential_cache(rid).await;
            }
            let (aid, alabel) = audit_actor(&user);
            let pubj = credential_public_json(&c);
            let rid = c.id.clone().unwrap_or_default();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "credential",
                "create",
                &rid,
                &c.name,
                None,
                Some(pubj.clone()),
            )
            .await;
            Json(json!({ "credential": pubj })).into_response()
        }
        Err(e) => error_response(e),
    }
}

fn decrypt_credential_data(secrets: &botflow_security::SecretBox, blob: &str) -> Value {
    if let Ok(v) = secrets.decrypt_json(blob) {
        return v;
    }
    serde_json::from_str(blob).unwrap_or_else(|_| json!({}))
}

async fn get_credential(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "credentials.manage").await {
        return r;
    }
    match botflow_storage::get_credential(&state.app.db, &id).await {
        Ok(Some(c)) => {
            let data = decrypt_credential_data(&state.app.secrets, &c.data);
            Json(json!({
                "credential": {
                    "id": c.id.clone().unwrap_or_default(),
                    "name": c.name,
                    "type": c.cred_type,
                    "data": data,
                }
            }))
            .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct CredUpdateBody {
    name: String,
    #[serde(default)]
    data: Option<Value>,
}

async fn update_credential(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<CredUpdateBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "credentials.manage").await {
        return r;
    }
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "name required" })),
        )
            .into_response();
    }
    let existing = match botflow_storage::get_credential(&state.app.db, &id).await {
        Ok(Some(c)) => c,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
        }
        Err(e) => return error_response(e),
    };
    let before = credential_public_json(&existing);
    let data = if let Some(payload) = body.data {
        match state.app.secrets.encrypt_json(&payload) {
            Ok(s) => s,
            Err(e) => return error_response(e),
        }
    } else {
        existing.data
    };
    let doc = botflow_storage::CredentialDoc {
        id: Some(id.clone()),
        name,
        cred_type: existing.cred_type,
        data,
        created_at: existing.created_at,
        updated_at: None,
    };
    match botflow_storage::upsert_credential(&state.app.db, doc).await {
        Ok(c) => {
            state.app.invalidate_credential_cache(&id).await;
            let (aid, alabel) = audit_actor(&user);
            let pubj = credential_public_json(&c);
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "credential",
                "update",
                &id,
                &c.name,
                Some(before),
                Some(pubj.clone()),
            )
            .await;
            Json(json!({ "credential": pubj })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn delete_credential(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "credentials.manage").await {
        return r;
    }
    let before = botflow_storage::get_credential(&state.app.db, &id)
        .await
        .ok()
        .flatten()
        .map(|c| credential_public_json(&c));
    let rname = before
        .as_ref()
        .and_then(|v| v.get("name").and_then(|n| n.as_str()))
        .unwrap_or(&id)
        .to_string();
    match botflow_storage::delete_credential(&state.app.db, &id).await {
        Ok(true) => {
            state.app.invalidate_credential_cache(&id).await;
            let (aid, alabel) = audit_actor(&user);
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "credential",
                "delete",
                &id,
                &rname,
                before,
                None,
            )
            .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn list_variables(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    match botflow_storage::list_variables(&state.app.db).await {
        Ok(list) => Json(json!({ "variables": list })).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct VarBody {
    key: String,
    value: Value,
}

async fn upsert_variable(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<VarBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let before = botflow_storage::list_variables(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|v| v.key == body.key)
        .and_then(|v| serde_json::to_value(v).ok());
    let verb = if before.is_some() { "update" } else { "create" };
    let doc = botflow_storage::VariableDoc {
        id: None,
        key: body.key.clone(),
        value: body.value,
    };
    match botflow_storage::upsert_variable(&state.app.db, doc).await {
        Ok(v) => {
            let (aid, alabel) = audit_actor(&user);
            let after = serde_json::to_value(&v).unwrap_or_else(|_| json!({ "key": body.key }));
            let rid = v.id.clone().unwrap_or_else(|| v.key.clone());
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "variable",
                verb,
                &rid,
                &v.key,
                before,
                Some(after),
            )
            .await;
            Json(json!({ "variable": v })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn list_webhooks(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match botflow_storage::list_webhooks(&state.app.db).await {
        Ok(list) => Json(json!({ "webhooks": list })).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WhBody {
    path: String,
    workflow_id: String,
    #[serde(default)]
    method: Option<String>,
}

async fn upsert_webhook(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<WhBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let before = botflow_storage::list_webhooks(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.path == body.path)
        .and_then(|w| serde_json::to_value(w).ok());
    let verb = if before.is_some() { "update" } else { "create" };
    let doc = botflow_storage::WebhookDoc {
        id: None,
        path: body.path.clone(),
        workflow_id: body.workflow_id,
        method: body.method.unwrap_or_else(|| "POST".into()),
    };
    match botflow_storage::upsert_webhook(&state.app.db, doc).await {
        Ok(w) => {
            let (aid, alabel) = audit_actor(&user);
            let after = serde_json::to_value(&w).unwrap_or_else(|_| json!({ "path": body.path }));
            let rid = w.id.clone().unwrap_or_else(|| w.path.clone());
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "webhook",
                verb,
                &rid,
                &w.path,
                before,
                Some(after),
            )
            .await;
            Json(json!({ "webhook": w })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn list_schedules(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match botflow_storage::list_schedules(&state.app.db).await {
        Ok(list) => Json(json!({ "schedules": list })).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchedBody {
    workflow_id: String,
    cron: String,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_true() -> bool {
    true
}

async fn upsert_schedule(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<SchedBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let before = botflow_storage::list_schedules(&state.app.db)
        .await
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|s| s.workflow_id == body.workflow_id)
        .and_then(|s| serde_json::to_value(s).ok());
    let verb = if before.is_some() { "update" } else { "create" };
    let next = botflow_application_services::compute_next_run(&body.cron);
    let doc = botflow_storage::ScheduleDoc {
        id: None,
        workflow_id: body.workflow_id.clone(),
        cron: body.cron.clone(),
        crons: vec![body.cron],
        enabled: body.enabled,
        next_run_at: Some(next),
    };
    match botflow_storage::upsert_schedule(&state.app.db, doc).await {
        Ok(s) => {
            let (aid, alabel) = audit_actor(&user);
            let after =
                serde_json::to_value(&s).unwrap_or_else(|_| json!({ "workflowId": body.workflow_id }));
            let rid = s.id.clone().unwrap_or_else(|| s.workflow_id.clone());
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "schedule",
                verb,
                &rid,
                &s.workflow_id,
                before,
                Some(after),
            )
            .await;
            Json(json!({ "schedule": s })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditQuery {
    #[serde(default = "default_audit_limit")]
    limit: i64,
    #[serde(default, alias = "resource_id")]
    resource_id: Option<String>,
    #[serde(default, alias = "resource_type")]
    resource_type: Option<String>,
    #[serde(default, alias = "actor_id")]
    actor_id: Option<String>,
    #[serde(default)]
    action: Option<String>,
}

fn default_audit_limit() -> i64 {
    100
}

async fn list_audit(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<AuditQuery>,
) -> Response {
    let auth = match require_studio(&state, &user).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let view_all = auth
        .get("auditViewAll")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // Non–view-all users are forced to their own actor; view-all may optionally filter.
    let actor_filter = if view_all {
        q.actor_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
    } else {
        Some(user.sub.as_str())
    };
    let limit = q.limit.clamp(1, 5000);
    match botflow_storage::list_audit_filtered(
        &state.app.db,
        botflow_storage::AuditListFilter {
            actor_id: actor_filter,
            resource_type: q.resource_type.as_deref(),
            resource_id: q.resource_id.as_deref(),
            action: q.action.as_deref(),
            limit,
        },
    )
    .await
    {
        Ok(list) => Json(json!({
            "events": list,
            "scope": if view_all { "all" } else { "own" },
        }))
        .into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
struct InsightsQuery {
    #[serde(default = "default_insights_days")]
    days: i64,
    #[serde(default, rename = "workflowId")]
    workflow_id: Option<String>,
}

fn default_insights_days() -> i64 {
    7
}

async fn insights(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<InsightsQuery>,
) -> Response {
    match state.app.list_runs_for_insights(&user.sub).await {
        Ok(runs) => Json(crate::insights::build_insights_filtered(
            &runs,
            q.days,
            q.workflow_id.as_deref(),
        ))
        .into_response(),
        Err(e) => error_response(e),
    }
}

fn slugify(raw: &str) -> String {
    let s: String = raw
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = s.trim_matches('-');
    trimmed.chars().take(64).collect()
}

fn random_secret() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}{:x}", uuid_ish())
}

fn uuid_ish() -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::time::Instant::now().hash(&mut h);
    h.finish()
}

fn short_id(n: usize) -> String {
    format!("{:x}", uuid_ish())
        .chars()
        .take(n)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiProjectBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    auth: Option<Value>,
    #[serde(default)]
    schemas: Option<Value>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    data_api: Option<Value>,
    #[serde(default)]
    enhancements: Option<Value>,
}

async fn list_api_projects(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    let scope = match project_visibility_scope(&state, &user).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match botflow_storage::list_api_projects(&state.app.db).await {
        Ok(projects) => Json(json!({
            "projects": projects
                .into_iter()
                .filter(|p| !project_hidden_from(&scope, p))
                .map(lean_api_project)
                .collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => error_response(e),
    }
}

/// `None` = sees every API project (admin / auth disabled). `Some(ctx)` = non-admin
/// auth context; only projects mapped on the principal are visible.
async fn project_visibility_scope(
    state: &HttpState,
    user: &AuthUser,
) -> Result<Option<Value>, Response> {
    if state.auth_disabled || user.role == "admin" {
        return Ok(None);
    }
    let ctx = botflow_storage::build_auth_context(&state.app.db, &user.sub, &user.role)
        .await
        .map_err(error_response)?;
    let is_admin = ctx
        .get("instanceRoleIds")
        .and_then(|v| v.as_array())
        .is_some_and(|a| a.iter().any(|r| r.as_str() == Some("admin")))
        || ctx
            .get("permissions")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().any(|p| p.as_str() == Some("*")));
    if is_admin {
        return Ok(None);
    }
    Ok(Some(ctx))
}

fn project_hidden_from(scope: &Option<Value>, project: &Value) -> bool {
    let Some(ctx) = scope else {
        return false;
    };
    let id = project
        .get("_id")
        .or_else(|| project.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let slug = project.get("slug").and_then(|v| v.as_str()).unwrap_or("");
    !botflow_storage::principal_can_see_project(ctx, id, slug)
}

/// 404 when the project does not exist or the caller may not see it.
async fn ensure_project_visible(
    state: &HttpState,
    user: &AuthUser,
    id: &str,
) -> Result<(), Response> {
    let scope = project_visibility_scope(state, user).await?;
    if scope.is_none() {
        return Ok(());
    }
    match botflow_storage::get_api_project(&state.app.db, id).await {
        Ok(Some(p)) if !project_hidden_from(&scope, &p) => Ok(()),
        Ok(_) => Err((StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response()),
        Err(e) => Err(error_response(e)),
    }
}

fn lean_api_endpoint(mut ep: serde_json::Value) -> serde_json::Value {
    // Studio endpoint tables only need routing metadata — drop OpenAPI schemas so
    // large projects (200+ routes) don't crash the WASM UI.
    if let Some(obj) = ep.as_object_mut() {
        for key in [
            "responseSchema",
            "requestBodySchema",
            "requestQuerySchema",
            "requestHeaderSchema",
            "requestPathSchema",
            "parametersSchema",
        ] {
            obj.remove(key);
        }
    }
    ep
}

fn lean_api_project(mut project: serde_json::Value) -> serde_json::Value {
    // Shared component schemas are only needed for swagger/codegen — not the
    // studio project list/detail UI.
    if let Some(obj) = project.as_object_mut() {
        obj.remove("schemas");
    }
    project
}

fn workflow_list_summary(w: &botflow_workflow_model::WorkflowDoc) -> serde_json::Value {
    // Match WorkflowDoc skip_serializing_if so list UIs that check
    // `apiProjectId` / `kind` with `.is_some()` keep working (null ≠ missing).
    let mut obj = serde_json::Map::new();
    if let Some(id) = &w.id {
        obj.insert("_id".into(), json!(id));
        obj.insert("id".into(), json!(id));
    }
    obj.insert("name".into(), json!(w.name));
    obj.insert("enabled".into(), json!(w.enabled));
    obj.insert("version".into(), json!(w.version));
    if let Some(kind) = &w.kind {
        obj.insert("kind".into(), json!(kind));
    }
    if let Some(folder_id) = &w.folder_id {
        obj.insert("folderId".into(), json!(folder_id));
    }
    if let Some(api_project_id) = &w.api_project_id {
        obj.insert("apiProjectId".into(), json!(api_project_id));
    }
    if let Some(updated_at) = &w.updated_at {
        obj.insert("updatedAt".into(), json!(updated_at));
    }
    if let Some(created_at) = &w.created_at {
        obj.insert("createdAt".into(), json!(created_at));
    }
    if let Some(tags) = &w.tags {
        obj.insert("tags".into(), json!(tags));
    }
    serde_json::Value::Object(obj)
}

async fn get_api_project(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    let scope = match project_visibility_scope(&state, &user).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match botflow_storage::get_api_project(&state.app.db, &id).await {
        Ok(Some(project)) if project_hidden_from(&scope, &project) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response()
        }
        Ok(Some(project)) => {
            let endpoints =
                match botflow_storage::list_api_endpoints_for_project(&state.app.db, &id).await {
                    Ok(v) => v.into_iter().map(lean_api_endpoint).collect::<Vec<_>>(),
                    Err(e) => return error_response(e),
                };
            // Studio detail only needs project + endpoint routing rows. Full
            // endpoint workflows are opened via GET /api/workflows/{id}.
            Json(json!({
                "project": lean_api_project(project),
                "endpoints": endpoints,
                "workflows": [],
            }))
            .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn export_api_project_csharp(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.read").await {
        return r;
    }
    if let Err(r) = ensure_project_visible(&state, &user, &id).await {
        return r;
    }
    let project = match botflow_storage::get_api_project(&state.app.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response();
        }
        Err(e) => return error_response(e),
    };
    let workflows = match botflow_storage::list_api_endpoint_workflows(&state.app.db, &id).await {
        Ok(v) => v,
        Err(e) => return error_response(e),
    };

    let summary = match export_data_api_csharp_zip(&project, &workflows) {
        Ok(s) => s,
        Err(msg) => {
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": msg }))).into_response();
        }
    };

    let filename = format!("{}-csharp-api.zip", summary.slug);
    let mut response = summary.zip_bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&summary.exported.to_string()) {
        headers.insert(
            header::HeaderName::from_static("x-export-exported"),
            v,
        );
    }
    if let Ok(v) = HeaderValue::from_str(&summary.skipped.to_string()) {
        headers.insert(header::HeaderName::from_static("x-export-skipped"), v);
    }
    response
}

async fn create_api_project(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<ApiProjectBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("New API")
        .to_string();
    let mut slug = slugify(body.slug.as_deref().unwrap_or(&name));
    if slug.is_empty() {
        slug = format!("api-{}", short_id(8));
    }
    if let Ok(Some(_)) = botflow_storage::find_api_project_by_slug(&state.app.db, &slug).await {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("Slug '{slug}' already exists") })),
        )
            .into_response();
    }
    let now = chrono::Utc::now().to_rfc3339();
    let actor = user.sub.clone();
    let mut auth = body.auth.unwrap_or_else(|| {
        json!({
            "mode": "jwt",
            "jwtSecret": random_secret(),
        })
    });
    if auth.get("mode").and_then(|v| v.as_str()) == Some("jwt")
        && auth
            .get("jwtSecret")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .is_empty()
    {
        auth["jwtSecret"] = json!(random_secret());
    }
    let mut doc = json!({
        "name": name,
        "slug": slug,
        "description": body.description.unwrap_or_default(),
        "version": body.version.unwrap_or_else(|| "v1".into()),
        "enabled": body.enabled.unwrap_or(true),
        "auth": auth,
        "schemas": body.schemas.unwrap_or_else(|| json!({})),
        "createdBy": actor,
        "updatedBy": user.sub.clone(),
        "createdAt": now,
        "updatedAt": chrono::Utc::now().to_rfc3339(),
    });
    if let Some(kind) = body.kind {
        doc["kind"] = json!(kind);
    }
    if let Some(data_api) = body.data_api {
        doc["dataApi"] = data_api;
    }
    if let Some(enhancements) = body.enhancements {
        doc["enhancements"] = enhancements;
    }
    match botflow_storage::insert_api_project(&state.app.db, doc).await {
        Ok(project) => {
            let (aid, alabel) = audit_actor(&user);
            let rid = project
                .get("_id")
                .or_else(|| project.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let rname = project
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&name)
                .to_string();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiProject",
                "create",
                &rid,
                &rname,
                None,
                Some(project.clone()),
            )
            .await;
            if !rid.is_empty() && matches!(project_visibility_scope(&state, &user).await, Ok(Some(_))) {
                let _ =
                    botflow_storage::grant_principal_project_owner(&state.app.db, &user.sub, &rid)
                        .await;
            }
            Json(json!({ "project": project })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn update_api_project(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ApiProjectBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    if let Err(r) = ensure_project_visible(&state, &user, &id).await {
        return r;
    }
    let existing = match botflow_storage::get_api_project(&state.app.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response()
        }
        Err(e) => return error_response(e),
    };
    let mut slug = existing
        .get("slug")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if let Some(raw) = body.slug.as_deref() {
        slug = slugify(raw);
        if slug.is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Invalid slug" })),
            )
                .into_response();
        }
        if let Ok(Some(clash)) =
            botflow_storage::find_api_project_by_slug(&state.app.db, &slug).await
        {
            let clash_id = clash.get("_id").and_then(|v| v.as_str()).unwrap_or("");
            if clash_id != id {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": format!("Slug '{slug}' already exists") })),
                )
                    .into_response();
            }
        }
    }
    let name = body
        .name
        .unwrap_or_else(|| {
            existing
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("New API")
                .to_string()
        });
    let description = body.description.unwrap_or_else(|| {
        existing
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    });
    let version = body.version.unwrap_or_else(|| {
        existing
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("v1")
            .to_string()
    });
    let enabled = body.enabled.unwrap_or_else(|| {
        existing
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    });
    let mut set = json!({
        "name": name,
        "slug": slug,
        "description": description,
        "version": version,
        "enabled": enabled,
        "updatedBy": user.sub.clone(),
        "updatedAt": chrono::Utc::now().to_rfc3339(),
    });
    if let Some(auth) = body.auth {
        set["auth"] = auth;
    }
    if let Some(schemas) = body.schemas {
        set["schemas"] = schemas;
    }
    if let Some(kind) = body.kind {
        set["kind"] = json!(kind);
    }
    if let Some(data_api) = body.data_api {
        set["dataApi"] = data_api;
    }
    if let Some(enhancements) = body.enhancements {
        set["enhancements"] = enhancements;
    }
    match botflow_storage::update_api_project(&state.app.db, &id, set).await {
        Ok(Some(project)) => {
            let (aid, alabel) = audit_actor(&user);
            let rname = project
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&name)
                .to_string();
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiProject",
                "update",
                &id,
                &rname,
                Some(existing),
                Some(project.clone()),
            )
            .await;
            Json(json!({ "project": project })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

async fn delete_api_project(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    if let Err(r) = ensure_project_visible(&state, &user, &id).await {
        return r;
    }
    let existing = match botflow_storage::get_api_project(&state.app.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response()
        }
        Err(e) => return error_response(e),
    };
    let rname = existing
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_string();
    let (aid, alabel) = audit_actor(&user);
    // Delete endpoint workflows for this project
    if let Ok(wfs) = botflow_storage::list_api_endpoint_workflows(&state.app.db, &id).await {
        for wf in wfs {
            if let Some(wid) = wf.id.as_deref() {
                let _ = state.app.delete_workflow_as(wid, aid, alabel).await;
            }
        }
    }
    let _ = botflow_storage::delete_api_endpoints_for_project(&state.app.db, &id).await;
    match botflow_storage::delete_api_project(&state.app.db, &id).await {
        Ok(true) => {
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiProject",
                "delete",
                &id,
                &rname,
                Some(existing),
                None,
            )
            .await;
            Json(json!({ "ok": true })).into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EndpointBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    auth: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    steps: Option<Value>,
    #[serde(default)]
    nodes: Option<Value>,
    #[serde(default)]
    request_query_schema: Option<Value>,
    #[serde(default)]
    request_body_schema: Option<Value>,
    #[serde(default)]
    respond: Option<Value>,
    #[serde(default)]
    response_schema: Option<Value>,
    #[serde(default)]
    available_in_mcp: Option<bool>,
}

async fn create_api_endpoint(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<EndpointBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "workflows.write").await {
        return r;
    }
    if let Err(r) = ensure_project_visible(&state, &user, &id).await {
        return r;
    }
    // Prefer full create_api_endpoint_as when steps are provided (Wealth / Data Api seed).
    if body.steps.is_some() || body.nodes.is_some() {
        let (aid, alabel) = audit_actor(&user);
        let mut endpoint = json!({
            "name": body.name,
            "path": body.path,
            "method": body.method,
            "tag": body.tag,
            "auth": body.auth,
            "summary": body.summary,
        });
        if let Some(steps) = body.steps {
            endpoint["steps"] = steps;
        }
        if let Some(nodes) = body.nodes {
            endpoint["nodes"] = nodes;
        }
        if let Some(q) = body.request_query_schema {
            endpoint["requestQuerySchema"] = q;
        }
        if let Some(b) = body.request_body_schema {
            endpoint["requestBodySchema"] = b;
        }
        if let Some(r) = body.respond {
            endpoint["respond"] = r;
        }
        if let Some(rs) = body.response_schema {
            endpoint["responseSchema"] = rs;
        }
        return match state
            .app
            .create_api_endpoint_as(&id, &endpoint, aid, alabel)
            .await
        {
            Ok(wf) => {
                if body.available_in_mcp == Some(true) {
                    if let Some(wid) = wf.id.as_deref() {
                        let _ = state
                            .app
                            .set_workflow_available_in_mcp(wid, true, aid, alabel)
                            .await;
                    }
                }
                Json(json!({ "workflow": wf })).into_response()
            }
            Err(e) => error_response(e),
        };
    }

    let project = match botflow_storage::get_api_project(&state.app.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response()
        }
        Err(e) => return error_response(e),
    };
    let method = body
        .method
        .as_deref()
        .unwrap_or("GET")
        .trim()
        .to_uppercase();
    let path = body
        .path
        .as_deref()
        .unwrap_or("")
        .trim()
        .trim_matches('/')
        .to_string();
    let path = if path.is_empty() {
        format!("endpoint-{}", short_id(6))
    } else {
        path
    };
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{method} {path}"));
    let default_auth = project
        .pointer("/auth/mode")
        .and_then(|v| v.as_str())
        .filter(|&m| m == "jwt")
        .unwrap_or("none");
    let auth = body.auth.as_deref().unwrap_or(default_auth);
    let tag = body
        .tag
        .clone()
        .unwrap_or_else(|| path.split('/').next().unwrap_or("default").to_string());
    let summary = body.summary.clone().unwrap_or_else(|| name.clone());
    let trigger_id = format!("n_{}", short_id(8));
    let respond_id = format!("n_{}", short_id(8));
    let nodes = vec![
        botflow_workflow_model::WorkflowNode {
            id: trigger_id.clone(),
            node_type: "apiEndpoint".into(),
            name: "API Endpoint".into(),
            position: botflow_workflow_model::Position { x: 80.0, y: 120.0 },
            parameters: json!({
                "path": path,
                "method": method,
                "auth": auth,
                "tag": tag,
                "summary": summary,
            }),
            settings: None,
        },
        botflow_workflow_model::WorkflowNode {
            id: respond_id.clone(),
            node_type: "apiRespond".into(),
            name: "Respond to API".into(),
            position: botflow_workflow_model::Position { x: 360.0, y: 120.0 },
            parameters: json!({
                "statusCode": 200,
                "responseData": "firstEntryJson",
                "responseSchema": { "type": "object", "properties": {}, "required": [] },
            }),
            settings: None,
        },
    ];
    let edges = vec![botflow_workflow_model::WorkflowEdge {
        id: format!("e_{}", short_id(8)),
        source: trigger_id,
        target: respond_id,
        source_handle: None,
        target_handle: None,
    }];
    let wf = botflow_workflow_model::WorkflowDoc {
        id: None,
        name,
        description: Some(String::new()),
        enabled: true,
        version: 1,
        schema_version: botflow_workflow_model::WORKFLOW_SCHEMA_VERSION,
        nodes: nodes.clone(),
        edges,
        tags: Some(vec![tag]),
        folder_id: None,
        time_saved_minutes: None,
        kind: Some("apiEndpoint".into()),
        api_project_id: Some(id.clone()),
        available_in_mcp: None,
        created_by: Some(user.sub.clone()),
        updated_by: Some(user.sub.clone()),
        owner_id: None,
        visibility: None,
        created_at: None,
        updated_at: None,
    };
    let (aid, alabel) = audit_actor(&user);
    match state.app.create_workflow_as(wf, aid, alabel).await {
        Ok(created) => {
            let wid = created.id.clone().unwrap_or_default();
            let _ = botflow_storage::sync_api_endpoints_from_workflow(
                &state.app.db,
                &wid,
                Some(&id),
                Some("apiEndpoint"),
                &created.nodes,
            )
            .await;
            let _ = botflow_storage::record_change(
                &state.app.db,
                aid,
                alabel,
                "apiEndpoint",
                "create",
                &wid,
                &created.name,
                None,
                serde_json::to_value(&created).ok(),
            )
            .await;
            Json(json!({ "workflow": created })).into_response()
        }
        Err(e) => error_response(e),
    }
}
