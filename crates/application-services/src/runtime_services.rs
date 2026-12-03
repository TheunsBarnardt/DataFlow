//! Host RuntimeServices backed by AppState (child workflows + outbound MCP).

use crate::AppState;
use async_trait::async_trait;
use botflow_node_api::{NodeError, RuntimeServices};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Thin wrapper so dyn RuntimeServices does not create recursive Send issues on AppState methods.
#[derive(Clone)]
pub struct AppRuntimeServices {
    pub app: Arc<AppState>,
}

#[async_trait]
impl RuntimeServices for AppRuntimeServices {
    async fn run_child_workflow(
        &self,
        workflow_id: &str,
        input: Value,
        wait: bool,
        depth: u32,
        wait_timeout: Option<Duration>,
        parent_run_id: Option<&str>,
    ) -> Result<Value, NodeError> {
        let max = self.max_subworkflow_depth();
        if depth >= max {
            return Err(NodeError::msg(format!(
                "sub-workflow depth {depth} exceeds max {max}"
            )));
        }
        // Always start via the non-blocking path so parallel Execute Sub-workflow
        // nodes share one completion model (active_runs + DB), then optionally wait.
        let run = self
            .app
            .run_workflow_at_depth_linked(workflow_id, input, depth + 1, parent_run_id)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        let child_id = run
            .id
            .clone()
            .ok_or_else(|| NodeError::msg("child run missing id"))?;
        if let Some(parent) = parent_run_id.filter(|s| !s.is_empty()) {
            let _ = self.app.append_child_run_id(parent, &child_id).await;
        }
        if !wait {
            return Ok(json!({
                "runId": child_id,
                "workflowId": workflow_id,
                "status": "queued",
                "note": "child workflow started without waiting",
            }));
        }
        let run_id = child_id;
        // Prefer executeWorkflow.timeoutMs; default 120s; never below 30s.
        let wait_for = wait_timeout
            .unwrap_or(Duration::from_secs(120))
            .max(Duration::from_secs(30));
        let deadline = tokio::time::Instant::now() + wait_for;
        loop {
            let handle = {
                let guard = self.app.active_runs.read().await;
                guard.get(&run_id).cloned()
            };
            if let Some(h) = handle {
                // Lean check — avoid cloning full step I/O on every poll tick.
                let done = {
                    let guard = h.run.lock().await;
                    if guard.finished_at.is_none() {
                        None
                    } else {
                        Some(json!({
                            "runId": guard.id,
                            "workflowId": workflow_id,
                            "status": guard.status,
                            "output": guard.output,
                            "error": guard.error,
                        }))
                    }
                };
                if let Some(result) = done {
                    return Ok(result);
                }
            } else if let Ok(Some(doc)) = self.app.get_run(&run_id).await {
                if doc.finished_at.is_some() {
                    return Ok(json!({
                        "runId": doc.id,
                        "workflowId": workflow_id,
                        "status": doc.status,
                        "output": doc.output,
                        "error": doc.error,
                    }));
                }
            }
            if tokio::time::Instant::now() >= deadline {
                let _ = self.app.cancel_run(&run_id).await;
                return Err(NodeError::msg(format!(
                    "sub-workflow timed out after {}s",
                    wait_for.as_secs()
                )));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn call_mcp_tool(
        &self,
        server_url: &str,
        tool: &str,
        arguments: Value,
        headers: HashMap<String, String>,
    ) -> Result<Value, NodeError> {
        botflow_integrations::mcp_client::call_tool(server_url, tool, arguments, headers)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))
    }

    async fn complete_chat(
        &self,
        prompt: &str,
        model: Option<&str>,
        max_tokens: u64,
    ) -> Result<Option<(String, Value, bool)>, NodeError> {
        match self
            .app
            .complete_chat_for_nodes(prompt, model, max_tokens)
            .await
        {
            Ok(tuple) => Ok(Some(tuple)),
            Err(e) => {
                // Fall back to env/offline path in the llm node when Assistant is not ready.
                let msg = e.to_string();
                if msg.contains("No AI provider is ready")
                    || msg.contains("not supported on llm")
                    || msg.contains("CLI providers")
                {
                    Ok(None)
                } else {
                    Err(NodeError::msg(msg))
                }
            }
        }
    }
}

impl AppState {
    pub fn runtime_services(self: &Arc<Self>) -> Arc<dyn RuntimeServices> {
        Arc::new(AppRuntimeServices {
            app: self.clone(),
        })
    }

    pub fn runtime_services_owned(&self) -> Arc<dyn RuntimeServices> {
        Arc::new(AppRuntimeServices {
            app: Arc::new(self.clone()),
        })
    }
}
