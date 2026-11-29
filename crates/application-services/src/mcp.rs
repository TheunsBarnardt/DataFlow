use anyhow::{anyhow, Result};
use botflow_storage::{self as storage};
use botflow_workflow_model::WorkflowDoc;
use serde_json::{json, Value};
use std::time::Duration;

use crate::AppState;

impl AppState {
    pub async fn get_mcp_settings(&self) -> Result<Value> {
        let raw = storage::get_mcp_settings_raw(&self.db).await?;
        let enabled = raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let workflows = self.list_workflows().await?;
        let exposed: Vec<Value> = workflows
            .iter()
            .filter(|w| w.available_in_mcp.unwrap_or(false))
            .map(workflow_mcp_summary)
            .collect();
        let all: Vec<Value> = workflows.iter().map(workflow_mcp_summary).collect();
        Ok(json!({
            "enabled": enabled,
            "serverPath": "/mcp-server/http",
            "exposedCount": exposed.len(),
            "workflows": all,
        }))
    }

    pub async fn update_mcp_settings(&self, patch: Value) -> Result<Value> {
        let mut current = storage::get_mcp_settings_raw(&self.db).await?;
        if let Some(enabled) = patch.get("enabled").and_then(|v| v.as_bool()) {
            if let Some(obj) = current.as_object_mut() {
                obj.insert("enabled".into(), json!(enabled));
            }
        }
        let _ = storage::save_mcp_settings_raw(&self.db, current).await?;
        self.get_mcp_settings().await
    }

    pub async fn mcp_is_enabled(&self) -> Result<bool> {
        let raw = storage::get_mcp_settings_raw(&self.db).await?;
        Ok(raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub async fn set_workflow_available_in_mcp(
        &self,
        id: &str,
        available: bool,
        actor_id: &str,
        actor: &str,
    ) -> Result<Option<WorkflowDoc>> {
        self.patch_workflow_as(
            id,
            json!({ "availableInMcp": available }),
            actor_id,
            actor,
        )
        .await
    }

    /// Preview search — every workflow the caller can see (availableInMCP flagged).
    pub async fn mcp_search_workflows(&self, query: Option<&str>, limit: usize) -> Result<Value> {
        let q = query.unwrap_or("").trim().to_lowercase();
        let rows: Vec<Value> = self
            .list_workflows()
            .await?
            .into_iter()
            .filter(|w| {
                if q.is_empty() {
                    return true;
                }
                let name = w.name.to_lowercase();
                let id = w.id.as_deref().unwrap_or("").to_lowercase();
                let desc = w.description.as_deref().unwrap_or("").to_lowercase();
                name.contains(&q) || id.contains(&q) || desc.contains(&q)
            })
            .take(limit.max(1).min(100))
            .map(|w| {
                json!({
                    "id": w.id,
                    "name": w.name,
                    "description": w.description,
                    "availableInMCP": w.available_in_mcp.unwrap_or(false),
                    "enabled": w.enabled,
                    "tags": w.tags,
                })
            })
            .collect();
        let count = rows.len();
        Ok(json!({ "data": rows, "count": count }))
    }

    pub async fn mcp_get_workflow_details(&self, id: &str) -> Result<Value> {
        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        if !wf.available_in_mcp.unwrap_or(false) {
            return Err(anyhow!(
                "workflow is not Available in MCP; enable it in Settings → Instance-level MCP"
            ));
        }
        let triggers: Vec<Value> = wf
            .nodes
            .iter()
            .filter(|n| is_trigger_type(&n.node_type))
            .map(|n| {
                json!({
                    "id": n.id,
                    "name": n.name,
                    "type": n.node_type,
                })
            })
            .collect();
        Ok(json!({
            "workflow": {
                "id": wf.id,
                "name": wf.name,
                "description": wf.description,
                "enabled": wf.enabled,
                "availableInMCP": true,
                "tags": wf.tags,
                "nodeCount": wf.nodes.len(),
                "triggers": triggers,
                "nodes": wf.nodes.iter().map(|n| json!({
                    "id": n.id,
                    "name": n.name,
                    "type": n.node_type,
                    "parameters": n.parameters,
                })).collect::<Vec<_>>(),
                "edges": wf.edges,
            }
        }))
    }

    pub async fn mcp_execute_workflow(&self, id: &str, input: Value) -> Result<Value> {
        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        if !wf.available_in_mcp.unwrap_or(false) {
            return Err(anyhow!(
                "workflow is not Available in MCP; enable it in Settings → Instance-level MCP"
            ));
        }
        let run = self
            .run_workflow_and_wait(id, input, Duration::from_secs(120))
            .await?;
        Ok(json!({
            "executionId": run.id,
            "status": run.status,
            "finishedAt": run.finished_at,
            "error": run.error,
            "output": run.output,
        }))
    }
}

fn workflow_mcp_summary(w: &WorkflowDoc) -> Value {
    json!({
        "id": w.id,
        "name": w.name,
        "description": w.description,
        "enabled": w.enabled,
        "availableInMcp": w.available_in_mcp.unwrap_or(false),
    })
}

fn is_trigger_type(t: &str) -> bool {
    matches!(
        t,
        "manual"
            | "webhook"
            | "schedule"
            | "cron"
            | "apiEndpoint"
            | "chatTrigger"
            | "mcpServerTrigger"
            | "formTrigger"
            | "outlookTrigger"
            | "rabbitmqTrigger"
    )
}
