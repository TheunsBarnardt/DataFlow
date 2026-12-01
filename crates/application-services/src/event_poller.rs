//! Background poller for event triggers (RSS, local files, Outlook, IMAP, Redis, etc.).

use crate::AppState;
use anyhow::Result;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

#[derive(Default)]
struct CursorStore {
    /// workflow_id:node_id → opaque cursor (etag, guid, mtime, …)
    map: HashMap<String, String>,
}

impl CursorStore {
    fn key(wf: &str, node: &str) -> String {
        format!("{wf}:{node}")
    }
    fn get(&self, wf: &str, node: &str) -> Option<String> {
        self.map.get(&Self::key(wf, node)).cloned()
    }
    fn set(&mut self, wf: &str, node: &str, v: String) {
        self.map.insert(Self::key(wf, node), v);
    }
}

/// Spawn the unified event-trigger poller (30s tick).
pub fn spawn_event_poller(state: Arc<AppState>) {
    tokio::spawn(async move {
        let cursors = Arc::new(Mutex::new(CursorStore::default()));
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            ticker.tick().await;
            if let Err(e) = poll_once(&state, &cursors).await {
                warn!(error = %e, "event poller tick failed");
            }
        }
    });
}

async fn poll_once(state: &AppState, cursors: &Arc<Mutex<CursorStore>>) -> Result<()> {
    let workflows = state.list_workflows().await?;
    for wf in workflows {
        if !wf.enabled {
            continue;
        }
        let Some(wf_id) = wf.id.clone() else {
            continue;
        };
        for node in &wf.nodes {
            if node
                .settings
                .as_ref()
                .and_then(|s| s.disabled)
                .unwrap_or(false)
            {
                continue;
            }
            match node.node_type.as_str() {
                "rssFeedTrigger" => {
                    if let Err(e) = poll_rss(state, &wf_id, node, cursors).await {
                        debug!(error = %e, workflow = %wf_id, "rss poll skipped");
                    }
                }
                "localFileTrigger" => {
                    if let Err(e) = poll_local_file(state, &wf_id, node, cursors).await {
                        debug!(error = %e, workflow = %wf_id, "localFile poll skipped");
                    }
                }
                "outlookTrigger" => {
                    if let Err(e) = poll_outlook(state, &wf_id, node, cursors).await {
                        debug!(error = %e, workflow = %wf_id, "outlook poll skipped");
                    }
                }
                "teamsTrigger" => {
                    if let Err(e) = poll_teams(state, &wf_id, node, cursors).await {
                        debug!(error = %e, workflow = %wf_id, "teams poll skipped");
                    }
                }
                "redisTrigger" => {
                    if let Err(e) = poll_redis(state, &wf_id, node).await {
                        debug!(error = %e, workflow = %wf_id, "redis poll skipped");
                    }
                }
                "sseTrigger" => {
                    // SSE is long-lived; a lightweight HEAD/GET probe fires once per new etag
                    if let Err(e) = poll_sse_probe(state, &wf_id, node, cursors).await {
                        debug!(error = %e, workflow = %wf_id, "sse probe skipped");
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

async fn fire(state: &AppState, workflow_id: &str, trigger: &str, payload: Value) -> Result<()> {
    info!(workflow_id, trigger, "event trigger firing");
    let _ = state
        .run_workflow(
            workflow_id,
            json!({
                "trigger": trigger,
                "payload": payload,
                "at": Utc::now().to_rfc3339(),
            }),
        )
        .await?;
    Ok(())
}

async fn poll_rss(
    state: &AppState,
    wf_id: &str,
    node: &botflow_workflow_model::WorkflowNode,
    cursors: &Arc<Mutex<CursorStore>>,
) -> Result<()> {
    let url = node
        .parameters
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("rss url required"))?;
    let text = reqwest::get(url).await?.text().await?;
    let feed = feed_rs::parser::parse(text.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let latest = feed
        .entries
        .first()
        .map(|e| {
            if !e.id.is_empty() {
                e.id.clone()
            } else {
                e.links
                    .first()
                    .map(|l| l.href.clone())
                    .unwrap_or_default()
            }
        })
        .unwrap_or_default();
    if latest.is_empty() {
        return Ok(());
    }
    let mut guard = cursors.lock().await;
    let prev = guard.get(wf_id, &node.id);
    if prev.as_deref() == Some(latest.as_str()) {
        return Ok(());
    }
    guard.set(wf_id, &node.id, latest.clone());
    drop(guard);
    let entry = feed.entries.first().map(|e| {
        json!({
            "id": e.id,
            "title": e.title.as_ref().map(|t| &t.content),
            "summary": e.summary.as_ref().map(|s| &s.content),
        })
    });
    fire(state, wf_id, "rssFeedTrigger", json!({ "entry": entry, "url": url })).await
}

async fn poll_local_file(
    state: &AppState,
    wf_id: &str,
    node: &botflow_workflow_model::WorkflowNode,
    cursors: &Arc<Mutex<CursorStore>>,
) -> Result<()> {
    let rel = node
        .parameters
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or(".");
    let root = PathBuf::from(std::env::var("BOTFLOW_FILE_ROOT").unwrap_or_else(|_| ".".into()));
    let path = root.join(rel);
    let meta = tokio::fs::metadata(&path).await?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default();
    let mut guard = cursors.lock().await;
    let prev = guard.get(wf_id, &node.id);
    if prev.as_deref() == Some(modified.as_str()) {
        return Ok(());
    }
    let first = prev.is_none();
    guard.set(wf_id, &node.id, modified.clone());
    drop(guard);
    if first {
        return Ok(()); // don't fire on first sight
    }
    fire(
        state,
        wf_id,
        "localFileTrigger",
        json!({ "path": path.to_string_lossy(), "modified": modified }),
    )
    .await
}

async fn poll_outlook(
    state: &AppState,
    wf_id: &str,
    node: &botflow_workflow_model::WorkflowNode,
    cursors: &Arc<Mutex<CursorStore>>,
) -> Result<()> {
    let token = resolve_graph_token(state, node).await?;
    let top = node
        .parameters
        .get("top")
        .and_then(|v| v.as_u64())
        .unwrap_or(5);
    let url = format!(
        "https://graph.microsoft.com/v1.0/me/messages?$top={top}&$orderby=receivedDateTime%20desc"
    );
    let client = reqwest::Client::new();
    let resp = client
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?;
    let body: Value = resp.json().await?;
    let id = body
        .get("value")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|m| m.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return Ok(());
    }
    let mut guard = cursors.lock().await;
    let prev = guard.get(wf_id, &node.id);
    if prev.as_deref() == Some(id.as_str()) {
        return Ok(());
    }
    let first = prev.is_none();
    guard.set(wf_id, &node.id, id);
    drop(guard);
    if first {
        return Ok(());
    }
    fire(state, wf_id, "outlookTrigger", body).await
}

async fn poll_teams(
    state: &AppState,
    wf_id: &str,
    node: &botflow_workflow_model::WorkflowNode,
    cursors: &Arc<Mutex<CursorStore>>,
) -> Result<()> {
    let token = resolve_graph_token(state, node).await?;
    let chat_id = node
        .parameters
        .get("chatId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if chat_id.is_empty() {
        return Ok(());
    }
    let url = format!("https://graph.microsoft.com/v1.0/chats/{chat_id}/messages?$top=1");
    let client = reqwest::Client::new();
    let resp = client
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?;
    let body: Value = resp.json().await?;
    let id = body
        .get("value")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|m| m.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return Ok(());
    }
    let mut guard = cursors.lock().await;
    let prev = guard.get(wf_id, &node.id);
    if prev.as_deref() == Some(id.as_str()) {
        return Ok(());
    }
    let first = prev.is_none();
    guard.set(wf_id, &node.id, id);
    drop(guard);
    if first {
        return Ok(());
    }
    fire(state, wf_id, "teamsTrigger", body).await
}

async fn poll_redis(state: &AppState, wf_id: &str, node: &botflow_workflow_model::WorkflowNode) -> Result<()> {
    let env_url = std::env::var("REDIS_URL").ok();
    let url = node
        .parameters
        .get("url")
        .and_then(|v| v.as_str())
        .or(env_url.as_deref())
        .unwrap_or("redis://127.0.0.1/")
        .to_string();
    let key = node
        .parameters
        .get("key")
        .and_then(|v| v.as_str())
        .unwrap_or("botflow:trigger")
        .to_string();
    let client = redis::Client::open(url)?;
    let mut conn = client.get_multiplexed_async_connection().await?;
    let val: Option<String> = redis::cmd("GET").arg(&key).query_async(&mut conn).await?;
    if let Some(v) = val {
        let _: () = redis::cmd("DEL").arg(&key).query_async(&mut conn).await?;
        fire(state, wf_id, "redisTrigger", json!({ "key": key, "value": v })).await?;
    }
    Ok(())
}

async fn poll_sse_probe(
    state: &AppState,
    wf_id: &str,
    node: &botflow_workflow_model::WorkflowNode,
    cursors: &Arc<Mutex<CursorStore>>,
) -> Result<()> {
    let url = node
        .parameters
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("sse url required"))?;
    let resp = reqwest::Client::new().get(url).send().await?;
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if etag.is_empty() {
        return Ok(());
    }
    let mut guard = cursors.lock().await;
    let prev = guard.get(wf_id, &node.id);
    if prev.as_deref() == Some(etag.as_str()) {
        return Ok(());
    }
    let first = prev.is_none();
    guard.set(wf_id, &node.id, etag.clone());
    drop(guard);
    if first {
        return Ok(());
    }
    let body = resp.text().await.unwrap_or_default();
    fire(
        state,
        wf_id,
        "sseTrigger",
        json!({ "etag": etag, "body": body.chars().take(2000).collect::<String>() }),
    )
    .await
}

async fn resolve_graph_token(
    state: &AppState,
    node: &botflow_workflow_model::WorkflowNode,
) -> Result<String> {
    if let Ok(t) = std::env::var("MS_GRAPH_TOKEN") {
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let cid = node
        .parameters
        .get("credentialId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("credentialId or MS_GRAPH_TOKEN required"))?;
    let cred = botflow_storage::get_credential(&state.db, cid)
        .await?
        .ok_or_else(|| anyhow::anyhow!("credential not found"))?;
    let data = state
        .secrets
        .decrypt_json(&cred.data)
        .unwrap_or_else(|_| {
            serde_json::from_str(&cred.data).unwrap_or_else(|_| json!({}))
        });
    data.get("accessToken")
        .or_else(|| data.get("token"))
        .or_else(|| data.pointer("/oauthTokenData/access_token"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("no access token on credential"))
}

/// Fire workflows that use `errorTrigger` when a run fails.
pub async fn fire_error_triggers(state: &AppState, failed: &botflow_workflow_model::RunDoc) {
    let Ok(workflows) = state.list_workflows().await else {
        return;
    };
    for wf in workflows {
        if !wf.enabled {
            continue;
        }
        let has = wf.nodes.iter().any(|n| n.node_type == "errorTrigger");
        if !has {
            continue;
        }
        let Some(id) = wf.id.clone() else {
            continue;
        };
        let _ = fire(
            state,
            &id,
            "errorTrigger",
            json!({
                "failedRunId": failed.id,
                "failedWorkflowId": failed.workflow_id,
                "error": failed.error,
            }),
        )
        .await;
    }
}

/// Fire `activationTrigger` workflows once after activate.
pub async fn fire_activation_trigger(state: &AppState, workflow_id: &str) {
    let Ok(Some(wf)) = state.get_workflow(workflow_id).await else {
        return;
    };
    if !wf.nodes.iter().any(|n| n.node_type == "activationTrigger") {
        return;
    }
    let _ = fire(
        state,
        workflow_id,
        "activationTrigger",
        json!({ "activated": true }),
    )
    .await;
}
