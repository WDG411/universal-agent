//! Transactional Outbox Relay (3-phase: lease claim -> publish with connection-error short-circuit
//! -> batch write-back) and RabbitMQ `q.resource.cleanup` idempotent consumer (Milvus + MinIO).

use std::fmt;
use std::sync::Arc;

pub const QUEUE_RESOURCE_CLEANUP: &str = "q.resource.cleanup";

// ============================================================================
// Part 1: Transactional Outbox Relay
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxStatus {
    Pending,
    Leased,
    Published,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEvent {
    pub id: u64,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub routing_key: String,
    pub payload_json: String,
    pub status: OutboxStatus,
    pub lease_owner: Option<String>,
    pub lease_until: Option<u64>,
    pub attempts: u32,
    pub max_attempts: u32,
    pub last_error: Option<String>,
    pub created_at: u64,
    pub published_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboxWriteBack {
    MarkPublished { id: u64, published_at: u64 },
    MarkRetryOrFailed { id: u64, error: String },
    ReleaseLease { id: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerError {
    /// Connection/channel-level outage; relay MUST short-circuit remaining batch immediately.
    Connection(String),
    /// Per-message rejection (e.g., unroutable / bad payload); relay continues with remaining items.
    Reject(String),
}

impl fmt::Display for BrokerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrokerError::Connection(m) => write!(f, "broker connection error: {}", m),
            BrokerError::Reject(m) => write!(f, "broker message reject: {}", m),
        }
    }
}

impl std::error::Error for BrokerError {}

/// PostgreSQL Outbox table repository abstraction (`SELECT ... FOR UPDATE SKIP LOCKED` in prod).
#[async_trait::async_trait]
pub trait OutboxStore: Send + Sync {
    async fn enqueue(
        &self,
        aggregate_type: &str,
        aggregate_id: &str,
        routing_key: &str,
        payload_json: String,
        max_attempts: u32,
        now: u64,
    ) -> OutboxEvent;

    /// Phase 1: Atomically claim up to `batch_size` pending or expired-lease events.
    async fn claim_lease(
        &self,
        worker_id: &str,
        batch_size: usize,
        lease_ttl_secs: u64,
        now: u64,
    ) -> Vec<OutboxEvent>;

    /// Phase 3: Apply batch write-back outcomes in a single storage operation.
    async fn apply_write_backs(&self, updates: &[OutboxWriteBack]);

    async fn get(&self, id: u64) -> Option<OutboxEvent>;
}

/// RabbitMQ publisher abstraction (`lapin::Channel::basic_publish` in production).
#[async_trait::async_trait]
pub trait MessageBroker: Send + Sync {
    async fn publish(&self, routing_key: &str, payload: &[u8]) -> Result<(), BrokerError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayTickStats {
    pub claimed: usize,
    pub published: usize,
    pub rejected: usize,
    pub short_circuited: bool,
    pub released_on_short_circuit: usize,
}

/// 3-Phase Transactional Outbox Relay:
/// 1. Lease Claim (short DB transaction)
/// 2. Publish to RabbitMQ with immediate connection-error short-circuit
/// 3. Batch Write-Back (single DB round-trip)
pub struct OutboxRelay {
    store: Arc<dyn OutboxStore>,
    broker: Arc<dyn MessageBroker>,
}

impl OutboxRelay {
    pub fn new(store: Arc<dyn OutboxStore>, broker: Arc<dyn MessageBroker>) -> Self {
        Self { store, broker }
    }

    pub async fn run_once(
        &self,
        worker_id: &str,
        batch_size: usize,
        lease_ttl_secs: u64,
        now: u64,
    ) -> RelayTickStats {
        // Phase 1: Lease claim
        let batch = self
            .store
            .claim_lease(worker_id, batch_size, lease_ttl_secs, now)
            .await;
        let claimed = batch.len();
        if claimed == 0 {
            return RelayTickStats {
                claimed: 0,
                published: 0,
                rejected: 0,
                short_circuited: false,
                released_on_short_circuit: 0,
            };
        }

        // Phase 2: Publish with connection-level short-circuit
        let mut write_backs = Vec::with_capacity(claimed);
        let mut published = 0usize;
        let mut rejected = 0usize;
        let mut short_circuited = false;
        let mut released_on_short_circuit = 0usize;

        for (idx, ev) in batch.iter().enumerate() {
            match self
                .broker
                .publish(&ev.routing_key, ev.payload_json.as_bytes())
                .await
            {
                Ok(()) => {
                    published += 1;
                    write_backs.push(OutboxWriteBack::MarkPublished {
                        id: ev.id,
                        published_at: now,
                    });
                }
                Err(BrokerError::Reject(err)) => {
                    rejected += 1;
                    write_backs.push(OutboxWriteBack::MarkRetryOrFailed {
                        id: ev.id,
                        error: err,
                    });
                }
                Err(BrokerError::Connection(err)) => {
                    short_circuited = true;
                    write_backs.push(OutboxWriteBack::MarkRetryOrFailed {
                        id: ev.id,
                        error: err,
                    });
                    // Short-circuit: do NOT attempt remaining events in this batch; release their leases.
                    for remaining in &batch[idx + 1..] {
                        released_on_short_circuit += 1;
                        write_backs.push(OutboxWriteBack::ReleaseLease { id: remaining.id });
                    }
                    break;
                }
            }
        }

        // Phase 3: Batch write-back
        self.store.apply_write_backs(&write_backs).await;

        RelayTickStats {
            claimed,
            published,
            rejected,
            short_circuited,
            released_on_short_circuit,
        }
    }
}

// ============================================================================
// Part 2: RabbitMQ `q.resource.cleanup` Idempotent Consumer (Milvus + MinIO)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupTask {
    pub event_id: String,
    pub resource_type: String,
    pub milvus_collection: Option<String>,
    pub milvus_ids: Vec<String>,
    pub minio_bucket: Option<String>,
    pub minio_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupOutcome {
    Executed {
        milvus_deleted: usize,
        minio_deleted: usize,
    },
    DuplicateSkipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupError {
    Milvus(String),
    Minio(String),
}

impl fmt::Display for CleanupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CleanupError::Milvus(m) => write!(f, "milvus cleanup failed: {}", m),
            CleanupError::Minio(m) => write!(f, "minio cleanup failed: {}", m),
        }
    }
}

impl std::error::Error for CleanupError {}

/// Milvus vector store abstraction.
#[async_trait::async_trait]
pub trait MilvusClient: Send + Sync {
    async fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String>;
    async fn health_check(&self) -> Result<(), String>;
}

/// MinIO object storage abstraction.
#[async_trait::async_trait]
pub trait MinioClient: Send + Sync {
    async fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String>;
    async fn health_check(&self) -> Result<(), String>;
}

/// Idempotency ledger abstraction (backed by PostgreSQL / Redis `SET NX` in production).
#[async_trait::async_trait]
pub trait IdempotencyStore: Send + Sync {
    async fn is_processed(&self, event_id: &str) -> bool;
    async fn mark_processed(&self, event_id: &str);
}

/// Idempotent consumer for RabbitMQ `q.resource.cleanup` coordinating Milvus + MinIO cleanup.
pub struct ResourceCleanupConsumer {
    milvus: Arc<dyn MilvusClient>,
    minio: Arc<dyn MinioClient>,
    idempotency: Arc<dyn IdempotencyStore>,
}

impl ResourceCleanupConsumer {
    pub fn new(
        milvus: Arc<dyn MilvusClient>,
        minio: Arc<dyn MinioClient>,
        idempotency: Arc<dyn IdempotencyStore>,
    ) -> Self {
        Self {
            milvus,
            minio,
            idempotency,
        }
    }

    pub fn queue_name(&self) -> &'static str {
        QUEUE_RESOURCE_CLEANUP
    }

    pub async fn handle_task(&self, task: &CleanupTask) -> Result<CleanupOutcome, CleanupError> {
        if self.idempotency.is_processed(&task.event_id).await {
            return Ok(CleanupOutcome::DuplicateSkipped);
        }

        let mut milvus_deleted = 0usize;
        if let Some(collection) = task.milvus_collection.as_deref() {
            if !task.milvus_ids.is_empty() {
                milvus_deleted = self
                    .milvus
                    .delete_entities(collection, &task.milvus_ids)
                    .await
                    .map_err(CleanupError::Milvus)?;
            }
        }

        let mut minio_deleted = 0usize;
        if let Some(bucket) = task.minio_bucket.as_deref() {
            if !task.minio_keys.is_empty() {
                minio_deleted = self
                    .minio
                    .delete_objects(bucket, &task.minio_keys)
                    .await
                    .map_err(CleanupError::Minio)?;
            }
        }

        // Only mark processed once BOTH Milvus and MinIO succeeded.
        self.idempotency.mark_processed(&task.event_id).await;
        Ok(CleanupOutcome::Executed {
            milvus_deleted,
            minio_deleted,
        })
    }
}

