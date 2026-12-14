//! Production async RabbitMQ (`lapin = "2"` + `tokio` + `futures-util`) engine for
//! `gateway-server`:
//! - Durable AMQP topology (`agent.events`, `agent.dlx`, `q.dead_letter`, and 5 business queues)
//! - Auto-reconnecting multi-threaded Tokio worker runtime on a dedicated OS thread
//! - 3-phase Transactional Outbox Relay (`infra.outbox_events` -> `agent.events` with publisher confirms)
//! - 5 idempotent async queue consumers (`q.resource.cleanup`, `q.knowledge.ingest`,
//!   `q.chat.compliance`, `q.memory.extract`, `q.mail.send`)

mod consumers;
mod ingest;

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use lapin::options::{
    BasicAckOptions, BasicConsumeOptions, BasicNackOptions, BasicPublishOptions, BasicQosOptions,
    ConfirmSelectOptions, ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions,
};
use lapin::types::{AMQPValue, FieldTable, ShortString};
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties, ExchangeKind};
use serde::{Deserialize, Serialize};

use crate::config::GatewayConfig;
use crate::infra::milvus_v2::MilvusV2Client;
use crate::infra::minio_s3::MinioS3Client;
use crate::infra::pg_outbox::PgOutboxStore;
use crate::infra::redis_pool::{RedisCache, RedisPool};
use crate::pg::PgClient;

use self::consumers::{
    handle_chat_compliance, handle_mail_send, handle_memory_extract, handle_resource_cleanup,
};
use self::ingest::handle_knowledge_ingest;

// ============================================================================
// Queue & Vector Constants
// ============================================================================

pub const EXCHANGE_EVENTS: &str = "agent.events";
pub const EXCHANGE_DLX: &str = "agent.dlx";
pub const QUEUE_DEAD_LETTER: &str = "q.dead_letter";
pub const QUEUE_RESOURCE_CLEANUP: &str = "q.resource.cleanup";
pub const QUEUE_KNOWLEDGE_INGEST: &str = "q.knowledge.ingest";
pub const QUEUE_CHAT_COMPLIANCE: &str = "q.chat.compliance";
pub const QUEUE_MEMORY_EXTRACT: &str = "q.memory.extract";
pub const QUEUE_MAIL_SEND: &str = "q.mail.send";
pub const DEFAULT_MILVUS_KB_COLLECTION: &str = "kb_chunks_v1";
pub const DEFAULT_EMBEDDING_DIM: usize = 256;

const ALL_BUSINESS_QUEUES: [&str; 5] = [
    QUEUE_RESOURCE_CLEANUP,
    QUEUE_KNOWLEDGE_INGEST,
    QUEUE_CHAT_COMPLIANCE,
    QUEUE_MEMORY_EXTRACT,
    QUEUE_MAIL_SEND,
];

const RECONNECT_BACKOFF_SECS: u64 = 5;
const OUTBOX_POLL_INTERVAL_MS: u64 = 500;
const OUTBOX_BATCH_SIZE: usize = 32;
const OUTBOX_LEASE_SECS: i64 = 60;
const OUTBOX_MAX_ATTEMPTS: i32 = 8;
const CONSUMER_PREFETCH_COUNT: u16 = 4;

// ============================================================================
// Typed Queue Payloads
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResourceCleanupPayload {
    pub event_key: String,
    pub bucket: Option<String>,
    pub object_keys: Vec<String>,
    pub milvus_collection: Option<String>,
    pub doc_id: Option<String>,
    pub kb_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnowledgeIngestPayload {
    pub event_key: String,
    pub user_id: i64,
    pub kb_id: String,
    pub doc_id: String,
    pub bucket: String,
    pub object_key: String,
    pub file_name: String,
    pub mime_type: String,
    pub embedding_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComplianceCheckPayload {
    pub event_key: String,
    pub user_id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub channel: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryExtractPayload {
    pub event_key: String,
    pub user_id: String,
    pub conversation_id: String,
    pub user_text: String,
    pub assistant_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MailSendPayload {
    pub event_key: String,
    pub email: String,
    pub code: String,
}

// ============================================================================
// Worker Dependencies & Runtime Entrypoint
// ============================================================================

#[derive(Clone)]
pub struct WorkerDeps {
    pub config: GatewayConfig,
    pub pg: PgClient,
    pub outbox: PgOutboxStore,
    pub redis_pool: Option<RedisPool>,
    pub redis_cache: Arc<RedisCache>,
    pub minio: Option<MinioS3Client>,
    pub milvus: Option<MilvusV2Client>,
}

/// Spawn the background RabbitMQ outbox relay and 5 queue consumers on a dedicated
/// `"rabbitmq-workers"` OS thread backed by a 2-thread Tokio runtime.
///
/// Connection errors never panic or abort gateway startup; the loop retries every 5s.
pub fn spawn_rabbitmq_workers(amqp_url: String, deps: WorkerDeps) {
    let builder = std::thread::Builder::new().name("rabbitmq-workers".to_string());
    let spawn_res = builder.spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rabbitmq-tokio")
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                eprintln!("[rabbitmq-workers] failed to build tokio runtime: {err}");
                return;
            }
        };
        rt.block_on(run_reconnect_loop(amqp_url, deps));
    });

    if let Err(err) = spawn_res {
        eprintln!("[rabbitmq-workers] failed to spawn background thread: {err}");
    }
}

async fn run_reconnect_loop(amqp_url: String, deps: WorkerDeps) {
    loop {
        match Connection::connect(&amqp_url, ConnectionProperties::default()).await {
            Ok(conn) => {
                eprintln!("[rabbitmq-workers] connected to RabbitMQ broker");
                if let Err(err) = run_connected_session(conn, deps.clone()).await {
                    eprintln!(
                        "[rabbitmq-workers] session ended with error: {err}; reconnecting in {RECONNECT_BACKOFF_SECS}s"
                    );
                } else {
                    eprintln!(
                        "[rabbitmq-workers] session closed; reconnecting in {RECONNECT_BACKOFF_SECS}s"
                    );
                }
            }
            Err(err) => {
                eprintln!(
                    "[rabbitmq-workers] connect failed: {err}; retrying in {RECONNECT_BACKOFF_SECS}s"
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(RECONNECT_BACKOFF_SECS)).await;
    }
}

async fn declare_topology(channel: &Channel) -> Result<(), String> {
    let durable_exchange = ExchangeDeclareOptions {
        durable: true,
        ..Default::default()
    };
    channel
        .exchange_declare(
            EXCHANGE_EVENTS,
            ExchangeKind::Direct,
            durable_exchange,
            FieldTable::default(),
        )
        .await
        .map_err(|e| format!("declare exchange {EXCHANGE_EVENTS} failed: {e}"))?;

    channel
        .exchange_declare(
            EXCHANGE_DLX,
            ExchangeKind::Direct,
            durable_exchange,
            FieldTable::default(),
        )
        .await
        .map_err(|e| format!("declare exchange {EXCHANGE_DLX} failed: {e}"))?;

    let durable_queue = QueueDeclareOptions {
        durable: true,
        ..Default::default()
    };
    channel
        .queue_declare(QUEUE_DEAD_LETTER, durable_queue, FieldTable::default())
        .await
        .map_err(|e| format!("declare queue {QUEUE_DEAD_LETTER} failed: {e}"))?;

    channel
        .queue_bind(
            QUEUE_DEAD_LETTER,
            EXCHANGE_DLX,
            QUEUE_DEAD_LETTER,
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await
        .map_err(|e| format!("bind {QUEUE_DEAD_LETTER} to {EXCHANGE_DLX} failed: {e}"))?;

    for queue in ALL_BUSINESS_QUEUES {
        let mut args = FieldTable::default();
        args.insert(
            ShortString::from("x-dead-letter-exchange"),
            AMQPValue::LongString(EXCHANGE_DLX.into()),
        );

        channel
            .queue_declare(queue, durable_queue, args)
            .await
            .map_err(|e| format!("declare queue {queue} failed: {e}"))?;

        channel
            .queue_bind(
                queue,
                EXCHANGE_EVENTS,
                queue,
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .map_err(|e| format!("bind {queue} to {EXCHANGE_EVENTS} failed: {e}"))?;

        channel
            .queue_bind(
                QUEUE_DEAD_LETTER,
                EXCHANGE_DLX,
                queue,
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .map_err(|e| format!("bind {QUEUE_DEAD_LETTER} for {queue} failed: {e}"))?;
    }

    Ok(())
}

async fn run_connected_session(conn: Connection, deps: WorkerDeps) -> Result<(), String> {
    let setup_channel = conn
        .create_channel()
        .await
        .map_err(|e| format!("create setup channel failed: {e}"))?;
    declare_topology(&setup_channel).await?;
    let _ = setup_channel.close(200, "topology declared").await;

    let relay_channel = conn
        .create_channel()
        .await
        .map_err(|e| format!("create relay channel failed: {e}"))?;
    relay_channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .map_err(|e| format!("enable publisher confirms failed: {e}"))?;

    let cleanup_ch = create_consumer_channel(&conn).await?;
    let ingest_ch = create_consumer_channel(&conn).await?;
    let compliance_ch = create_consumer_channel(&conn).await?;
    let memory_ch = create_consumer_channel(&conn).await?;
    let mail_ch = create_consumer_channel(&conn).await?;

    let mut relay_handle = tokio::spawn(run_outbox_relay(relay_channel, deps.outbox.clone()));
    let mut cleanup_handle = tokio::spawn(run_queue_consumer(
        cleanup_ch,
        QUEUE_RESOURCE_CLEANUP,
        deps.clone(),
        handle_resource_cleanup,
    ));
    let mut ingest_handle = tokio::spawn(run_queue_consumer(
        ingest_ch,
        QUEUE_KNOWLEDGE_INGEST,
        deps.clone(),
        handle_knowledge_ingest,
    ));
    let mut compliance_handle = tokio::spawn(run_queue_consumer(
        compliance_ch,
        QUEUE_CHAT_COMPLIANCE,
        deps.clone(),
        handle_chat_compliance,
    ));
    let mut memory_handle = tokio::spawn(run_queue_consumer(
        memory_ch,
        QUEUE_MEMORY_EXTRACT,
        deps.clone(),
        handle_memory_extract,
    ));
    let mut mail_handle = tokio::spawn(run_queue_consumer(
        mail_ch,
        QUEUE_MAIL_SEND,
        deps,
        handle_mail_send,
    ));

    let reason = tokio::select! {
        res = &mut relay_handle => format_task_exit("outbox_relay", res),
        res = &mut cleanup_handle => format_task_exit(QUEUE_RESOURCE_CLEANUP, res),
        res = &mut ingest_handle => format_task_exit(QUEUE_KNOWLEDGE_INGEST, res),
        res = &mut compliance_handle => format_task_exit(QUEUE_CHAT_COMPLIANCE, res),
        res = &mut memory_handle => format_task_exit(QUEUE_MEMORY_EXTRACT, res),
        res = &mut mail_handle => format_task_exit(QUEUE_MAIL_SEND, res),
    };

    relay_handle.abort();
    cleanup_handle.abort();
    ingest_handle.abort();
    compliance_handle.abort();
    memory_handle.abort();
    mail_handle.abort();

    Err(reason)
}

async fn create_consumer_channel(conn: &Connection) -> Result<Channel, String> {
    let channel = conn
        .create_channel()
        .await
        .map_err(|e| format!("create consumer channel failed: {e}"))?;
    channel
        .basic_qos(CONSUMER_PREFETCH_COUNT, BasicQosOptions::default())
        .await
        .map_err(|e| format!("set basic_qos({CONSUMER_PREFETCH_COUNT}) failed: {e}"))?;
    Ok(channel)
}

fn format_task_exit(
    name: &str,
    res: Result<Result<(), String>, tokio::task::JoinError>,
) -> String {
    match res {
        Ok(Ok(())) => format!("{name} exited unexpectedly"),
        Ok(Err(e)) => format!("{name} error: {e}"),
        Err(e) => format!("{name} panicked/aborted: {e}"),
    }
}

// ============================================================================
// Transactional Outbox Relay Task
// ============================================================================

async fn run_outbox_relay(channel: Channel, outbox: PgOutboxStore) -> Result<(), String> {
    let poll_interval = Duration::from_millis(OUTBOX_POLL_INTERVAL_MS);

    loop {
        let outbox_claim = outbox.clone();
        let claimed = tokio::task::spawn_blocking(move || {
            outbox_claim.claim_batch(OUTBOX_BATCH_SIZE, OUTBOX_LEASE_SECS)
        })
        .await
        .map_err(|e| format!("outbox claim_batch join error: {e}"))?;

        let rows = match claimed {
            Ok(rows) => rows,
            Err(err) => {
                eprintln!("[rabbitmq-workers] outbox claim_batch failed: {err}");
                tokio::time::sleep(poll_interval).await;
                continue;
            }
        };

        if rows.is_empty() {
            tokio::time::sleep(poll_interval).await;
            continue;
        }

        let mut published_ids: Vec<String> = Vec::with_capacity(rows.len());
        let mut rejected_rows: Vec<(String, String)> = Vec::new();
        let mut release_ids: Vec<String> = Vec::new();
        let mut connection_err: Option<String> = None;

        for (idx, row) in rows.iter().enumerate() {
            let props = BasicProperties::default()
                .with_delivery_mode(2)
                .with_content_type("application/json".into());

            let publish_confirm = match channel
                .basic_publish(
                    EXCHANGE_EVENTS,
                    &row.routing_key,
                    BasicPublishOptions::default(),
                    row.payload_json.as_bytes(),
                    props,
                )
                .await
            {
                Ok(confirm) => confirm,
                Err(err) => {
                    release_ids.extend(rows[idx..].iter().map(|r| r.id.clone()));
                    connection_err = Some(format!("basic_publish failed: {err}"));
                    break;
                }
            };

            match publish_confirm.await {
                Ok(confirmation) => {
                    if confirmation.is_nack() {
                        rejected_rows.push((
                            row.id.clone(),
                            format!("broker nacked routing_key={}", row.routing_key),
                        ));
                    } else {
                        published_ids.push(row.id.clone());
                    }
                }
                Err(err) => {
                    release_ids.extend(rows[idx..].iter().map(|r| r.id.clone()));
                    connection_err = Some(format!("publisher confirm failed: {err}"));
                    break;
                }
            }
        }

        let outbox_writeback = outbox.clone();
        let writeback_res = tokio::task::spawn_blocking(move || {
            if !published_ids.is_empty() {
                if let Err(err) = outbox_writeback.mark_published(&published_ids) {
                    eprintln!("[rabbitmq-workers] outbox mark_published failed: {err}");
                }
            }
            for (id, err_msg) in rejected_rows {
                if let Err(err) =
                    outbox_writeback.mark_retry_or_failed(&id, OUTBOX_MAX_ATTEMPTS, &err_msg)
                {
                    eprintln!("[rabbitmq-workers] outbox mark_retry_or_failed({id}) failed: {err}");
                }
            }
            if !release_ids.is_empty() {
                if let Err(err) = outbox_writeback.release_leases(&release_ids) {
                    eprintln!("[rabbitmq-workers] outbox release_leases failed: {err}");
                }
            }
        })
        .await;

        if let Err(err) = writeback_res {
            eprintln!("[rabbitmq-workers] outbox writeback join error: {err}");
        }

        if let Some(err) = connection_err {
            return Err(err);
        }

        if rows.len() < OUTBOX_BATCH_SIZE {
            tokio::time::sleep(poll_interval).await;
        }
    }
}

// ============================================================================
// Generic Consumer Runner
// ============================================================================

async fn run_queue_consumer<F>(
    channel: Channel,
    queue_name: &'static str,
    deps: WorkerDeps,
    handler: F,
) -> Result<(), String>
where
    F: Fn(&WorkerDeps, &[u8]) -> Result<(), String> + Send + Sync + Copy + 'static,
{
    let consumer_tag = format!("gateway-{queue_name}");
    let mut consumer = channel
        .basic_consume(
            queue_name,
            &consumer_tag,
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
        .map_err(|e| format!("basic_consume({queue_name}) failed: {e}"))?;

    while let Some(delivery_res) = consumer.next().await {
        let delivery = delivery_res
            .map_err(|e| format!("consumer stream error on {queue_name}: {e}"))?;
        let payload_bytes = delivery.data.clone();
        let redelivered = delivery.redelivered;
        let deps_cloned = deps.clone();

        let exec_res =
            tokio::task::spawn_blocking(move || handler(&deps_cloned, &payload_bytes)).await;

        match exec_res {
            Ok(Ok(())) => {
                if let Err(err) = delivery.ack(BasicAckOptions::default()).await {
                    return Err(format!("basic_ack({queue_name}) failed: {err}"));
                }
            }
            Ok(Err(err)) => {
                let is_malformed = err.starts_with("malformed payload:");
                let requeue = !is_malformed && !redelivered;
                eprintln!(
                    "[rabbitmq-workers] {queue_name} failed (requeue={requeue}): {err}"
                );
                if let Err(nack_err) = delivery
                    .nack(BasicNackOptions {
                        multiple: false,
                        requeue,
                    })
                    .await
                {
                    return Err(format!("basic_nack({queue_name}) failed: {nack_err}"));
                }
            }
            Err(join_err) => {
                eprintln!("[rabbitmq-workers] {queue_name} worker panicked: {join_err}");
                let _ = delivery
                    .nack(BasicNackOptions {
                        multiple: false,
                        requeue: false,
                    })
                    .await;
            }
        }
    }

    Err(format!("consumer stream closed on {queue_name}"))
}
