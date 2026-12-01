//! RabbitMQ job queue (AMQP client in-process; broker is a deploy dependency).
//!
//! Publishers open a short-lived connection per publish so `AppState` stays `Send`
//! under `tokio::spawn`. The worker holds a long-lived consumer separately.

use anyhow::{anyhow, Context, Result};
use futures::StreamExt;
use lapin::{
    options::{
        BasicAckOptions, BasicConsumeOptions, BasicNackOptions, BasicPublishOptions,
        QueueDeclareOptions,
    },
    types::FieldTable,
    BasicProperties, Channel, Connection, ConnectionProperties, Consumer,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tracing::{info, warn};

pub const JOBS_QUEUE: &str = "botflow.jobs";
pub const MAX_JOB_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobMessage {
    pub workflow_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub attempts: u32,
}

fn connection_props() -> ConnectionProperties {
    ConnectionProperties::default()
        .with_executor(tokio_executor_trait::Tokio::current())
        .with_reactor(async_reactor_trait::AsyncIo)
}

async fn open_channel(url: &str) -> Result<(Connection, Channel)> {
    let conn = Connection::connect(url, connection_props())
        .await
        .with_context(|| format!("RabbitMQ connect failed ({url})"))?;
    let channel = conn.create_channel().await.context("create AMQP channel")?;
    channel
        .queue_declare(
            JOBS_QUEUE,
            QueueDeclareOptions {
                durable: true,
                ..QueueDeclareOptions::default()
            },
            FieldTable::default(),
        )
        .await
        .context("declare botflow.jobs")?;
    Ok((conn, channel))
}

/// Publisher handle (URL only — connects per publish).
#[derive(Clone)]
pub struct RabbitMq {
    url: String,
}

impl RabbitMq {
    pub async fn connect(url: &str) -> Result<Self> {
        // Verify connectivity and declare queue once at startup.
        let (_conn, _ch) = open_channel(url).await?;
        info!(queue = JOBS_QUEUE, "RabbitMQ job queue ready");
        Ok(Self {
            url: url.to_string(),
        })
    }

    pub async fn from_env() -> Result<Option<Self>> {
        let Some(url) = std::env::var("RABBITMQ_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        Ok(Some(Self::connect(&url).await?))
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn publish_job(&self, job: &JobMessage) -> Result<String> {
        let (_conn, channel) = open_channel(&self.url).await?;
        let payload = serde_json::to_vec(job)?;
        channel
            .basic_publish(
                "",
                JOBS_QUEUE,
                BasicPublishOptions::default(),
                &payload,
                BasicProperties::default()
                    .with_delivery_mode(2)
                    .with_content_type("application/json".into()),
            )
            .await
            .context("publish job")?
            .await
            .context("publish confirm")?;
        Ok(uuid::Uuid::new_v4().to_string())
    }

    pub async fn consumer_channel(&self) -> Result<(Connection, Channel, Consumer)> {
        let (conn, channel) = open_channel(&self.url).await?;
        let consumer = channel
            .basic_consume(
                JOBS_QUEUE,
                "botflow-setup",
                BasicConsumeOptions {
                    no_ack: false,
                    ..BasicConsumeOptions::default()
                },
                FieldTable::default(),
            )
            .await
            .context("basic_consume botflow.jobs")?;
        Ok((conn, channel, consumer))
    }
}

/// Long-lived worker consumer.
pub struct RabbitMqConsumer {
    channel: Channel,
    #[allow(dead_code)]
    conn: Connection,
    consumer: Consumer,
}

impl RabbitMqConsumer {
    pub async fn connect(url: &str, worker_id: &str) -> Result<Self> {
        let (conn, channel) = open_channel(url).await?;
        let consumer = channel
            .basic_consume(
                JOBS_QUEUE,
                worker_id,
                BasicConsumeOptions {
                    no_ack: false,
                    ..BasicConsumeOptions::default()
                },
                FieldTable::default(),
            )
            .await
            .context("basic_consume botflow.jobs")?;
        info!(%worker_id, "RabbitMQ worker consuming {}", JOBS_QUEUE);
        Ok(Self {
            channel,
            conn,
            consumer,
        })
    }

    pub async fn ack(&self, delivery_tag: u64) -> Result<()> {
        self.channel
            .basic_ack(delivery_tag, BasicAckOptions::default())
            .await
            .context("basic_ack")?;
        Ok(())
    }

    pub async fn nack_requeue(&self, delivery_tag: u64, requeue: bool) -> Result<()> {
        self.channel
            .basic_nack(
                delivery_tag,
                BasicNackOptions {
                    requeue,
                    ..BasicNackOptions::default()
                },
            )
            .await
            .context("basic_nack")?;
        Ok(())
    }
}

/// Consume jobs until the process exits. Invokes `handler`; on Ok → ack, on Err → requeue with attempts.
pub async fn run_worker_loop<F, Fut>(
    url: String,
    worker_id: String,
    publish: Arc<RabbitMq>,
    mut handler: F,
) -> Result<()>
where
    F: FnMut(JobMessage) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let mut consumer = RabbitMqConsumer::connect(&url, &worker_id).await?;
    while let Some(delivery) = consumer.consumer.next().await {
        let delivery = match delivery {
            Ok(d) => d,
            Err(e) => {
                warn!(error = %e, "consumer error");
                continue;
            }
        };
        let job: JobMessage = match serde_json::from_slice(&delivery.data) {
            Ok(j) => j,
            Err(e) => {
                warn!(error = %e, "invalid job payload; discarding");
                let _ = consumer.ack(delivery.delivery_tag).await;
                continue;
            }
        };
        if job.attempts >= MAX_JOB_ATTEMPTS {
            warn!(
                workflow_id = %job.workflow_id,
                attempts = job.attempts,
                "job exceeded max attempts; discarding"
            );
            let _ = consumer.ack(delivery.delivery_tag).await;
            continue;
        }
        match handler(job.clone()).await {
            Ok(()) => {
                if let Err(e) = consumer.ack(delivery.delivery_tag).await {
                    warn!(error = %e, "ack failed after successful run");
                }
            }
            Err(e) => {
                warn!(
                    workflow_id = %job.workflow_id,
                    error = %e,
                    attempts = job.attempts,
                    "job failed; requeue"
                );
                let mut retry = job;
                retry.attempts = retry.attempts.saturating_add(1);
                if retry.attempts >= MAX_JOB_ATTEMPTS {
                    let _ = consumer.ack(delivery.delivery_tag).await;
                } else if let Err(pub_err) = publish.publish_job(&retry).await {
                    warn!(error = %pub_err, "requeue publish failed; nack original");
                    let _ = consumer.nack_requeue(delivery.delivery_tag, true).await;
                } else {
                    let _ = consumer.ack(delivery.delivery_tag).await;
                }
            }
        }
    }
    Err(anyhow!("RabbitMQ consumer ended"))
}
