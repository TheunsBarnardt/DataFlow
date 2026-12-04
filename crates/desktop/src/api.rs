use serde_json::Value;
use std::sync::{OnceLock, RwLock};

static BASE_URL: OnceLock<RwLock<String>> = OnceLock::new();
static AUTH_TOKEN: OnceLock<RwLock<Option<String>>> = OnceLock::new();
static REFRESH_TOKEN: OnceLock<RwLock<Option<String>>> = OnceLock::new();
/// Engine Tokio runtime — UI futures (Dioxus desktop) must hop here for reqwest.
#[cfg(not(target_arch = "wasm32"))]
static TOKIO_HANDLE: OnceLock<tokio::runtime::Handle> = OnceLock::new();

fn base() -> String {
    BASE_URL
        .get_or_init(|| RwLock::new("http://127.0.0.1:8788".into()))
        .read()
        .unwrap()
        .clone()
}

pub fn base_url() -> String {
    base()
}

pub fn set_base_url(url: impl Into<String>) {
    *BASE_URL
        .get_or_init(|| RwLock::new(String::new()))
        .write()
        .unwrap() = url.into();
}

const AUTH_TOKEN_KEY: &str = "botflow.authToken";
const REFRESH_TOKEN_KEY: &str = "botflow.refreshToken";

#[cfg(target_arch = "wasm32")]
fn storage_set(key: &str, value: Option<&str>) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return;
    };
    match value {
        Some(v) => {
            let _ = storage.set_item(key, v);
        }
        None => {
            let _ = storage.remove_item(key);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn storage_get(key: &str) -> Option<String> {
    let window = web_sys::window()?;
    let storage = window.local_storage().ok()??;
    storage.get_item(key).ok()?
}

#[cfg(not(target_arch = "wasm32"))]
fn storage_set(_key: &str, _value: Option<&str>) {}

#[cfg(not(target_arch = "wasm32"))]
fn storage_get(_key: &str) -> Option<String> {
    None
}

#[allow(dead_code)]
pub fn set_auth_token(token: Option<String>) {
    storage_set(AUTH_TOKEN_KEY, token.as_deref());
    *AUTH_TOKEN
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap() = token;
}

pub fn auth_token() -> Option<String> {
    if let Some(t) = AUTH_TOKEN.get().and_then(|t| t.read().unwrap().clone()) {
        return Some(t);
    }
    let stored = storage_get(AUTH_TOKEN_KEY)?;
    *AUTH_TOKEN
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap() = Some(stored.clone());
    Some(stored)
}

#[allow(dead_code)]
pub fn set_refresh_token(token: Option<String>) {
    storage_set(REFRESH_TOKEN_KEY, token.as_deref());
    *REFRESH_TOKEN
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap() = token;
}

#[allow(dead_code)]
pub fn refresh_token() -> Option<String> {
    if let Some(t) = REFRESH_TOKEN.get().and_then(|t| t.read().unwrap().clone()) {
        return Some(t);
    }
    let stored = storage_get(REFRESH_TOKEN_KEY)?;
    *REFRESH_TOKEN
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap() = Some(stored.clone());
    Some(stored)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn set_runtime_handle(handle: tokio::runtime::Handle) {
    let _ = TOKIO_HANDLE.set(handle);
}

#[cfg(not(target_arch = "wasm32"))]
fn client_timeout(path: &str) -> std::time::Duration {
    // Agent chat waits on multi-round LLM + tool calls; 15s is far too short.
    if path.contains("/messages") && path.contains("/threads/") {
        std::time::Duration::from_secs(180)
    } else if path.contains("/credentials/test")
        || path.contains("/mssql/procedures")
        || path.contains("/settings/agent/test")
        || path.contains("/settings/agent/models")
    {
        // Credential / assistant / MSSQL discovery probes can take longer than a normal API call.
        std::time::Duration::from_secs(60)
    } else if path.contains("/settings/mongodb/backup")
        || path.contains("/settings/mongodb/restore")
    {
        // Logical dump / restore can take a while on larger databases.
        std::time::Duration::from_secs(300)
    } else if path.contains("/export/csharp") {
        std::time::Duration::from_secs(120)
    } else if path.contains("/api/runs/") || path.contains("/api/v1/runs/") {
        // Parallel Execute Sub-workflow waits can keep the engine busy; canvas
        // overlay polls must outlive a busy scheduler tick.
        std::time::Duration::from_secs(60)
    } else {
        std::time::Duration::from_secs(15)
    }
}

fn format_reqwest_err(err: reqwest::Error) -> String {
    let mut detail = err.to_string();
    let mut src = std::error::Error::source(&err);
    while let Some(s) = src {
        let msg = s.to_string();
        if !detail.contains(&msg) {
            detail.push_str(": ");
            detail.push_str(&msg);
        }
        src = s.source();
    }
    if err.is_timeout() {
        format!("{detail} (timed out — Agent replies can take a couple of minutes)")
    } else {
        detail
    }
}

fn client(path: &str) -> reqwest::Client {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        // reqwest's WASM client has no `timeout` builder; browser fetch owns timing.
        reqwest::Client::new()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        reqwest::Client::builder()
            .timeout(client_timeout(path))
            .build()
            .expect("http client")
    }
}

fn url(path: &str) -> String {
    let base = base();
    if path.starts_with("http") {
        path.to_string()
    } else if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    }
}

async fn send(method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
    let mut req = client(path).request(method, url(path));
    if let Some(token) = auth_token() {
        req = req.bearer_auth(token);
    }
    req = req.header("content-type", "application/json");
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.map_err(format_reqwest_err)?;
    let status = res.status();
    if status.as_u16() == 204 {
        return Ok(Value::Null);
    }
    let text = res.text().await.map_err(format_reqwest_err)?;
    if !status.is_success() {
        let err = serde_json::from_str::<Value>(&text).ok();
        let msg = err
            .as_ref()
            .and_then(|v| v.get("error").or_else(|| v.get("message")))
            .and_then(|v| v.as_str())
            .unwrap_or(status.as_str());
        return Err(msg.to_string());
    }
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
async fn on_engine_runtime<F, T>(fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    match TOKIO_HANDLE.get() {
        Some(handle) => handle
            .spawn(fut)
            .await
            .map_err(|e| format!("engine task failed: {e}"))?,
        None => fut.await,
    }
}

#[cfg(target_arch = "wasm32")]
async fn on_engine_runtime<F, T>(fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>> + 'static,
    T: 'static,
{
    fut.await
}

pub async fn get_json(path: &str) -> Result<Value, String> {
    let path = path.to_string();
    on_engine_runtime(async move { send(reqwest::Method::GET, &path, None).await }).await
}

pub async fn post_json(path: &str, body: Value) -> Result<Value, String> {
    let path = path.to_string();
    on_engine_runtime(async move { send(reqwest::Method::POST, &path, Some(body)).await }).await
}

pub async fn put_json(path: &str, body: Value) -> Result<Value, String> {
    let path = path.to_string();
    on_engine_runtime(async move { send(reqwest::Method::PUT, &path, Some(body)).await }).await
}

pub async fn patch_json(path: &str, body: Value) -> Result<Value, String> {
    let path = path.to_string();
    on_engine_runtime(async move { send(reqwest::Method::PATCH, &path, Some(body)).await }).await
}

/// Turn a workflow on (activate + readiness) or off (patch enabled).
pub async fn set_workflow_enabled(id: &str, enabled: bool) -> Result<Value, String> {
    if enabled {
        post_json(
            &format!("/api/workflows/{id}/activate"),
            serde_json::json!({}),
        )
        .await
    } else {
        patch_json(
            &format!("/api/workflows/{id}"),
            serde_json::json!({ "enabled": false }),
        )
        .await
    }
}

pub async fn delete_json(path: &str) -> Result<Value, String> {
    let path = path.to_string();
    on_engine_runtime(async move { send(reqwest::Method::DELETE, &path, None).await }).await
}

/// GET binary body (e.g. zip export). Returns (bytes, optional filename from Content-Disposition).
pub async fn get_bytes(path: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let path = path.to_string();
    on_engine_runtime(async move {
        let mut req = client(&path).request(reqwest::Method::GET, url(&path));
        if let Some(token) = auth_token() {
            req = req.bearer_auth(token);
        }
        let res = req.send().await.map_err(format_reqwest_err)?;
        let status = res.status();
        let filename = res
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(filename_from_content_disposition)
            .map(|s| s.to_string());
        let bytes = res.bytes().await.map_err(format_reqwest_err)?;
        if !status.is_success() {
            let msg = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .or_else(|| v.get("message"))
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| status.as_str().to_string());
            return Err(msg);
        }
        Ok((bytes.to_vec(), filename))
    })
    .await
}

fn filename_from_content_disposition(header: &str) -> Option<&str> {
    // attachment; filename="foo.zip"
    for part in header.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix("filename=") {
            let rest = rest.trim().trim_matches('"');
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}
