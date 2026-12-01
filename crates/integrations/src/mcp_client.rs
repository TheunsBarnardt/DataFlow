//! Minimal outbound MCP JSON-RPC client (HTTP).

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn call_tool(
    server_url: &str,
    tool: &str,
    arguments: Value,
    headers: HashMap<String, String>,
) -> Result<Value> {
    let url = server_url.trim();
    if url.is_empty() {
        return Err(anyhow!("MCP server URL is required"));
    }
    if tool.trim().is_empty() {
        return Err(anyhow!("MCP tool name is required"));
    }

    let client = reqwest::Client::new();
    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    for (k, v) in &headers {
        req = req.header(k, v);
    }

    // Initialize session (best-effort; some servers require it)
    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "botflow", "version": "1.0" }
        }
    });
    let init_resp = req.try_clone().unwrap_or_else(|| {
        let mut r = client.post(url).header("Content-Type", "application/json");
        for (k, v) in &headers {
            r = r.header(k, v);
        }
        r
    })
    .json(&init_body)
    .send()
    .await;

    let mut session_headers = headers.clone();
    if let Ok(resp) = init_resp {
        if let Some(sid) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            session_headers.insert("mcp-session-id".into(), sid.to_string());
        }
        let _ = resp.text().await;
    }

    let call_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": tool,
            "arguments": arguments,
        }
    });

    let mut call_req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    for (k, v) in &session_headers {
        call_req = call_req.header(k, v);
    }

    let resp = call_req
        .json(&call_body)
        .send()
        .await
        .map_err(|e| anyhow!("MCP call failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!("MCP HTTP {status}: {text}"));
    }

    // Handle plain JSON or SSE-ish payloads
    if let Ok(v) = serde_json::from_str::<Value>(&text) {
        if let Some(err) = v.get("error") {
            return Err(anyhow!("MCP error: {err}"));
        }
        return Ok(v.get("result").cloned().unwrap_or(v));
    }

    // Extract last JSON object from SSE data lines
    for line in text.lines().rev() {
        let line = line.trim();
        let data = line.strip_prefix("data:").map(str::trim).unwrap_or(line);
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(err) = v.get("error") {
                return Err(anyhow!("MCP error: {err}"));
            }
            return Ok(v.get("result").cloned().unwrap_or(v));
        }
    }

    Ok(json!({ "raw": text }))
}
