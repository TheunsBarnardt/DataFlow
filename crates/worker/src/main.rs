use anyhow::{anyhow, Result};
use botflow_application_services::{run_worker_loop, AppState, JobMessage, RabbitMq};
use botflow_integrations::register_integration_nodes;
use botflow_node_api::NodeRegistry;
use botflow_nodes_core::register_core_nodes;
use botflow_runtime_core::RuntimeLimits;
use botflow_security::SecretBox;
use botflow_storage::Db;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let worker_id = std::env::var("WORKER_ID").unwrap_or_else(|_| Uuid::new_v4().to_string());
    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://127.0.0.1:27017/botflow".into());

    let mq_url = std::env::var("RABBITMQ_URL").map_err(|_| {
        anyhow!("RABBITMQ_URL is required for botflow-worker (deploy dependency, like MONGODB_URI)")
    })?;

    let db = Db::connect(&mongo_uri).await?;
    let mut registry = NodeRegistry::new();
    register_core_nodes(&mut registry);
    register_integration_nodes(&mut registry);
    let allow_dev = std::env::var("BOTFLOW_DEV_DEFAULTS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(cfg!(debug_assertions));
    let credentials_key = std::env::var("CREDENTIALS_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let secrets = match credentials_key.as_deref() {
        Some(k) => SecretBox::from_key_b64(k).unwrap_or_else(|_| SecretBox::from_passphrase(k)),
        None if allow_dev => {
            tracing::warn!(
                "CREDENTIALS_KEY unset; using insecure development default (set BOTFLOW_DEV_DEFAULTS=0 to require it)"
            );
            SecretBox::from_passphrase("botflow-dev-credentials-key")
        }
        None => {
            return Err(anyhow!(
                "CREDENTIALS_KEY is required (or set BOTFLOW_DEV_DEFAULTS=1 for local development)"
            ));
        }
    };
    let mq = Arc::new(RabbitMq::connect(&mq_url).await?);
    let state = AppState::new_with_mq(
        db,
        registry,
        secrets,
        RuntimeLimits::default(),
        Some(mq.clone()),
    );

    info!(%worker_id, "botflow-worker started (RabbitMQ consumer)");

    let state = Arc::new(state);
    let url = mq_url.clone();
    run_worker_loop(url, worker_id, mq, move |job: JobMessage| {
        let state = state.clone();
        async move {
            let run = state
                .run_workflow_and_wait(&job.workflow_id, job.input, Duration::from_secs(3600))
                .await
                .map_err(|e| anyhow!(e))?;
            info!(
                workflow_id = %job.workflow_id,
                run_id = ?run.id,
                "job completed; will ack"
            );
            Ok(())
        }
    })
    .await
    .map_err(|e| {
        warn!(error = %e, "worker loop ended");
        e
    })
}
