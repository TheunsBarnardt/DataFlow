//! Process-local TTL cache for decrypted credentials and workflow docs.

use botflow_workflow_model::WorkflowDoc;
use moka::future::Cache;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct RuntimeCache {
    credentials: Cache<String, Arc<Value>>,
    workflows: Cache<String, Arc<WorkflowDoc>>,
}

impl RuntimeCache {
    pub fn new() -> Self {
        Self {
            credentials: Cache::builder()
                .max_capacity(512)
                .time_to_live(Duration::from_secs(180))
                .build(),
            workflows: Cache::builder()
                .max_capacity(256)
                .time_to_live(Duration::from_secs(60))
                .build(),
        }
    }

    pub async fn get_credential(&self, id: &str) -> Option<Arc<Value>> {
        self.credentials.get(id).await
    }

    pub async fn put_credential(&self, id: &str, data: Value) {
        self.credentials
            .insert(id.to_string(), Arc::new(data))
            .await;
    }

    pub async fn invalidate_credential(&self, id: &str) {
        self.credentials.invalidate(id).await;
    }

    pub async fn get_workflow(&self, id: &str) -> Option<Arc<WorkflowDoc>> {
        self.workflows.get(id).await
    }

    pub async fn put_workflow(&self, wf: WorkflowDoc) {
        let Some(id) = wf.id.clone() else {
            return;
        };
        self.workflows.insert(id, Arc::new(wf)).await;
    }

    pub async fn invalidate_workflow(&self, id: &str) {
        self.workflows.invalidate(id).await;
    }
}

impl Default for RuntimeCache {
    fn default() -> Self {
        Self::new()
    }
}
