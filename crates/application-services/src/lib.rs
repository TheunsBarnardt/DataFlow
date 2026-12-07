mod agent;
mod cli_sidecar;
mod context;
mod event_poller;
mod mcp;
pub mod mcp_capability;
pub use botflow_mcp_ui as mcp_ui;
pub mod data_api;
pub mod export_csharp_data_api;
mod rabbitmq;
mod readiness;
mod runtime_cache;
mod runtime_services;
mod schedule_poller;

pub use agent::AgentChatMode;
pub use event_poller::{
    fire_activation_trigger, fire_error_triggers, spawn_event_poller,
};
pub use mcp_capability::{
    args_hash, builtin_tool_specs, error_envelope, extract_run_trigger, safe_error_message,
    sql_statement_is_mutating, success_envelope, tool_spec_by_name, with_mcp_trigger,
    workflow_sql_risk, ApprovalIntent, ApprovalStore, EgressClass, McpRateLimiter, ToolRisk,
    ToolSpec, BOTFLOW_TRIGGER_KEY, TRIGGER_API, TRIGGER_MCP, TRIGGER_STUDIO,
};
pub use rabbitmq::{run_worker_loop, JobMessage, RabbitMq, JOBS_QUEUE, MAX_JOB_ATTEMPTS};
pub use data_api::is_data_api_project;
pub use export_csharp_data_api::{export_data_api_csharp_zip, ExportSummary};
pub use readiness::{assess_workflow_readiness, WorkflowReadiness};
pub use runtime_cache::RuntimeCache;
pub use schedule_poller::{
    compute_next_run, compute_next_run_many, cron_from_workflow, crons_from_workflow,
    next_run_after, spawn_schedule_poller,
};

use anyhow::{anyhow, Result};
use botflow_events::EventBus;
use botflow_node_api::NodeRegistry;
use botflow_runtime_core::{RunHandle, RuntimeLimits};
use botflow_runtime_scheduler::Scheduler;
use botflow_security::{redact_value, SecretBox};
use botflow_storage::{self as storage, Db};
use botflow_workflow_model::{RunDoc, WorkflowDoc};
use botflow_workflow_validation::validate_workflow;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, RwLock, Semaphore};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub registry: Arc<NodeRegistry>,
    pub events: EventBus,
    pub scheduler: Arc<Scheduler>,
    pub secrets: SecretBox,
    pub active_runs: Arc<RwLock<HashMap<String, RunHandle>>>,
    /// Caps nested Execute Sub-workflow starts so parallel fan-out cannot wedge the engine/UI.
    pub subworkflow_slots: Arc<Semaphore>,
    pub cache: RuntimeCache,
    pub mq: Option<Arc<RabbitMq>>,
}

tokio::task_local! {
    /// Principal (user id) on whose behalf runs started inside the scope are executed.
    static RUN_ACTOR: String;
}

/// Run `fut` so that any workflow run it starts is owned by `actor`.
/// Runs are private to their owner: list / get / cancel / clear are all scoped by it.
pub async fn with_run_actor<F: std::future::Future>(actor: &str, fut: F) -> F::Output {
    RUN_ACTOR.scope(actor.to_string(), fut).await
}

/// Owner of a new run. Precedence: parent run (sub-workflow) → explicit scope →
/// authenticated `jwt.sub` in the input → the workflow's creator (webhook / schedule / error triggers).
fn resolve_run_actor(wf: &WorkflowDoc, input: &Value, parent_actor: Option<String>) -> Option<String> {
    let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.to_string());
    parent_actor
        .filter(|s| !s.is_empty())
        .or_else(|| RUN_ACTOR.try_with(|a| a.clone()).ok().filter(|s| !s.is_empty()))
        .or_else(|| {
            let obj = match input {
                Value::Object(_) => Some(input),
                Value::Array(a) => a.first(),
                _ => None,
            }?;
            obj.get("jwt")
                .and_then(|j| j.get("sub"))
                .and_then(|v| v.as_str())
                .and_then(non_empty)
        })
        .or_else(|| wf.created_by.as_deref().and_then(non_empty))
}

fn lean_node_state(ns: &botflow_workflow_model::NodeRunState) -> botflow_workflow_model::NodeRunState {
    botflow_workflow_model::NodeRunState {
        node_id: ns.node_id.clone(),
        node_name: ns.node_name.clone(),
        status: ns.status,
        started_at: ns.started_at,
        finished_at: ns.finished_at,
        input: None,
        output: None,
        error: ns.error.clone(),
        attempt: ns.attempt,
    }
}

fn lean_run_snapshot(run: &RunDoc) -> RunDoc {
    RunDoc {
        id: run.id.clone(),
        workflow_id: run.workflow_id.clone(),
        workflow_version: run.workflow_version,
        workflow_name: run.workflow_name.clone(),
        status: run.status,
        trigger: run.trigger.clone(),
        input: Value::Null,
        output: None,
        error: run.error.clone(),
        node_states: run.node_states.iter().map(lean_node_state).collect(),
        trace_id: run.trace_id.clone(),
        started_at: run.started_at,
        finished_at: run.finished_at,
        actor: run.actor.clone(),
        time_saved_minutes: run.time_saved_minutes,
        parent_run_id: run.parent_run_id.clone(),
        child_run_ids: run.child_run_ids.clone(),
    }
}

fn max_parallel_subworkflows() -> usize {
    std::env::var("MAX_PARALLEL_SUBWORKFLOWS")
        .ok()
        .and_then(|v| v.parse().ok())
        // Path-based partitions are cheap; allow full EOD fan-out by default.
        .unwrap_or(7)
        .max(1)
}

impl AppState {
    pub fn new(db: Db, registry: NodeRegistry, secrets: SecretBox, limits: RuntimeLimits) -> Self {
        Self::new_with_mq(db, registry, secrets, limits, None)
    }

    pub fn new_with_mq(
        db: Db,
        registry: NodeRegistry,
        secrets: SecretBox,
        limits: RuntimeLimits,
        mq: Option<Arc<RabbitMq>>,
    ) -> Self {
        let registry = Arc::new(registry);
        let events = EventBus::default();
        let scheduler = Arc::new(Scheduler::new(registry.clone(), events.clone(), limits));
        let subworkflow_slots = Arc::new(Semaphore::new(max_parallel_subworkflows()));
        Self {
            db,
            registry,
            events,
            scheduler,
            secrets,
            active_runs: Arc::new(RwLock::new(HashMap::new())),
            subworkflow_slots,
            cache: RuntimeCache::new(),
            mq,
        }
    }

    pub async fn list_workflows(&self) -> Result<Vec<WorkflowDoc>> {
        storage::list_workflows(&self.db).await
    }

    pub async fn list_folders(&self) -> Result<Vec<botflow_workflow_model::FolderDoc>> {
        storage::list_folders(&self.db).await
    }

    pub async fn get_folder(
        &self,
        id: &str,
    ) -> Result<Option<botflow_workflow_model::FolderDoc>> {
        storage::get_folder(&self.db, id).await
    }

    pub async fn create_folder(
        &self,
        folder: botflow_workflow_model::FolderDoc,
    ) -> Result<botflow_workflow_model::FolderDoc> {
        storage::insert_folder(&self.db, folder).await
    }

    pub async fn update_folder(
        &self,
        id: &str,
        folder: botflow_workflow_model::FolderDoc,
    ) -> Result<Option<botflow_workflow_model::FolderDoc>> {
        // Prevent cycles: parent cannot be self or a descendant.
        if folder.parent_id.as_deref() == Some(id) {
            return Err(anyhow!("folder cannot be its own parent"));
        }
        if let Some(pid) = folder.parent_id.as_deref() {
            let mut walk = Some(pid.to_string());
            let mut guard = 0;
            while let Some(cur) = walk {
                if cur == id {
                    return Err(anyhow!("folder parent would create a cycle"));
                }
                walk = storage::get_folder(&self.db, &cur)
                    .await?
                    .and_then(|f| f.parent_id);
                guard += 1;
                if guard > 64 {
                    break;
                }
            }
        }
        storage::update_folder(&self.db, id, folder).await
    }

    pub async fn delete_folder(&self, id: &str) -> Result<bool> {
        storage::delete_folder(&self.db, id).await
    }

    pub async fn get_workflow(&self, id: &str) -> Result<Option<WorkflowDoc>> {
        if let Some(cached) = self.cache.get_workflow(id).await {
            return Ok(Some((*cached).clone()));
        }
        let wf = storage::get_workflow(&self.db, id).await?;
        if let Some(ref doc) = wf {
            self.cache.put_workflow(doc.clone()).await;
        }
        Ok(wf)
    }

    pub async fn create_workflow(&self, wf: WorkflowDoc) -> Result<WorkflowDoc> {
        self.create_workflow_as(wf, "system", "system").await
    }

    pub async fn create_workflow_as(
        &self,
        mut wf: WorkflowDoc,
        actor_id: &str,
        actor: &str,
    ) -> Result<WorkflowDoc> {
        // Studio "New workflow" starts empty; seed a manual trigger so validation + canvas work.
        if wf.nodes.is_empty() {
            wf.nodes.push(botflow_workflow_model::WorkflowNode {
                id: uuid::Uuid::new_v4().to_string(),
                name: "Manual Trigger".into(),
                node_type: "manual".into(),
                position: botflow_workflow_model::Position { x: 120.0, y: 160.0 },
                parameters: serde_json::json!({}),
                settings: None,
            });
        }
        normalize_workflow_request_schemas(&mut wf);
        let issues = validate_workflow(&wf, Some(&self.registry));
        if !issues.ok() {
            return Err(anyhow!(
                "validation failed: {}",
                serde_json::to_string(&issues.issues).unwrap_or_default()
            ));
        }
        let saved = storage::insert_workflow(&self.db, wf).await?;
        let rid = saved.id.clone().unwrap_or_default();
        let after = serde_json::to_value(&saved).unwrap_or_else(|_| json!({ "name": saved.name }));
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "workflow",
            "create",
            &rid,
            &saved.name,
            None,
            Some(after),
        )
        .await;
        self.sync_api_endpoint_registry(&saved).await;
        Ok(saved)
    }

    /// Create an API project (name/slug/version). Used by the home Agent and HTTP routes.
    pub async fn create_api_project_as(
        &self,
        name: &str,
        slug: Option<&str>,
        version: Option<&str>,
        description: Option<&str>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let name = name.trim();
        let name = if name.is_empty() { "New API" } else { name };
        let mut slug = slugify_api(slug.unwrap_or(name));
        if slug.is_empty() {
            slug = format!("api-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        }
        if storage::find_api_project_by_slug(&self.db, &slug)
            .await?
            .is_some()
        {
            return Err(anyhow!("Slug '{slug}' already exists"));
        }
        let now = chrono::Utc::now().to_rfc3339();
        let jwt_secret = format!(
            "{:x}{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            &uuid::Uuid::new_v4().to_string()[..8]
        );
        let doc = json!({
            "name": name,
            "slug": slug,
            "description": description.unwrap_or_default(),
            "version": version.unwrap_or("v1"),
            "enabled": true,
            "auth": { "mode": "jwt", "jwtSecret": jwt_secret },
            "schemas": {},
            "createdBy": actor_id,
            "updatedBy": actor,
            "createdAt": now,
            "updatedAt": chrono::Utc::now().to_rfc3339(),
        });
        let project = storage::insert_api_project(&self.db, doc).await?;
        let rid = project
            .get("_id")
            .or_else(|| project.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let rname = project
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(name)
            .to_string();
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "apiProject",
            "create",
            &rid,
            &rname,
            None,
            Some(project.clone()),
        )
        .await;
        Ok(project)
    }

    /// Patch an API project (name/slug/description/version/enabled/auth/schemas).
    pub async fn update_api_project_as(
        &self,
        id: &str,
        patch: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let existing = storage::get_api_project(&self.db, id)
            .await?
            .ok_or_else(|| anyhow!("API project not found"))?;
        let mut slug = existing
            .get("slug")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(raw) = patch.get("slug").and_then(|v| v.as_str()) {
            slug = slugify_api(raw);
            if slug.is_empty() {
                return Err(anyhow!("Invalid slug"));
            }
            if let Some(clash) = storage::find_api_project_by_slug(&self.db, &slug).await? {
                let clash_id = clash.get("_id").and_then(|v| v.as_str()).unwrap_or("");
                if clash_id != id {
                    return Err(anyhow!("Slug '{slug}' already exists"));
                }
            }
        }
        let name = patch
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                existing
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("New API")
                    .to_string()
            });
        let description = patch
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                existing
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            });
        let version = patch
            .get("version")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                existing
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("v1")
                    .to_string()
            });
        let enabled = patch
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| {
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
            "updatedBy": actor,
            "updatedAt": chrono::Utc::now().to_rfc3339(),
        });
        if let Some(auth) = patch.get("auth") {
            set["auth"] = auth.clone();
        }
        if let Some(schemas) = patch.get("schemas") {
            set["schemas"] = schemas.clone();
        }
        if let Some(kind) = patch.get("kind") {
            set["kind"] = kind.clone();
        }
        if let Some(data_api) = patch.get("dataApi") {
            set["dataApi"] = data_api.clone();
        }
        if let Some(enhancements) = patch.get("enhancements") {
            set["enhancements"] = enhancements.clone();
        }
        let project = storage::update_api_project(&self.db, id, set)
            .await?
            .ok_or_else(|| anyhow!("API project not found"))?;
        let rname = project
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&name)
            .to_string();
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "apiProject",
            "update",
            id,
            &rname,
            Some(existing),
            Some(project.clone()),
        )
        .await;
        // Data Api pools resolve from node credential on each call — no boot reload.
        Ok(project)
    }

    /// Create one API endpoint workflow under a project.
    ///
    /// Seeds `apiEndpoint` → optional middle `steps` (mssql / dynamics / …) → `apiRespond`.
    /// Pass `steps` on the endpoint object so the flow is not just trigger→respond.
    pub async fn create_api_endpoint_as(
        &self,
        api_project_id: &str,
        endpoint: &Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<WorkflowDoc> {
        let project = storage::get_api_project(&self.db, api_project_id)
            .await?
            .ok_or_else(|| anyhow!("API project not found"))?;
        let method = endpoint
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .trim()
            .to_uppercase();
        let path = endpoint
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .trim_matches('/')
            .to_string();
        let path = if path.is_empty() {
            format!("endpoint-{}", &uuid::Uuid::new_v4().to_string()[..6])
        } else {
            path
        };
        let name = endpoint
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{method} {path}"));
        let default_auth = project
            .pointer("/auth/mode")
            .and_then(|v| v.as_str())
            .filter(|&m| m == "jwt")
            .unwrap_or("none");
        let auth = endpoint
            .get("auth")
            .and_then(|v| v.as_str())
            .unwrap_or(default_auth);
        let tag = endpoint
            .get("tag")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| path.split('/').next().unwrap_or("default").to_string());
        let summary = endpoint
            .get("summary")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| name.clone());

        let steps = endpoint
            .get("steps")
            .or_else(|| endpoint.get("nodes"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let trigger_id = format!("n_{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let respond_id = format!("n_{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let x_gap = 280.0;
        let y = 120.0;

        let mut trigger_params = json!({
            "path": path,
            "method": method,
            "auth": auth,
            "tag": tag,
            "summary": summary,
        });
        if let Some(obj) = trigger_params.as_object_mut() {
            if let Some(v) = endpoint.get("requestQuerySchema") {
                obj.insert(
                    "requestQuerySchema".into(),
                    normalize_request_schema(v.clone()),
                );
            }
            if let Some(v) = endpoint.get("requestBodySchema") {
                obj.insert(
                    "requestBodySchema".into(),
                    normalize_request_schema(v.clone()),
                );
            }
            // When schemas aren't passed, infer Query Params / Body from $json.query.* / $json.body.* in steps.
            let (inferred_query, inferred_body) = infer_request_schemas_from_steps(&steps);
            if !obj.contains_key("requestQuerySchema") {
                if let Some(schema) = inferred_query {
                    obj.insert("requestQuerySchema".into(), schema);
                }
            }
            if !obj.contains_key("requestBodySchema") {
                if let Some(schema) = inferred_body {
                    obj.insert("requestBodySchema".into(), schema);
                }
            }
        }

        let mut nodes = vec![botflow_workflow_model::WorkflowNode {
            id: trigger_id.clone(),
            node_type: "apiEndpoint".into(),
            name: "API Endpoint".into(),
            position: botflow_workflow_model::Position { x: 80.0, y },
            parameters: trigger_params,
            settings: None,
        }];

        let mut prev_id = trigger_id;
        let mut edges = Vec::new();

        for (i, step) in steps.iter().enumerate() {
            let (node, edge) =
                build_endpoint_step_node(step, i, &prev_id, 80.0 + x_gap * (i as f64 + 1.0), y)?;
            prev_id = node.id.clone();
            nodes.push(node);
            edges.push(edge);
        }

        let respond_x = 80.0 + x_gap * (steps.len() as f64 + 1.0);
        let mut respond_params = json!({
            "statusCode": 200,
            "responseData": "firstEntryJson",
            "responseSchema": { "type": "object", "properties": {}, "required": [] },
        });
        if let Some(resp) = endpoint.get("respond").or_else(|| endpoint.get("response")) {
            if let Some(obj) = resp.as_object() {
                if let Some(dest) = respond_params.as_object_mut() {
                    for (k, v) in obj {
                        dest.insert(k.clone(), v.clone());
                    }
                }
            }
        } else if let Some(schema) = endpoint.get("responseSchema") {
            // Catalog-style top-level responseSchema → apiRespond parameters
            if let Some(dest) = respond_params.as_object_mut() {
                dest.insert("responseSchema".into(), schema.clone());
            }
        }
        nodes.push(botflow_workflow_model::WorkflowNode {
            id: respond_id.clone(),
            node_type: "apiRespond".into(),
            name: "Respond to API".into(),
            position: botflow_workflow_model::Position {
                x: respond_x,
                y,
            },
            parameters: respond_params,
            settings: None,
        });
        edges.push(botflow_workflow_model::WorkflowEdge {
            id: format!("e_{}", &uuid::Uuid::new_v4().to_string()[..8]),
            source: prev_id,
            target: respond_id.clone(),
            source_handle: None,
            target_handle: None,
        });

        let wf = WorkflowDoc {
            id: None,
            name,
            description: Some(String::new()),
            enabled: true,
            version: 1,
            schema_version: botflow_workflow_model::WORKFLOW_SCHEMA_VERSION,
            nodes,
            edges,
            tags: Some(vec![tag]),
            folder_id: None,
            time_saved_minutes: None,
            kind: Some("apiEndpoint".into()),
            api_project_id: Some(api_project_id.to_string()),
            available_in_mcp: None,
            created_by: Some(actor_id.to_string()),
            updated_by: Some(actor.to_string()),
            owner_id: None,
            visibility: None,
            created_at: None,
            updated_at: None,
        };
        let created = self.create_workflow_as(wf, actor_id, actor).await?;
        let wid = created.id.clone().unwrap_or_default();
        let _ = storage::record_change(
            &self.db,
            actor_id,
            actor,
            "apiEndpoint",
            "create",
            &wid,
            &created.name,
            None,
            serde_json::to_value(&created).ok(),
        )
        .await;
        Ok(created)
    }

    pub async fn update_workflow(&self, id: &str, wf: WorkflowDoc) -> Result<Option<WorkflowDoc>> {
        self.update_workflow_as(id, wf, "system", "system").await
    }

    pub async fn update_workflow_as(
        &self,
        id: &str,
        mut wf: WorkflowDoc,
        actor_id: &str,
        actor: &str,
    ) -> Result<Option<WorkflowDoc>> {
        // MCP clients often mark every property as string; upgrade weak defaults by name.
        normalize_workflow_request_schemas(&mut wf);
        let issues = validate_workflow(&wf, Some(&self.registry));
        if !issues.ok() {
            return Err(anyhow!(
                "validation failed: {}",
                serde_json::to_string(&issues.issues).unwrap_or_default()
            ));
        }
        let before = storage::get_workflow(&self.db, id)
            .await?
            .and_then(|w| serde_json::to_value(&w).ok());
        let saved = storage::update_workflow(&self.db, id, wf).await?;
        self.cache.invalidate_workflow(id).await;
        if let Some(ref wf) = saved {
            self.cache.put_workflow(wf.clone()).await;
            let after = serde_json::to_value(wf).unwrap_or_else(|_| json!({ "id": id }));
            let _ = storage::record_change(
                &self.db,
                actor_id,
                actor,
                "workflow",
                "update",
                id,
                &wf.name,
                before,
                Some(after),
            )
            .await;
            self.sync_api_endpoint_registry(wf).await;
        }
        Ok(saved)
    }

    pub fn workflow_readiness(&self, wf: &WorkflowDoc) -> WorkflowReadiness {
        assess_workflow_readiness(wf)
    }

    /// Enable a workflow after readiness checks; optionally upsert schedule from schedule node.
    pub async fn activate_workflow(
        &self,
        id: &str,
        cron: Option<String>,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        let mut wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let readiness = assess_workflow_readiness(&wf);
        if !readiness.ok {
            return Err(anyhow!(
                "cannot activate: non-ready nodes {}",
                readiness.not_ready_types.join(", ")
            ));
        }
        wf.enabled = true;
        let saved = self
            .update_workflow_as(id, wf.clone(), actor_id, actor)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;

        let mut schedule_json = Value::Null;
        let has_schedule = saved.nodes.iter().any(|n| {
            n.node_type == "schedule" || n.node_type == "interval"
        });
        if has_schedule {
            let mut crons = crons_from_workflow(&saved);
            if let Some(c) = cron.filter(|s| !s.trim().is_empty()) {
                crons = vec![c];
            }
            if crons.is_empty() {
                crons.push("0 8 * * *".into());
            }
            let cron_expr = crons.first().cloned().unwrap_or_else(|| "0 8 * * *".into());
            let next = compute_next_run_many(&crons);
            let doc = storage::ScheduleDoc {
                id: None,
                workflow_id: id.to_string(),
                cron: cron_expr,
                crons,
                enabled: true,
                next_run_at: Some(next),
            };
            let s = storage::upsert_schedule(&self.db, doc).await?;
            schedule_json = serde_json::to_value(s)?;
        }

        // Fire activationTrigger asynchronously after enable.
        let activation_state = self.clone();
        let activation_id = id.to_string();
        tokio::spawn(async move {
            fire_activation_trigger(&activation_state, &activation_id).await;
        });

        Ok(json!({
            "workflow": saved,
            "readiness": readiness.to_json(),
            "schedule": schedule_json,
        }))
    }

    /// Merge a partial workflow patch (e.g. `{enabled:true}`) onto the stored document.
    pub async fn patch_workflow_as(
        &self,
        id: &str,
        patch: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<Option<WorkflowDoc>> {
        let existing = match self.get_workflow(id).await? {
            Some(w) => w,
            None => return Ok(None),
        };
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
        // Enabling via patch requires readiness (stubs cannot be activated)
        if wf.enabled && !existing.enabled {
            let readiness = assess_workflow_readiness(&wf);
            if !readiness.ok {
                return Err(anyhow!(
                    "cannot activate: non-ready nodes {}",
                    readiness.not_ready_types.join(", ")
                ));
            }
        }
        self.update_workflow_as(id, wf, actor_id, actor).await
    }

    pub async fn delete_workflow(&self, id: &str) -> Result<bool> {
        self.delete_workflow_as(id, "system", "system").await
    }

    pub async fn delete_workflow_as(
        &self,
        id: &str,
        actor_id: &str,
        actor: &str,
    ) -> Result<bool> {
        let before = storage::get_workflow(&self.db, id)
            .await?
            .and_then(|w| serde_json::to_value(&w).ok());
        let name = before
            .as_ref()
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        let _ = storage::delete_api_endpoints_for_workflow(&self.db, id).await;
        let ok = storage::delete_workflow(&self.db, id).await?;
        if ok {
            // Clear run history for this workflow; keep audit trail via record_change below.
            let _ = storage::delete_runs(&self.db, Some(id), None).await;
            let _ = storage::record_change(
                &self.db,
                actor_id,
                actor,
                "workflow",
                "delete",
                id,
                &name,
                before,
                None,
            )
            .await;
        }
        Ok(ok)
    }

    async fn sync_api_endpoint_registry(&self, wf: &WorkflowDoc) {
        let Some(wid) = wf.id.as_deref() else {
            return;
        };
        let _ = storage::sync_api_endpoints_from_workflow(
            &self.db,
            wid,
            wf.api_project_id.as_deref(),
            wf.kind.as_deref(),
            &wf.nodes,
        )
        .await;
    }

    pub async fn validate(&self, wf: &WorkflowDoc) -> botflow_workflow_validation::ValidationResult {
        validate_workflow(wf, Some(&self.registry))
    }

    pub async fn run_workflow(&self, id: &str, input: Value) -> Result<RunDoc> {
        self.run_workflow_at_depth(id, input, 0).await
    }

    pub async fn append_child_run_id(&self, parent_run_id: &str, child_run_id: &str) -> Result<()> {
        // Update in-memory parent first (active run), then Mongo.
        {
            let guard = self.active_runs.read().await;
            if let Some(h) = guard.get(parent_run_id) {
                let mut run = h.run.lock().await;
                if !run.child_run_ids.iter().any(|id| id == child_run_id) {
                    run.child_run_ids.push(child_run_id.to_string());
                }
            }
        }
        storage::append_run_child_id(&self.db, parent_run_id, child_run_id).await
    }

    pub async fn run_workflow_at_depth_linked(
        &self,
        id: &str,
        input: Value,
        subworkflow_depth: u32,
        parent_run_id: Option<&str>,
    ) -> Result<RunDoc> {
        self.run_workflow_at_depth_inner(id, input, subworkflow_depth, parent_run_id)
            .await
    }

    /// Enqueue a workflow run on RabbitMQ when configured; otherwise run in-process.
    pub async fn enqueue_or_run_workflow(&self, id: &str, input: Value) -> Result<Value> {
        if let Some(mq) = &self.mq {
            let msg_id = mq
                .publish_job(&JobMessage {
                    workflow_id: id.to_string(),
                    run_id: None,
                    input: input.clone(),
                    attempts: 0,
                })
                .await?;
            let _ = storage::enqueue_job(&self.db, &msg_id, id).await;
            return Ok(json!({
                "queued": true,
                "workflowId": id,
                "messageId": msg_id,
                "queue": JOBS_QUEUE,
            }));
        }
        let run = self.run_workflow(id, input).await?;
        Ok(json!({ "queued": false, "run": run }))
    }

    pub async fn run_workflow_at_depth(
        &self,
        id: &str,
        input: Value,
        subworkflow_depth: u32,
    ) -> Result<RunDoc> {
        self.run_workflow_at_depth_inner(id, input, subworkflow_depth, None)
            .await
    }

    async fn run_workflow_at_depth_inner(
        &self,
        id: &str,
        input: Value,
        subworkflow_depth: u32,
        parent_run_id: Option<&str>,
    ) -> Result<RunDoc> {
        // Nested runs take a slot until they finish so 7-way parallel waits cannot
        // saturate Mongo/locks and freeze the studio HTTP API.
        let subworkflow_permit: Option<OwnedSemaphorePermit> = if subworkflow_depth > 0 {
            Some(
                self.subworkflow_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|e| anyhow!("subworkflow slot closed: {e}"))?,
            )
        } else {
            None
        };

        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let credentials = self.resolve_credentials_for_nodes(&wf.nodes).await;
        let services = self.runtime_services_owned();
        let parent_actor = match parent_run_id.filter(|s| !s.is_empty()) {
            Some(pid) => self.run_actor_of(pid).await,
            None => None,
        };
        let actor = resolve_run_actor(&wf, &input, parent_actor);
        let handle = self
            .scheduler
            .execute_with_credentials_and_services(
                wf,
                input,
                credentials,
                Some(services),
                subworkflow_depth,
            )
            .await
            .map_err(|e| anyhow!(e))?;
        {
            let mut guard = handle.run.lock().await;
            guard.actor = actor;
            if let Some(pid) = parent_run_id.filter(|s| !s.is_empty()) {
                guard.parent_run_id = Some(pid.to_string());
            }
        }
        let mut run = handle.run.lock().await.clone();
        run = storage::insert_run(&self.db, run).await?;
        {
            let mut guard = handle.run.lock().await;
            guard.id = run.id.clone();
        }
        let run_id = run.id.clone().unwrap_or_default();
        self.active_runs.write().await.insert(run_id.clone(), handle.clone());

        let db = self.db.clone();
        let active = self.active_runs.clone();
        let finished = handle.finished.clone();
        let run_arc = handle.run.clone();
        let err_state = self.clone();
        // Persist status while running so the canvas can show Execute Sub-workflow
        // progress even if the UI poll misses live memory (or the process restarts).
        let db_progress = db.clone();
        let run_progress = run_arc.clone();
        let finished_progress = finished.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(400));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = finished_progress.notified() => break,
                    _ = ticker.tick() => {
                        let lean = {
                            let guard = run_progress.lock().await;
                            if guard.finished_at.is_some() {
                                break;
                            }
                            lean_run_snapshot(&guard)
                        };
                        let _ = storage::update_run_if_unfinished(&db_progress, &lean).await;
                    }
                }
            }
        });
        tokio::spawn(async move {
            // Keep permit until the nested run completes (limits parallel children).
            let _permit = subworkflow_permit;
            // Poll finished_at as well as Notify — notify_waiters is lost if no waiter
            // is registered yet (fast child workflows under parallel executeWorkflow).
            loop {
                {
                    let guard = run_arc.lock().await;
                    if guard.finished_at.is_some() {
                        break;
                    }
                }
                tokio::select! {
                    _ = finished.notified() => {},
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {},
                }
            }
            let final_run = run_arc.lock().await.clone();
            let redacted = RunDoc {
                output: final_run.output.as_ref().map(redact_value),
                ..final_run.clone()
            };
            let _ = storage::update_run(&db, &redacted).await;
            active.write().await.remove(&run_id);
            if matches!(
                final_run.status,
                botflow_workflow_model::RunStatus::Failed
            ) {
                // Offload to a blocking thread so this future stays Send even if
                // nested run_workflow futures are not (RuntimeServices recursion).
                let handle = tokio::runtime::Handle::current();
                std::thread::spawn(move || {
                    let _ = handle.block_on(fire_error_triggers(&err_state, &final_run));
                });
            }
        });

        Ok(run)
    }

    /// Run a workflow and wait until it finishes (public `/apis/{slug}` dispatch).
    pub async fn run_workflow_and_wait(
        &self,
        id: &str,
        input: Value,
        timeout: Duration,
    ) -> Result<RunDoc> {
        self.run_workflow_and_wait_at_depth(id, input, timeout, 0)
            .await
    }

    pub async fn run_workflow_and_wait_at_depth(
        &self,
        id: &str,
        input: Value,
        timeout: Duration,
        subworkflow_depth: u32,
    ) -> Result<RunDoc> {
        let wf = self
            .get_workflow(id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let credentials = self.resolve_credentials_for_nodes(&wf.nodes).await;
        let services = self.runtime_services_owned();
        let actor = resolve_run_actor(&wf, &input, None);
        let handle = self
            .scheduler
            .execute_with_credentials_and_services(
                wf,
                input,
                credentials,
                Some(services),
                subworkflow_depth,
            )
            .await
            .map_err(|e| anyhow!(e))?;
        handle.run.lock().await.actor = actor;
        let mut run = handle.run.lock().await.clone();
        run = storage::insert_run(&self.db, run).await?;
        {
            let mut guard = handle.run.lock().await;
            guard.id = run.id.clone();
        }
        let run_id = run.id.clone().unwrap_or_default();
        self.active_runs
            .write()
            .await
            .insert(run_id.clone(), handle.clone());

        let deadline = tokio::time::Instant::now() + timeout;
        let final_run = loop {
            {
                let guard = handle.run.lock().await;
                if guard.finished_at.is_some() {
                    break guard.clone();
                }
            }
            if tokio::time::Instant::now() >= deadline {
                handle.request_cancel();
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    handle.finished.notified(),
                )
                .await;
                let timed_out = handle.run.lock().await.clone();
                self.active_runs.write().await.remove(&run_id);
                let redacted = RunDoc {
                    output: timed_out.output.as_ref().map(redact_value),
                    ..timed_out
                };
                let _ = storage::update_run(&self.db, &redacted).await;
                return Err(anyhow!(
                    "API workflow timed out after {}s",
                    timeout.as_secs()
                ));
            }
            tokio::select! {
                _ = handle.finished.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(25)) => {},
                _ = tokio::time::sleep_until(deadline) => {},
            }
        };

        let redacted = RunDoc {
            output: final_run.output.as_ref().map(redact_value),
            ..final_run.clone()
        };
        let _ = storage::update_run(&self.db, &redacted).await;
        self.active_runs.write().await.remove(&run_id);
        Ok(final_run)
    }

    /// Decrypt credential blobs referenced by node `credentialId` parameters.
    async fn resolve_credentials_for_nodes(
        &self,
        nodes: &[botflow_workflow_model::WorkflowNode],
    ) -> HashMap<String, Value> {
        let mut ids = Vec::new();
        for node in nodes {
            collect_credential_ids(&node.parameters, &mut ids);
        }
        ids.sort();
        ids.dedup();

        let mut out = HashMap::new();
        for id in ids {
            if let Some(cached) = self.cache.get_credential(&id).await {
                out.insert(id, (*cached).clone());
                continue;
            }
            match storage::get_credential(&self.db, &id).await {
                Ok(Some(c)) => {
                    let data = decrypt_credential_data(&self.secrets, &c.data);
                    self.cache.put_credential(&id, data.clone()).await;
                    out.insert(id, data);
                }
                Ok(None) => {
                    tracing::warn!(credential_id = %id, "credential not found for run");
                }
                Err(e) => {
                    tracing::warn!(credential_id = %id, error = %e, "failed to load credential");
                }
            }
        }
        out
    }

    pub async fn invalidate_credential_cache(&self, id: &str) {
        self.cache.invalidate_credential(id).await;
    }

    /// Execute a single node (UI “Execute step”) — parity with TS `/execute-node`.
    pub async fn execute_single_node(
        &self,
        workflow_id: &str,
        node_id: &str,
        input: Option<Value>,
        parameters: Option<Value>,
    ) -> Result<Value> {
        use botflow_node_api::ExecutionContext;
        use std::time::Duration;
        use tokio_util::sync::CancellationToken;

        let wf = self
            .get_workflow(workflow_id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let mut node = wf
            .nodes
            .into_iter()
            .find(|n| n.id == node_id)
            .ok_or_else(|| anyhow!("node not found"))?;
        if let Some(params) = parameters {
            node.parameters = params;
        }
        let credentials = Arc::new(
            self.resolve_credentials_for_nodes(std::slice::from_ref(&node))
                .await,
        );
        let executor = self
            .registry
            .resolve_for_node(&node)
            .map_err(|e| anyhow!(e))?;
        let input_items = match input {
            None | Some(Value::Null) => {
                if node.node_type == "apiEndpoint" {
                    api_endpoint_request_sample(&node.parameters)
                } else {
                    vec![json!({})]
                }
            }
            Some(Value::Array(arr)) if arr.is_empty() || arr.iter().all(|v| v.is_null()) => {
                if node.node_type == "apiEndpoint" {
                    api_endpoint_request_sample(&node.parameters)
                } else {
                    vec![json!({})]
                }
            }
            Some(Value::Array(arr)) => arr,
            Some(v) => vec![v],
        };
        let services = self.runtime_services_owned();
        let ctx = ExecutionContext {
            run_id: format!("step-{}", uuid::Uuid::new_v4()),
            workflow_id: workflow_id.to_string(),
            trace_id: uuid::Uuid::new_v4().to_string(),
            node,
            input_items,
            cancel: CancellationToken::new(),
            timeout: Duration::from_secs(60),
            credentials,
            variables: Default::default(),
            services: Some(services),
            subworkflow_depth: 0,
            run_trigger: "studio".into(),
        };
        match executor.execute(ctx).await {
            Ok(result) => {
                let output = if result.outputs.len() == 1 {
                    json!(result.outputs[0].items.clone())
                } else {
                    let mut map = serde_json::Map::new();
                    for out in result.outputs {
                        let key = out.output_handle.unwrap_or_else(|| "main".into());
                        map.insert(key, json!(out.items));
                    }
                    Value::Object(map)
                };
                Ok(json!({ "output": output }))
            }
            Err(e) => Ok(json!({ "output": null, "error": e.to_string() })),
        }
    }

    pub async fn cancel_run(&self, id: &str) -> Result<bool> {
        // Clone handle then drop the map guard before touching the run —
        // never hold active_runs across other locks/awaits (deadlocks under parallel waits).
        let handle = {
            let guard = self.active_runs.read().await;
            guard.get(id).cloned()
        };
        if let Some(h) = handle {
            h.request_cancel();
            return Ok(true);
        }
        Ok(false)
    }

    pub async fn get_run(&self, id: &str) -> Result<Option<RunDoc>> {
        let handle = {
            let guard = self.active_runs.read().await;
            guard.get(id).cloned()
        };
        if let Some(h) = handle {
            // Never block the HTTP/UI path indefinitely on a busy run lock.
            match tokio::time::timeout(Duration::from_millis(250), h.run.lock()).await {
                Ok(guard) => return Ok(Some(guard.clone())),
                Err(_) => {
                    // Fall through to last persisted snapshot.
                }
            }
        }
        storage::get_run(&self.db, id).await
    }

    /// Metadata + step headers only (no I/O payloads).
    pub async fn get_run_summary(&self, id: &str) -> Result<Option<RunDoc>> {
        let handle = {
            let guard = self.active_runs.read().await;
            guard.get(id).cloned()
        };
        if let Some(h) = handle {
            match tokio::time::timeout(Duration::from_millis(250), h.run.lock()).await {
                Ok(guard) => return Ok(Some(lean_run_snapshot(&guard))),
                Err(_) => {}
            }
        }
        storage::get_run_summary(&self.db, id).await
    }

    pub async fn get_run_step(
        &self,
        id: &str,
        index: usize,
    ) -> Result<Option<botflow_workflow_model::NodeRunState>> {
        let handle = {
            let guard = self.active_runs.read().await;
            guard.get(id).cloned()
        };
        if let Some(h) = handle {
            match tokio::time::timeout(Duration::from_millis(250), h.run.lock()).await {
                Ok(run) => return Ok(run.node_states.get(index).cloned()),
                Err(_) => {}
            }
        }
        storage::get_run_step(&self.db, id, index).await
    }

    /// Runs started by `actor` only — run history is private to each principal.
    pub async fn list_runs(&self, workflow_id: Option<&str>, actor: &str) -> Result<Vec<RunDoc>> {
        if actor.is_empty() {
            return Ok(Vec::new());
        }
        storage::list_runs_lean(&self.db, workflow_id, 100, Some(actor)).await
    }

    /// Broader run fetch for Insights (current + previous period), scoped to `actor`.
    /// Lean projection — insights only need status / timestamps / workflowId.
    pub async fn list_runs_for_insights(&self, actor: &str) -> Result<Vec<RunDoc>> {
        if actor.is_empty() {
            return Ok(Vec::new());
        }
        storage::list_runs_lean(&self.db, None, 5_000, Some(actor)).await
    }

    /// Delete `actor`'s own runs (optionally for one workflow). Other principals' runs are untouched.
    pub async fn clear_runs(&self, workflow_id: Option<&str>, actor: &str) -> Result<u64> {
        if actor.is_empty() {
            return Ok(0);
        }
        storage::delete_runs(&self.db, workflow_id, Some(actor)).await
    }

    /// Owner (`actor`) of a run — in-memory first, then the persisted document.
    async fn run_actor_of(&self, run_id: &str) -> Option<String> {
        let handle = {
            let guard = self.active_runs.read().await;
            guard.get(run_id).cloned()
        };
        if let Some(h) = handle {
            if let Ok(guard) = tokio::time::timeout(Duration::from_millis(250), h.run.lock()).await {
                return guard.actor.clone();
            }
        }
        storage::get_run_summary(&self.db, run_id)
            .await
            .ok()
            .flatten()
            .and_then(|r| r.actor)
    }

    /// Whether run `run_id` was started by `actor`. Unknown runs and runs without an owner are not owned by anyone.
    pub async fn run_owned_by(&self, run_id: &str, actor: &str) -> bool {
        if actor.is_empty() || run_id.is_empty() {
            return false;
        }
        match self.run_actor_of(run_id).await {
            Some(owner) => owner == actor,
            None => false,
        }
    }
}

/// Request-shaped item for apiEndpoint Execute step when the client omits input.
fn api_endpoint_request_sample(parameters: &Value) -> Vec<Value> {
    let method = parameters
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET");
    let path = parameters
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let query = sample_object_from_schema(parameters.get("requestQuerySchema"));
    let body = {
        let from_schema = sample_object_from_schema(parameters.get("requestBodySchema"));
        if from_schema.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            from_schema
        } else if matches!(
            method.to_ascii_uppercase().as_str(),
            "POST" | "PUT" | "PATCH"
        ) {
            json!({})
        } else {
            Value::Null
        }
    };
    vec![json!({
        "method": method,
        "path": path,
        "headers": {},
        "query": query,
        "body": body,
    })]
}

fn sample_object_from_schema(schema: Option<&Value>) -> Value {
    let Some(schema) = schema.filter(|s| s.is_object()) else {
        return json!({});
    };
    if schema.get("$ref").is_some() {
        return json!({});
    }
    let Some(props) = schema.get("properties").and_then(|v| v.as_object()) else {
        return json!({});
    };
    let mut out = serde_json::Map::new();
    for (k, prop) in props {
        if let Some(d) = prop.get("default").or_else(|| prop.get("example")) {
            out.insert(k.clone(), d.clone());
            continue;
        }
        let sample = match prop.get("type").and_then(|v| v.as_str()) {
            Some("integer") | Some("number") => json!(0),
            Some("boolean") => json!(false),
            Some("array") => json!([]),
            Some("object") => json!({}),
            _ => json!(""),
        };
        out.insert(k.clone(), sample);
    }
    Value::Object(out)
}

fn decrypt_credential_data(secrets: &SecretBox, blob: &str) -> Value {
    if let Ok(v) = secrets.decrypt_json(blob) {
        return v;
    }
    serde_json::from_str(blob).unwrap_or_else(|_| json!({}))
}

fn collect_credential_ids(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "credentialId" || k.eq_ignore_ascii_case("credentials") {
                    if let Some(id) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        out.push(id.to_string());
                    }
                }
                collect_credential_ids(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_credential_ids(v, out);
            }
        }
        _ => {}
    }
}

fn slugify_api(raw: &str) -> String {
    let s: String = raw
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = s.trim_matches('-');
    trimmed.chars().take(64).collect()
}

/// Pull `$json.query.foo` / `$json.body.bar` (also `?.`) names from step JSON and build object schemas.
fn infer_request_schemas_from_steps(steps: &[Value]) -> (Option<Value>, Option<Value>) {
    let blob = serde_json::to_string(steps).unwrap_or_default();
    let query_keys = extract_json_section_keys(&blob, "query");
    let body_keys = extract_json_section_keys(&blob, "body");
    (
        object_schema_from_keys(&query_keys),
        object_schema_from_keys(&body_keys),
    )
}

fn extract_json_section_keys(blob: &str, section: &str) -> Vec<String> {
    let mut keys = Vec::new();
    // Match $json.query.foo and $json.body?.Bar
    let needle = format!("$json.{section}");
    let mut start = 0;
    while let Some(rel) = blob[start..].find(&needle) {
        let after_start = start + rel + needle.len();
        let after = &blob[after_start..];
        let rest = if let Some(r) = after.strip_prefix("?.") {
            r
        } else if let Some(r) = after.strip_prefix('.') {
            r
        } else {
            start = after_start + 1;
            if start >= blob.len() {
                break;
            }
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && !keys.iter().any(|k| k == &name) {
            keys.push(name);
        }
        start = after_start + 1;
        if start >= blob.len() {
            break;
        }
    }
    keys
}

fn object_schema_from_keys(keys: &[String]) -> Option<Value> {
    if keys.is_empty() {
        return None;
    }
    let mut properties = serde_json::Map::new();
    for key in keys {
        let prop_type = infer_schema_prop_type(key);
        properties.insert(key.clone(), json!({ "type": prop_type }));
    }
    Some(json!({
        "type": "object",
        "properties": properties,
        "required": [],
    }))
}

fn infer_schema_prop_type(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("is")
        || lower.starts_with("has")
        || lower.ends_with("enabled")
        || lower.ends_with("active")
        || lower == "consent"
        || lower == "popup"
        || lower == "subscribed"
        || lower == "rememberme"
    {
        return "boolean";
    }
    if (lower.ends_with("id") && lower != "id")
        || lower.contains("uuid")
        || lower.ends_with("guid")
    {
        return "string";
    }
    if lower == "id"
        || lower.ends_with("count")
        || lower.ends_with("size")
        || lower.ends_with("page")
        // crmNumber / accountNumber / phoneNumber are identifiers, not integers
        || (lower.ends_with("number")
            && !lower.contains("phone")
            && !lower.contains("account")
            && !lower.contains("crm")
            && !lower.contains("ref"))
        || lower == "sequence"
        || lower == "priority"
        || lower.ends_with("bytes")
    {
        return "integer";
    }
    if lower.contains("amount")
        || lower.contains("rate")
        || lower.contains("price")
        || lower.contains("fee")
        || lower.contains("balance")
    {
        return "number";
    }
    "string"
}

/// Upgrade weak `"string"` (or missing) property types using name-based inference.
/// Keeps explicit non-string types, `format`, and `enum` as provided by the caller.
fn normalize_request_schema(schema: Value) -> Value {
    let mut schema = schema;
    let Some(props) = schema.get_mut("properties").and_then(|v| v.as_object_mut()) else {
        return schema;
    };
    for (name, prop) in props.iter_mut() {
        let Some(prop_obj) = prop.as_object_mut() else {
            continue;
        };
        let current = prop_obj
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("string");
        if current != "string" {
            continue;
        }
        if prop_obj.get("format").is_some() || prop_obj.get("enum").is_some() {
            continue;
        }
        let inferred = infer_schema_prop_type(name);
        if inferred != "string" || !prop_obj.contains_key("type") {
            prop_obj.insert("type".into(), json!(inferred));
        }
    }
    schema
}

fn normalize_workflow_request_schemas(wf: &mut WorkflowDoc) {
    for node in &mut wf.nodes {
        if node.node_type != "apiEndpoint" {
            continue;
        }
        let Some(obj) = node.parameters.as_object_mut() else {
            continue;
        };
        for key in ["requestQuerySchema", "requestBodySchema"] {
            if let Some(schema) = obj.get(key).cloned().filter(|v| v.is_object()) {
                obj.insert(key.into(), normalize_request_schema(schema));
            }
        }
    }
}

/// Build one middle node + edge for an API endpoint seed (any runtime-ready type).
fn build_endpoint_step_node(
    step: &Value,
    index: usize,
    prev_id: &str,
    x: f64,
    y: f64,
) -> Result<(botflow_workflow_model::WorkflowNode, botflow_workflow_model::WorkflowEdge)> {
    let raw_type = step
        .get("type")
        .or_else(|| step.get("nodeType"))
        .or_else(|| step.get("node_type"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if raw_type.is_empty() {
        return Err(anyhow!(
            "steps[{index}].type is required — use list_node_types for available types"
        ));
    }
    let node_type = normalize_endpoint_step_type(raw_type);
    if !botflow_nodes_core::is_runtime_ready(&node_type)
        && !matches!(node_type.as_str(), "apiEndpoint" | "apiRespond")
    {
        return Err(anyhow!(
            "steps[{index}].type '{node_type}' is not runtime-ready; call list_node_types for allowed types"
        ));
    }
    let display = step
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_step_display_name(&node_type));

    let mut parameters = step
        .get("parameters")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !parameters.is_object() {
        parameters = json!({});
    }
    // Promote any top-level shorthand fields onto parameters (except structural keys).
    if let Some(obj) = parameters.as_object_mut() {
        if let Some(step_obj) = step.as_object() {
            for (key, v) in step_obj {
                if matches!(
                    key.as_str(),
                    "type"
                        | "nodeType"
                        | "node_type"
                        | "name"
                        | "id"
                        | "parameters"
                        | "steps"
                        | "nodes"
                ) {
                    continue;
                }
                obj.entry(key.clone()).or_insert_with(|| v.clone());
            }
        }
        apply_step_parameter_defaults(&node_type, obj);
    }

    let id = step
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("n_{}", &uuid::Uuid::new_v4().to_string()[..8]));

    let node = botflow_workflow_model::WorkflowNode {
        id: id.clone(),
        node_type,
        name: display,
        position: botflow_workflow_model::Position { x, y },
        parameters,
        settings: None,
    };
    let edge = botflow_workflow_model::WorkflowEdge {
        id: format!("e_{}", &uuid::Uuid::new_v4().to_string()[..8]),
        source: prev_id.to_string(),
        target: id,
        source_handle: None,
        target_handle: None,
    };
    Ok((node, edge))
}

fn normalize_endpoint_step_type(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sql" | "mssql" | "microsoftsql" | "microsoft_sql" => "mssql".into(),
        "mssqlstoredproc" | "storedproc" | "stored_proc" => "mssqlStoredProc".into(),
        "accessfilter" | "access_filter" => "accessFilter".into(),
        "popiascrub" | "popia_scrub" | "popia" => "popiaScrub".into(),
        "dynamics" | "dataverse" | "crm" | "dynamics365" => "dynamics".into(),
        "postgres" | "postgresql" | "pg" => "postgres".into(),
        "http" | "httprequest" | "http_request" => "httpRequest".into(),
        "email" | "sendemail" | "send_email" => "sendEmail".into(),
        "graph" | "microsoftgraph" | "msgraph" => "microsoftGraph".into(),
        other => {
            // Preserve camelCase from callers; only rewrite known aliases above.
            if raw.chars().any(|c| c.is_ascii_uppercase()) {
                raw.trim().to_string()
            } else {
                other.to_string()
            }
        }
    }
}

fn default_step_display_name(node_type: &str) -> String {
    match node_type {
        "accessFilter" => "Access Filter".into(),
        "popiaScrub" => "POPIA Scrub".into(),
        "mssqlStoredProc" => "MSSQL Stored Procedure".into(),
        "mssql" => "MSSQL".into(),
        "postgres" => "Postgres".into(),
        "dynamics" => "Dataverse".into(),
        "httpRequest" => "HTTP Request".into(),
        "sendEmail" => "Send Email".into(),
        "microsoftGraph" => "Microsoft Graph".into(),
        "outlook" => "Outlook".into(),
        "set" | "editFields" => "Set".into(),
        "if" => "IF".into(),
        "code" => "Code".into(),
        other => other.to_string(),
    }
}

fn apply_step_parameter_defaults(node_type: &str, params: &mut serde_json::Map<String, Value>) {
    match node_type {
        "accessFilter" => {
            if !params.contains_key("mode") {
                params.insert("mode".into(), json!("principalBranches"));
            }
        }
        "mssqlStoredProc" => {
            if !params.contains_key("procedure") {
                params.insert("procedure".into(), json!("ai.ListBranchesForEmail"));
            }
            if !params.contains_key("parameters") {
                params.insert("parameters".into(), json!({}));
            }
            if !params.contains_key("tableParameters") {
                params.insert("tableParameters".into(), json!({}));
            }
        }
        "popiaScrub" => {
            if !params.contains_key("deniedSubstrings") {
                params.insert("deniedSubstrings".into(), json!([]));
            }
            if !params.contains_key("allowedKeys") {
                params.insert("allowedKeys".into(), json!([]));
            }
        }
        "mssql" | "postgres" => {
            if !params.contains_key("query") {
                params.insert(
                    "query".into(),
                    json!("SELECT 1 AS placeholder -- replace with real SQL"),
                );
            }
        }
        "dynamics" => {
            if !params.contains_key("operation") {
                params.insert("operation".into(), json!("GET"));
            }
            if !params.contains_key("getQuery") && !params.contains_key("query") {
                params.insert(
                    "getQuery".into(),
                    json!("$top=5 -- replace with OData / FetchXML"),
                );
            }
        }
        "httpRequest" => {
            if !params.contains_key("method") {
                params.insert("method".into(), json!("GET"));
            }
            if !params.contains_key("url") {
                params.insert("url".into(), json!("https://example.com"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod schema_normalize_tests {
    use super::*;

    #[test]
    fn upgrades_weak_string_types_by_name() {
        let raw = json!({
            "type": "object",
            "properties": {
                "isActive": { "type": "string" },
                "sequence": { "type": "string" },
                "company": { "type": "string" },
                "amount": { "type": "string" },
                "userId": { "type": "string", "format": "uuid" },
                "status": { "type": "string", "enum": ["a", "b"] },
                "priority": { "type": "number" }
            },
            "required": []
        });
        let normalized = normalize_request_schema(raw);
        let props = normalized.get("properties").unwrap();
        assert_eq!(props["isActive"]["type"], "boolean");
        assert_eq!(props["sequence"]["type"], "integer");
        assert_eq!(props["company"]["type"], "string");
        assert_eq!(props["amount"]["type"], "number");
        assert_eq!(props["userId"]["type"], "string");
        assert_eq!(props["userId"]["format"], "uuid");
        assert_eq!(props["status"]["type"], "string");
        assert_eq!(props["priority"]["type"], "number");
    }

    #[test]
    fn fills_missing_type_from_name() {
        let raw = json!({
            "type": "object",
            "properties": {
                "isActive": {},
                "sequence": {}
            }
        });
        let normalized = normalize_request_schema(raw);
        let props = normalized.get("properties").unwrap();
        assert_eq!(props["isActive"]["type"], "boolean");
        assert_eq!(props["sequence"]["type"], "integer");
    }
}
