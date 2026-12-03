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
    ) -> Result<Value, NodeError> {
        let max = self.max_subworkflow_depth();
        if depth >= max {
            return Err(NodeError::msg(format!(
                "sub-workflow depth {depth} exceeds max {max}"
            )));
        }
        if wait {
            let run = self
                .app
                .run_workflow_and_wait_at_depth(
                    workflow_id,
                    input,
                    Duration::from_secs(120),
                    depth + 1,
                )
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?;
            Ok(json!({
                "runId": run.id,
                "status": format!("{:?}", run.status),
                "output": run.output,
                "error": run.error,
            }))
        } else {
            let run = self
                .app
                .run_workflow_at_depth(workflow_id, input, depth + 1)
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?;
            Ok(json!({
                "runId": run.id,
                "status": "queued",
                "note": "child workflow started without waiting",
            }))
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
