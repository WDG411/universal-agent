//! Production async RabbitMQ (`lapin = "2"` + `tokio` + `futures-util`) engine for
//! `gateway-server`:
//! - Durable AMQP topology (`agent.events`, `agent.retry`, `agent.dlx`, `q.dead_letter`,
//!   3 tiered delay retry queues `q.retry.{10s,60s,300s}`, and 5 business queues)
//! - 6 independent supervised Tokio tasks (OutboxRelay + 5 consumers), each with its own
//!   AMQP connection/channel and exponential backoff reconnect
//! - 3-phase Transactional Outbox Relay (`infra.outbox_events` -> `agent.events` with publisher confirms)
//! - 5 idempotent async queue consumers (`q.resource.cleanup`, `q.knowledge.ingest`,
//!   `q.chat.compliance`, `q.memory.extract`, `q.mail.send`) with 3-tier delayed retries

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
pub const EXCHANGE_RETRY: &str = "agent.retry";
pub const EXCHANGE_DLX: &str = "agent.dlx";
pub const QUEUE_DEAD_LETTER: &str = "q.dead_letter";
pub const QUEUE_RETRY_10S: &str = "q.retry.10s";
pub const QUEUE_RETRY_60S: &str = "q.retry.60s";
pub const QUEUE_RETRY_300S: &str = "q.retry.300s";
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

/// `(retry_queue_name, routing_key_prefix, message_ttl_ms)`
const RETRY_TIERS: [(&str, &str, u32); 3] = [
    (QUEUE_RETRY_10S, "retry.10s", 10_000),
    (QUEUE_RETRY_60S, "retry.60s", 60_000),
    (QUEUE_RETRY_300S, "retry.300s", 300_000),
];

const MAX_CONSUMER_RETRIES: u32 = 3;
const RECONNECT_MIN_BACKOFF_SECS: u64 = 2;
const RECONNECT_MAX_BACKOFF_SECS: u64 = 30;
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

/// Probe RabbitMQ AMQP connectivity at startup (fail-fast).
pub async fn probe_rabbitmq(amqp_url: &str) -> Result<(), String> {
    let conn = tokio::time::timeout(
        Duration::from_secs(5),
        Connection::connect(amqp_url, ConnectionProperties::default()),
    )
    .await
    .map_err(|_| "RabbitMQ AMQP connect timed out".to_string())?
    .map_err(|e| format!("RabbitMQ AMQP connect failed: {e}"))?;
    let _ = conn.close(200, "startup_probe").await;
    Ok(())
}

/// Spawn the background RabbitMQ outbox relay and 5 queue consumers directly onto the
/// caller's main `#[tokio::main]` runtime, sharing `shutdown` for graceful draining on SIGTERM.
pub fn spawn_rabbitmq_workers(
    amqp_url: String,
    deps: WorkerDeps,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Vec<tokio::task::JoinHandle<()>> {
    vec![
        tokio::spawn(supervise_outbox_relay(
            amqp_url.clone(),
            deps.outbox.clone(),
            shutdown.clone(),
        )),
        tokio::spawn(supervise_queue_consumer(
            amqp_url.clone(),
            QUEUE_RESOURCE_CLEANUP,
            deps.clone(),
            handle_resource_cleanup,
            shutdown.clone(),
        )),
        tokio::spawn(supervise_queue_consumer(
            amqp_url.clone(),
            QUEUE_KNOWLEDGE_INGEST,
            deps.clone(),
            handle_knowledge_ingest,
            shutdown.clone(),
        )),
        tokio::spawn(supervise_queue_consumer(
            amqp_url.clone(),
            QUEUE_CHAT_COMPLIANCE,
            deps.clone(),
            handle_chat_compliance,
            shutdown.clone(),
        )),
        tokio::spawn(supervise_queue_consumer(
            amqp_url.clone(),
            QUEUE_MEMORY_EXTRACT,
            deps.clone(),
            handle_memory_extract,
            shutdown.clone(),
        )),
        tokio::spawn(supervise_queue_consumer(
            amqp_url,
            QUEUE_MAIL_SEND,
            deps,
            handle_mail_send,
            shutdown,
        )),
    ]
}

// ============================================================================
// Topology Declaration (Events + 3-Tier Delay Retry + DLX)
// ============================================================================

async fn bind_queue(channel: &Channel, queue: &str, exchange: &str, rk: &str) -> Result<(), String> {
    channel
        .queue_bind(queue, exchange, rk, QueueBindOptions::default(), FieldTable::default())
        .await
        .map_err(|e| format!("bind {queue} -> {exchange} ({rk}) failed: {e}"))
}

async fn declare_topology(channel: &Channel) -> Result<(), String> {
    let durable_ex = ExchangeDeclareOptions { durable: true, ..Default::default() };
    for exchange in [EXCHANGE_EVENTS, EXCHANGE_RETRY, EXCHANGE_DLX] {
        channel
            .exchange_declare(exchange, ExchangeKind::Direct, durable_ex, FieldTable::default())
            .await
            .map_err(|e| format!("declare exchange {exchange} failed: {e}"))?;
    }

    let durable_q = QueueDeclareOptions { durable: true, ..Default::default() };
    channel
        .queue_declare(QUEUE_DEAD_LETTER, durable_q, FieldTable::default())
        .await
        .map_err(|e| format!("declare queue {QUEUE_DEAD_LETTER} failed: {e}"))?;
    bind_queue(channel, QUEUE_DEAD_LETTER, EXCHANGE_DLX, QUEUE_DEAD_LETTER).await?;

    for (retry_queue, retry_prefix, ttl_ms) in RETRY_TIERS {
        let mut args = FieldTable::default();
        args.insert(ShortString::from("x-message-ttl"), AMQPValue::LongUInt(ttl_ms));
        args.insert(
            ShortString::from("x-dead-letter-exchange"),
            AMQPValue::LongString(EXCHANGE_EVENTS.into()),
        );
        channel
            .queue_declare(retry_queue, durable_q, args)
            .await
            .map_err(|e| format!("declare queue {retry_queue} failed: {e}"))?;
        bind_queue(channel, retry_queue, EXCHANGE_RETRY, retry_prefix).await?;
    }

    for queue in ALL_BUSINESS_QUEUES {
        let mut args = FieldTable::default();
        args.insert(
            ShortString::from("x-dead-letter-exchange"),
            AMQPValue::LongString(EXCHANGE_DLX.into()),
        );
        channel
            .queue_declare(queue, durable_q, args)
            .await
            .map_err(|e| format!("declare queue {queue} failed: {e}"))?;
        bind_queue(channel, queue, EXCHANGE_EVENTS, queue).await?;
        bind_queue(channel, QUEUE_DEAD_LETTER, EXCHANGE_DLX, queue).await?;

        // Bind per-queue retry routing keys (`retry.{10s,60s,300s}.{queue}`) so expired
        // retry messages dead-letter back into `agent.events` and land exclusively on their
        // originating business queue (and on final nack, route cleanly into `q.dead_letter`).
        for (retry_queue, retry_prefix, _) in RETRY_TIERS {
            let retry_rk = format!("{retry_prefix}.{queue}");
            bind_queue(channel, retry_queue, EXCHANGE_RETRY, &retry_rk).await?;
            bind_queue(channel, queue, EXCHANGE_EVENTS, &retry_rk).await?;
            bind_queue(channel, QUEUE_DEAD_LETTER, EXCHANGE_DLX, &retry_rk).await?;
        }
    }

    Ok(())
}

// ============================================================================
// Independent Task Supervisors
// ============================================================================

async fn supervise_outbox_relay(
    amqp_url: String,
    outbox: PgOutboxStore,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let mut backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
    while !*shutdown.borrow() {
        let connect_res = tokio::select! {
            _ = shutdown.changed() => break,
            res = Connection::connect(&amqp_url, ConnectionProperties::default()) => res,
        };
        match connect_res {
            Ok(conn) => {
                backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
                let res = async {
                    let channel = conn
                        .create_channel()
                        .await
                        .map_err(|e| format!("create relay channel failed: {e}"))?;
                    declare_topology(&channel).await?;
                    channel
                        .confirm_select(ConfirmSelectOptions::default())
                        .await
                        .map_err(|e| format!("enable publisher confirms failed: {e}"))?;
                    eprintln!("[rabbitmq-workers][outbox_relay] connected and active");
                    run_outbox_relay(channel, outbox.clone(), shutdown.clone()).await
                }
                .await;
                if *shutdown.borrow() {
                    let _ = conn.close(200, "shutdown").await;
                    break;
                }
                if let Err(err) = res {
                    eprintln!("[rabbitmq-workers][outbox_relay] ended: {err}; reconnecting in {backoff_secs}s");
                }
            }
            Err(err) => {
                eprintln!("[rabbitmq-workers][outbox_relay] connect failed: {err}; retrying in {backoff_secs}s");
            }
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
        backoff_secs = (backoff_secs * 2).min(RECONNECT_MAX_BACKOFF_SECS);
    }
    eprintln!("[rabbitmq-workers][outbox_relay] stopped cleanly");
}

async fn supervise_queue_consumer<F, Fut>(
    amqp_url: String,
    queue_name: &'static str,
    deps: WorkerDeps,
    handler: F,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) where
    F: Fn(WorkerDeps, Vec<u8>) -> Fut + Send + Sync + Copy + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let mut backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
    while !*shutdown.borrow() {
        let connect_res = tokio::select! {
            _ = shutdown.changed() => break,
            res = Connection::connect(&amqp_url, ConnectionProperties::default()) => res,
        };
        match connect_res {
            Ok(conn) => {
                backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
                let res = async {
                    let channel = conn
                        .create_channel()
                        .await
                        .map_err(|e| format!("create consumer channel failed: {e}"))?;
                    declare_topology(&channel).await?;
                    channel
                        .basic_qos(CONSUMER_PREFETCH_COUNT, BasicQosOptions::default())
                        .await
                        .map_err(|e| format!("set basic_qos({CONSUMER_PREFETCH_COUNT}) failed: {e}"))?;
                    eprintln!("[rabbitmq-workers][{queue_name}] connected and consuming");
                    run_queue_consumer(channel, queue_name, deps.clone(), handler, shutdown.clone()).await
                }
                .await;
                if *shutdown.borrow() {
                    let _ = conn.close(200, "shutdown").await;
                    break;
                }
                if let Err(err) = res {
                    eprintln!("[rabbitmq-workers][{queue_name}] ended: {err}; reconnecting in {backoff_secs}s");
                }
            }
            Err(err) => {
                eprintln!("[rabbitmq-workers][{queue_name}] connect failed: {err}; retrying in {backoff_secs}s");
            }
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
        backoff_secs = (backoff_secs * 2).min(RECONNECT_MAX_BACKOFF_SECS);
    }
    eprintln!("[rabbitmq-workers][{queue_name}] stopped cleanly");
}

// ============================================================================
// Transactional Outbox Relay Task
// ============================================================================

async fn run_outbox_relay(
    channel: Channel,
    outbox: PgOutboxStore,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String> {
    let poll_interval = Duration::from_millis(OUTBOX_POLL_INTERVAL_MS);

    while !*shutdown.borrow() {
        let claimed = outbox
            .claim_batch(OUTBOX_BATCH_SIZE, OUTBOX_LEASE_SECS)
            .await;

        let rows = match claimed {
            Ok(rows) => rows,
            Err(err) => {
                eprintln!("[rabbitmq-workers][outbox_relay] claim_batch failed: {err}");
                tokio::time::sleep(poll_interval).await;
                continue;
            }
        };

        if rows.is_empty() {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = tokio::time::sleep(poll_interval) => continue,
            }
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

        if !published_ids.is_empty() {
            if let Err(err) = outbox.mark_published(&published_ids).await {
                eprintln!("[rabbitmq-workers] outbox mark_published failed: {err}");
            }
        }
        for (id, err_msg) in rejected_rows {
            if let Err(err) = outbox
                .mark_retry_or_failed(&id, OUTBOX_MAX_ATTEMPTS, &err_msg)
                .await
            {
                eprintln!("[rabbitmq-workers] outbox mark_retry_or_failed({id}) failed: {err}");
            }
        }
        if !release_ids.is_empty() {
            if let Err(err) = outbox.release_leases(&release_ids).await {
                eprintln!("[rabbitmq-workers] outbox release_leases failed: {err}");
            }
        }

        if let Some(err) = connection_err {
            return Err(err);
        }

        if rows.len() < OUTBOX_BATCH_SIZE {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = tokio::time::sleep(poll_interval) => {}
            }
        }
    }
    Ok(())
}

// ============================================================================
// Generic Consumer Runner (3-Tier Delayed Retry + DLQ)
// ============================================================================

fn extract_retry_count(props: &BasicProperties) -> u32 {
    let Some(headers) = props.headers().as_ref() else {
        return 0;
    };
    match headers.inner().get("x-retry-count") {
        Some(AMQPValue::ShortShortInt(v)) => (*v).max(0) as u32,
        Some(AMQPValue::ShortShortUInt(v)) => *v as u32,
        Some(AMQPValue::ShortInt(v)) => (*v).max(0) as u32,
        Some(AMQPValue::ShortUInt(v)) => *v as u32,
        Some(AMQPValue::LongInt(v)) => (*v).max(0) as u32,
        Some(AMQPValue::LongUInt(v)) => *v,
        Some(AMQPValue::LongLongInt(v)) => (*v).max(0) as u32,
        Some(AMQPValue::LongString(s)) => s.to_string().parse::<u32>().unwrap_or(0),
        _ => 0,
    }
}

fn retry_routing_key_for_attempt(queue_name: &str, retry_count: u32) -> Option<String> {
    let (_, prefix, _) = RETRY_TIERS.get(retry_count as usize)?;
    Some(format!("{prefix}.{queue_name}"))
}

async fn run_queue_consumer<F, Fut>(
    channel: Channel,
    queue_name: &'static str,
    deps: WorkerDeps,
    handler: F,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String>
where
    F: Fn(WorkerDeps, Vec<u8>) -> Fut + Send + Sync + Copy + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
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

    loop {
        let Some(delivery_res) = (tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    return Ok(());
                }
                continue;
            }
            next = consumer.next() => next,
        }) else {
            break;
        };
        let delivery = delivery_res
            .map_err(|e| format!("consumer stream error on {queue_name}: {e}"))?;
        let payload_bytes = delivery.data.clone();
        let retry_count = extract_retry_count(&delivery.properties);

        let exec_res = handler(deps.clone(), payload_bytes.clone()).await;

        match exec_res {
            Ok(()) => {
                if let Err(err) = delivery.ack(BasicAckOptions::default()).await {
                    return Err(format!("basic_ack({queue_name}) failed: {err}"));
                }
            }
            Err(err) => {
                let is_malformed = err.starts_with("malformed payload:");
                if !is_malformed && retry_count < MAX_CONSUMER_RETRIES {
                    if let Some(retry_rk) = retry_routing_key_for_attempt(queue_name, retry_count) {
                        let next_retry = retry_count + 1;
                        let mut headers = FieldTable::default();
                        headers.insert(ShortString::from("x-retry-count"), AMQPValue::LongUInt(next_retry));
                        headers.insert(
                            ShortString::from("x-original-routing-key"),
                            AMQPValue::LongString(queue_name.into()),
                        );
                        let props = BasicProperties::default()
                            .with_delivery_mode(2)
                            .with_content_type("application/json".into())
                            .with_headers(headers);

                        eprintln!(
                            "[rabbitmq-workers][{queue_name}] failed (attempt {next_retry}/{MAX_CONSUMER_RETRIES} -> {retry_rk}): {err}"
                        );
                        channel
                            .basic_publish(
                                EXCHANGE_RETRY,
                                &retry_rk,
                                BasicPublishOptions::default(),
                                &payload_bytes,
                                props,
                            )
                            .await
                            .map_err(|e| format!("publish retry({retry_rk}) failed: {e}"))?
                            .await
                            .map_err(|e| format!("confirm retry({retry_rk}) failed: {e}"))?;

                        if let Err(ack_err) = delivery.ack(BasicAckOptions::default()).await {
                            return Err(format!("basic_ack after retry({queue_name}) failed: {ack_err}"));
                        }
                        continue;
                    }
                }

                eprintln!(
                    "[rabbitmq-workers][{queue_name}] dead-lettering (retry_count={retry_count}, malformed={is_malformed}): {err}"
                );
                if let Err(nack_err) = delivery
                    .nack(BasicNackOptions { multiple: false, requeue: false })
                    .await
                {
                    return Err(format!("basic_nack({queue_name}) failed: {nack_err}"));
                }
            }
        }
    }

    Err(format!("consumer stream closed on {queue_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_routing_and_header_extraction_follow_three_tiers() {
        assert_eq!(
            retry_routing_key_for_attempt(QUEUE_KNOWLEDGE_INGEST, 0).as_deref(),
            Some("retry.10s.q.knowledge.ingest")
        );
        assert_eq!(
            retry_routing_key_for_attempt(QUEUE_KNOWLEDGE_INGEST, 1).as_deref(),
            Some("retry.60s.q.knowledge.ingest")
        );
        assert_eq!(
            retry_routing_key_for_attempt(QUEUE_KNOWLEDGE_INGEST, 2).as_deref(),
            Some("retry.300s.q.knowledge.ingest")
        );
        assert_eq!(retry_routing_key_for_attempt(QUEUE_KNOWLEDGE_INGEST, 3), None);

        assert_eq!(extract_retry_count(&BasicProperties::default()), 0);
        let mut headers = FieldTable::default();
        headers.insert(ShortString::from("x-retry-count"), AMQPValue::LongUInt(2));
        let props = BasicProperties::default().with_headers(headers);
        assert_eq!(extract_retry_count(&props), 2);
    }
}
