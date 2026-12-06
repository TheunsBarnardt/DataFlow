//! Admin MongoDB connection, backup, and restore APIs.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use botflow_storage::{BackupOptions, RestoreMode, RestoreOptions};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

use crate::auth::AuthUser;
use crate::routes::{error_response, require_permission, HttpState};

pub fn router() -> Router<HttpState> {
    Router::new()
        .route(
            "/api/settings/mongodb",
            get(get_mongodb_settings).patch(patch_mongodb_settings),
        )
        .route("/api/settings/mongodb/test", post(test_mongodb_uri))
        .route("/api/settings/mongodb/backup", post(backup_mongodb))
        .route("/api/settings/mongodb/restore", post(restore_mongodb))
}

fn server_env_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData")?;
        Some(PathBuf::from(base).join("BotFlow").join("server.env"))
    }
    #[cfg(not(windows))]
    {
        dirs_fallback_server_env()
    }
}

#[cfg(not(windows))]
fn dirs_fallback_server_env() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".botflow").join("server.env"))
}

/// Upsert `KEY=value` in server.env (create file/dir if needed).
fn upsert_server_env_var(key: &str, value: &str) -> Result<PathBuf, String> {
    let path = server_env_path().ok_or_else(|| "server.env path unavailable".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let existing = if path.is_file() {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())?
    } else {
        String::new()
    };
    let mut out = String::new();
    let mut replaced = false;
    for raw in existing.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            out.push_str(raw);
            out.push('\n');
            continue;
        }
        if let Some((k, _)) = line.split_once('=') {
            if k.trim() == key {
                out.push_str(&format!("{key}={value}\n"));
                replaced = true;
                continue;
            }
        }
        out.push_str(raw);
        out.push('\n');
    }
    if !replaced {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{key}={value}\n"));
    }
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path)
}

async fn get_mongodb_settings(State(state): State<HttpState>, user: AuthUser) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    match botflow_storage::mongodb_status(&state.app.db).await {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert(
                    "serverEnvPath".into(),
                    json!(server_env_path().map(|p| p.display().to_string())),
                );
            }
            Json(v).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchMongoBody {
    uri: String,
    #[serde(default)]
    allow_invalid_certs: bool,
}

/// Persist the opt-in as a URI option so it survives restarts.
fn with_allow_invalid_certs(uri: &str) -> String {
    if uri
        .to_ascii_lowercase()
        .contains("tlsallowinvalidcertificates=")
    {
        return uri.to_string();
    }
    let after_scheme = uri.split("://").nth(1).unwrap_or(uri);
    if uri.contains('?') {
        format!("{uri}&tls=true&tlsAllowInvalidCertificates=true")
    } else if after_scheme.contains('/') {
        format!("{uri}?tls=true&tlsAllowInvalidCertificates=true")
    } else {
        format!("{uri}/?tls=true&tlsAllowInvalidCertificates=true")
    }
}

async fn patch_mongodb_settings(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<PatchMongoBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let uri = body.uri.trim();
    if uri.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "uri is required" })),
        )
            .into_response();
    }
    // Validate before persisting.
    if let Err(e) = botflow_storage::test_mongo_uri(uri, body.allow_invalid_certs).await {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!(
                    "connection failed: {}",
                    botflow_storage::friendly_mongo_error(&e)
                )
            })),
        )
            .into_response();
    }
    let persisted = if body.allow_invalid_certs {
        with_allow_invalid_certs(uri)
    } else {
        uri.to_string()
    };
    let uri = persisted.as_str();
    let path = match upsert_server_env_var("MONGODB_URI", uri) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
                .into_response();
        }
    };
    // Also set process env so a future reconnect path can see it; live Db stays until restart.
    // SAFETY: admin-only settings write; next boot loads server.env.
    unsafe { std::env::set_var("MONGODB_URI", uri) };

    Json(json!({
        "ok": true,
        "restartRequired": true,
        "serverEnvPath": path.display().to_string(),
        "message": "MONGODB_URI saved. Restart Otto1890 Flow Server / desktop engine to use the new database.",
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestMongoBody {
    uri: String,
    #[serde(default)]
    allow_invalid_certs: bool,
}

async fn test_mongodb_uri(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<TestMongoBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    match botflow_storage::test_mongo_uri(&body.uri, body.allow_invalid_certs).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": botflow_storage::friendly_mongo_error(&e), "ok": false })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BackupBody {
    #[serde(default)]
    include_runs: bool,
    #[serde(default)]
    include_audit: bool,
    #[serde(default)]
    include_jobs: bool,
}

async fn backup_mongodb(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<BackupBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let opts = BackupOptions {
        include_runs: body.include_runs,
        include_audit: body.include_audit,
        include_jobs: body.include_jobs,
    };
    match botflow_storage::create_backup(&state.app.db, opts).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreBody {
    /// Full backup JSON object (preferred).
    #[serde(default)]
    archive: Option<Value>,
    /// Raw backup text if the client read a file as string.
    #[serde(default)]
    archive_text: Option<String>,
    #[serde(default = "default_merge")]
    mode: String,
    /// Optional target MongoDB URI (e.g. production). When omitted, restores into the live DB.
    #[serde(default)]
    target_uri: Option<String>,
    #[serde(default)]
    allow_invalid_certs: bool,
}

fn default_merge() -> String {
    "merge".into()
}

async fn restore_mongodb(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<RestoreBody>,
) -> Response {
    if let Err(r) = require_permission(&state, &user, "settings.manage").await {
        return r;
    }
    let archive = if let Some(v) = body.archive {
        v
    } else if let Some(text) = body.archive_text.as_deref() {
        match serde_json::from_str::<Value>(text) {
            Ok(v) => v,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("invalid archive JSON: {e}") })),
                )
                    .into_response();
            }
        }
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "archive or archiveText is required" })),
        )
            .into_response();
    };

    let mode = match RestoreMode::parse(&body.mode) {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let opts = RestoreOptions {
        mode,
        target_uri: body.target_uri,
        allow_invalid_certs: body.allow_invalid_certs,
    };

    match botflow_storage::restore_backup(&state.app.db, &archive, opts).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(botflow_storage::friendly_mongo_error(&e)),
    }
}
