mod agent;
mod cli_sidecar;
mod context;
mod mcp;
mod readiness;
mod schedule_poller;

pub use agent::AgentChatMode;
pub use readiness::{assess_workflow_readiness, WorkflowReadiness};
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
use tokio::sync::RwLock;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub registry: Arc<NodeRegistry>,
    pub events: EventBus,
    pub scheduler: Arc<Scheduler>,
    pub secrets: SecretBox,
    pub active_runs: Arc<RwLock<HashMap<String, RunHandle>>>,
}

impl AppState {
    pub fn new(db: Db, registry: NodeRegistry, secrets: SecretBox, limits: RuntimeLimits) -> Self {
        let registry = Arc::new(registry);
        let events = EventBus::default();
        let scheduler = Arc::new(Scheduler::new(registry.clone(), events.clone(), limits));
        Self {
            db,
            registry,
            events,
            scheduler,
            secrets,
            active_runs: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn list_workflows(&self) -> Result<Vec<WorkflowDoc>> {
        storage::list_workflows(&self.db).await
    }

    pub async fn get_workflow(&self, id: &str) -> Result<Option<WorkflowDoc>> {
        storage::get_workflow(&self.db, id).await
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

    pub async fn update_workflow(&self, id: &str, wf: WorkflowDoc) -> Result<Option<WorkflowDoc>> {
        self.update_workflow_as(id, wf, "system", "system").await
    }

    pub async fn update_workflow_as(
        &self,
        id: &str,
        wf: WorkflowDoc,
        actor_id: &str,
        actor: &str,
    ) -> Result<Option<WorkflowDoc>> {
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
        if let Some(ref wf) = saved {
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
        let has_schedule = saved.nodes.iter().any(|n| n.node_type == "schedule");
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
            let _ = storage::delete_runs(&self.db, Some(id)).await;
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
        let wf = storage::get_workflow(&self.db, id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let credentials = self.resolve_credentials_for_nodes(&wf.nodes).await;
        let handle = self
            .scheduler
            .execute_with_credentials(wf, input, credentials)
            .await
            .map_err(|e| anyhow!(e))?;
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
        tokio::spawn(async move {
            finished.notified().await;
            let final_run = run_arc.lock().await.clone();
            let redacted = RunDoc {
                output: final_run.output.as_ref().map(redact_value),
                ..final_run
            };
            let _ = storage::update_run(&db, &redacted).await;
            active.write().await.remove(&run_id);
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
        let wf = storage::get_workflow(&self.db, id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        let credentials = self.resolve_credentials_for_nodes(&wf.nodes).await;
        let handle = self
            .scheduler
            .execute_with_credentials(wf, input, credentials)
            .await
            .map_err(|e| anyhow!(e))?;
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
            match storage::get_credential(&self.db, &id).await {
                Ok(Some(c)) => {
                    let data = decrypt_credential_data(&self.secrets, &c.data);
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

        let wf = storage::get_workflow(&self.db, workflow_id)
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
        let credentials = self.resolve_credentials_for_nodes(std::slice::from_ref(&node)).await;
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
        if let Some(h) = self.active_runs.read().await.get(id) {
            h.request_cancel();
            return Ok(true);
        }
        Ok(false)
    }

    pub async fn get_run(&self, id: &str) -> Result<Option<RunDoc>> {
        if let Some(h) = self.active_runs.read().await.get(id) {
            return Ok(Some(h.run.lock().await.clone()));
        }
        storage::get_run(&self.db, id).await
    }

    pub async fn list_runs(&self, workflow_id: Option<&str>) -> Result<Vec<RunDoc>> {
        storage::list_runs(&self.db, workflow_id, 100).await
    }

    /// Broader run fetch for Insights (current + previous period).
    pub async fn list_runs_for_insights(&self) -> Result<Vec<RunDoc>> {
        storage::list_runs(&self.db, None, 5_000).await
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
