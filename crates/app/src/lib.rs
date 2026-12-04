use anyhow::Result;
use botflow_application_services::AppState;
use botflow_http_server::{bind, serve, serve_listener, HttpConfig};
use botflow_integrations::register_integration_nodes;
use botflow_node_api::NodeRegistry;
use botflow_nodes_core::register_all_nodes;
use botflow_runtime_core::RuntimeLimits;
use botflow_security::{JwtAuth, SecretBox};
use botflow_storage::Db;
use std::net::SocketAddr;
use std::path::PathBuf;
use tokio::task::JoinHandle;

/// Load `%ProgramData%\BotFlow\server.env` (Windows) when present.
/// Only sets variables that are not already in the process environment.
/// Safe no-op on non-Windows or when the file is missing.
pub fn load_programdata_server_env() {
    let path = programdata_server_env_path();
    let Some(path) = path else { return };
    if !path.is_file() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        tracing::warn!(path = %path.display(), "failed to read server.env");
        return;
    };
    let mut loaded = 0usize;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if std::env::var_os(key).is_some() {
            continue;
        }
        let value = value.trim().trim_matches('"').trim_matches('\'');
        // SAFETY: single-threaded boot before Tokio workers share env; only fill unset keys.
        unsafe { std::env::set_var(key, value) };
        loaded += 1;
    }
    if loaded > 0 {
        tracing::info!(
            path = %path.display(),
            loaded,
            "loaded server.env from ProgramData"
        );
    }
}

fn programdata_server_env_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData")?;
        Some(PathBuf::from(base).join("BotFlow").join("server.env"))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub struct BootConfig {
    pub host: String,
    pub port: u16,
    pub mongo_uri: String,
    pub cors_origins: String,
    pub jwt_secret: String,
    pub auth_disabled: bool,
    pub credentials_key: Option<String>,
}

fn allow_insecure_dev_defaults() -> bool {
    std::env::var("BOTFLOW_DEV_DEFAULTS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(cfg!(debug_assertions))
}

fn resolve_jwt_secret() -> Result<String> {
    match std::env::var("BOTFLOW_JWT_SECRET") {
        Ok(s) if !s.trim().is_empty() => {
            if s == "botflow-dev-jwt-secret" || s == "change-me" {
                tracing::warn!(
                    "BOTFLOW_JWT_SECRET is a weak/placeholder value; set a unique secret for production"
                );
            }
            Ok(s)
        }
        _ if allow_insecure_dev_defaults() => {
            tracing::warn!(
                "BOTFLOW_JWT_SECRET unset; using insecure development default (set BOTFLOW_DEV_DEFAULTS=0 to require it)"
            );
            Ok("botflow-dev-jwt-secret".into())
        }
        _ => Err(anyhow::anyhow!(
            "BOTFLOW_JWT_SECRET is required (or set BOTFLOW_DEV_DEFAULTS=1 for local development)"
        )),
    }
}

impl BootConfig {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            host: std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            port: std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8788),
            mongo_uri: std::env::var("MONGODB_URI")
                .unwrap_or_else(|_| "mongodb://127.0.0.1:27017/botflow".into()),
            cors_origins: std::env::var("CORS_ORIGINS").unwrap_or_else(|_| {
                // Include Dioxus desktop webview origins so Monaco workers can importScripts
                // from /vendor/monaco (engine HTTP) without CORS failures.
                // Desktop webview origins + Dioxus `dx serve --web` (8080) for Cursor browser debug.
                "http://127.0.0.1:8788,http://localhost:8788,http://127.0.0.1:8080,http://localhost:8080,http://127.0.0.1:8081,http://localhost:8081,http://dioxus.index.html,https://dioxus.index.html,dioxus://index.html,http://dioxus.localhost,https://dioxus.localhost,tauri://localhost,http://tauri.localhost,https://tauri.localhost".into()
            }),
            jwt_secret: resolve_jwt_secret()?,
            auth_disabled: std::env::var("BOTFLOW_AUTH_DISABLED")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            credentials_key: std::env::var("CREDENTIALS_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        })
    }
}

async fn build_state(boot: &BootConfig) -> Result<(AppState, HttpConfig, usize)> {
    let secrets = match &boot.credentials_key {
        Some(k) => SecretBox::from_key_b64(k).unwrap_or_else(|_| SecretBox::from_passphrase(k)),
        None if allow_insecure_dev_defaults() => {
            tracing::warn!(
                "CREDENTIALS_KEY unset; using insecure development default (set BOTFLOW_DEV_DEFAULTS=0 to require it)"
            );
            SecretBox::from_passphrase("botflow-dev-credentials-key")
        }
        None => {
            return Err(anyhow::anyhow!(
                "CREDENTIALS_KEY is required (or set BOTFLOW_DEV_DEFAULTS=1 for local development)"
            ));
        }
    };

    let db = match Db::connect(&boot.mongo_uri).await {
        Ok(db) => db,
        Err(e) => {
            tracing::error!(error = %e, "MongoDB unavailable — start the MongoDB service and retry");
            return Err(e);
        }
    };

    let mut registry = NodeRegistry::new();
    register_all_nodes(&mut registry);
    register_integration_nodes(&mut registry);

    let limits = RuntimeLimits {
        max_concurrent_nodes: std::env::var("MAX_CONCURRENT_NODES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8),
        ..RuntimeLimits::default()
    };

    let node_count = registry.list_metadata().len();
    let mq = match botflow_application_services::RabbitMq::from_env().await {
        Ok(mq) => mq.map(std::sync::Arc::new),
        Err(e) => {
            tracing::warn!(error = %e, "RabbitMQ unavailable; schedule/worker queue disabled");
            None
        }
    };
    if mq.is_some() {
        tracing::info!("RabbitMQ job queue enabled (RABBITMQ_URL)");
    }
    let state = AppState::new_with_mq(db, registry, secrets, limits, mq);
    let cfg = HttpConfig {
        host: boot.host.clone(),
        port: boot.port,
        cors_origins: boot
            .cors_origins
            .split(',')
            .map(|s| s.trim().to_string())
            .collect(),
        jwt: JwtAuth::new(&boot.jwt_secret, 24),
        auth_disabled: boot.auth_disabled,
        security_headers: botflow_http_server::SecurityHeadersConfig::from_env(),
    };
    Ok((state, cfg, node_count))
}

fn start_background_jobs(state: &AppState) {
    let shared = std::sync::Arc::new(state.clone());
    botflow_application_services::spawn_schedule_poller(shared.clone());
    botflow_application_services::spawn_event_poller(shared);
}

/// Headless API/server process (no desktop window).
pub async fn run_server() -> Result<()> {
    load_programdata_server_env();
    let boot = BootConfig::from_env()?;
    let (state, cfg, node_count) = build_state(&boot).await?;
    start_background_jobs(&state);
    tracing::info!(
        nodes = node_count,
        auth_disabled = boot.auth_disabled,
        "botflow-server ready"
    );
    serve(state, cfg).await
}

/// Bind loopback server and spawn it on the current Tokio runtime (desktop shell).
pub async fn spawn_server() -> Result<(SocketAddr, JoinHandle<Result<()>>)> {
    let boot = BootConfig::from_env()?;
    let (state, cfg, node_count) = build_state(&boot).await?;
    start_background_jobs(&state);
    tracing::info!(
        nodes = node_count,
        auth_disabled = boot.auth_disabled,
        "botflow engine ready (desktop)"
    );
    let (addr, listener, app) = bind(state, cfg).await?;
    let handle = tokio::spawn(async move { serve_listener(listener, app).await });
    Ok((addr, handle))
}

/// In-process engine for the native Rust desktop UI (optional loopback API for webhooks).
pub async fn boot_desktop_engine() -> Result<(AppState, usize, SocketAddr, JoinHandle<Result<()>>)> {
    let boot = BootConfig::from_env()?;
    let (state, cfg, node_count) = build_state(&boot).await?;
    start_background_jobs(&state);
    tracing::info!(
        nodes = node_count,
        auth_disabled = boot.auth_disabled,
        "botflow engine ready (native desktop)"
    );
    let api_state = state.clone();
    let (addr, listener, app) = bind(api_state, cfg).await?;
    let handle = tokio::spawn(async move { serve_listener(listener, app).await });
    Ok((state, node_count, addr, handle))
}
