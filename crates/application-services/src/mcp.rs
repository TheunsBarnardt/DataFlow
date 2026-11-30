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
            "permissionModel": "inherited",
            "permissionNotes": [
                "MCP inherits the authenticated user or API Integration client's roles — there is no separate mcp.invoke grant.",
                "Auth: Bearer <JWT|API key>, X-Api-Key, or X-Client-Id + X-Client-Password (from Settings → API Integration).",
                "workflows.read → search_workflows, get_workflow_details",
                "workflows.write → create_workflow, update_workflow, create_api_project",
                "execute → execute_workflow (workflow must be Available in MCP)",
                "api.invoke → call published API projects (same as /apis/{slug})",
                "settings.manage → create/update/delete Context preferences"
            ],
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

    /// Preview search — workflows the caller can list (permission gated at the MCP route).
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
                "availableInMCP": wf.available_in_mcp.unwrap_or(false),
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

    pub async fn mcp_create_workflow(
        &self,
        name: &str,
        workflow: Option<Value>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let name = name.trim();
        let name = if name.is_empty() { "My workflow" } else { name };
        let mut seed: WorkflowDoc = if let Some(raw) = workflow {
            let mut base: WorkflowDoc = serde_json::from_value(json!({ "name": name }))
                .unwrap_or_else(|_| {
                    serde_json::from_value(json!({ "name": "My workflow" }))
                        .expect("minimal workflow")
                });
            if let Ok(partial) = serde_json::from_value::<WorkflowDoc>(raw.clone()) {
                base = partial;
                if base.name.trim().is_empty() {
                    base.name = name.to_string();
                }
            } else if let Some(obj) = raw.as_object() {
                if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
                    base.name = n.to_string();
                }
                if let Ok(nodes) =
                    serde_json::from_value(obj.get("nodes").cloned().unwrap_or(json!([])))
                {
                    base.nodes = nodes;
                }
                if let Ok(edges) =
                    serde_json::from_value(obj.get("edges").cloned().unwrap_or(json!([])))
                {
                    base.edges = edges;
                }
            }
            base
        } else {
            serde_json::from_value(json!({ "name": name })).unwrap_or_else(|_| {
                serde_json::from_value(json!({ "name": "My workflow" })).expect("minimal workflow")
            })
        };
        if seed.name.trim().is_empty() {
            seed.name = "My workflow".into();
        }
        let saved = self.create_workflow_as(seed, actor_id, actor).await?;
        Ok(json!({
            "ok": true,
            "workflowId": saved.id,
            "name": saved.name,
            "nodeCount": saved.nodes.len(),
        }))
    }

    pub async fn mcp_update_workflow(
        &self,
        id: &str,
        patch: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let existing = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let mut base = serde_json::to_value(&existing)?;
        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                if k == "_id" || k == "id" {
                    continue;
                }
                base[k] = v.clone();
            }
        }
        if let Some(wid) = &existing.id {
            base["_id"] = json!(wid);
        }
        let mut wf: WorkflowDoc = serde_json::from_value(base)?;
        wf.id = existing.id.clone();
        let saved = self
            .update_workflow_as(id, wf, actor_id, actor)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        Ok(json!({
            "ok": true,
            "workflowId": saved.id,
            "name": saved.name,
            "nodeCount": saved.nodes.len(),
            "edgeCount": saved.edges.len(),
            "enabled": saved.enabled,
        }))
    }

    pub async fn mcp_create_api_project(
        &self,
        name: &str,
        slug: Option<&str>,
        version: Option<&str>,
        description: Option<&str>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let project = self
            .create_api_project_as(name, slug, version, description, actor_id, actor)
            .await?;
        let id = project
            .get("_id")
            .or_else(|| project.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(json!({
            "ok": true,
            "apiProjectId": id,
            "project": project,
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
