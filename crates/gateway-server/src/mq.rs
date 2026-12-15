//! Transactional Outbox Relay (3-phase: lease claim -> publish with connection-error short-circuit
//! -> batch write-back) and RabbitMQ `q.resource.cleanup` idempotent consumer (Milvus + MinIO).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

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

/// In-memory PostgreSQL Outbox store.
pub struct InMemoryOutboxStore {
    events: RwLock<BTreeMap<u64, OutboxEvent>>,
    seq: AtomicU64,
}

impl InMemoryOutboxStore {
    pub fn new() -> Self {
        Self {
            events: RwLock::new(BTreeMap::new()),
            seq: AtomicU64::new(1),
        }
    }
}

impl Default for InMemoryOutboxStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl OutboxStore for InMemoryOutboxStore {
    async fn enqueue(
        &self,
        aggregate_type: &str,
        aggregate_id: &str,
        routing_key: &str,
        payload_json: String,
        max_attempts: u32,
        now: u64,
    ) -> OutboxEvent {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let ev = OutboxEvent {
            id,
            aggregate_type: aggregate_type.to_string(),
            aggregate_id: aggregate_id.to_string(),
            routing_key: routing_key.to_string(),
            payload_json,
            status: OutboxStatus::Pending,
            lease_owner: None,
            lease_until: None,
            attempts: 0,
            max_attempts: max_attempts.max(1),
            last_error: None,
            created_at: now,
            published_at: None,
        };
        self.events
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, ev.clone());
        ev
    }

    async fn claim_lease(
        &self,
        worker_id: &str,
        batch_size: usize,
        lease_ttl_secs: u64,
        now: u64,
    ) -> Vec<OutboxEvent> {
        let mut guard = self.events.write().unwrap_or_else(|e| e.into_inner());
        let mut claimed = Vec::new();
        for ev in guard.values_mut() {
            if claimed.len() >= batch_size {
                break;
            }
            let claimable = match ev.status {
                OutboxStatus::Pending => true,
                OutboxStatus::Leased => ev.lease_until.map(|t| t <= now).unwrap_or(true),
                OutboxStatus::Published | OutboxStatus::Failed => false,
            };
            if claimable {
                ev.status = OutboxStatus::Leased;
                ev.lease_owner = Some(worker_id.to_string());
                ev.lease_until = Some(now + lease_ttl_secs);
                claimed.push(ev.clone());
            }
        }
        claimed
    }

    async fn apply_write_backs(&self, updates: &[OutboxWriteBack]) {
        let mut guard = self.events.write().unwrap_or_else(|e| e.into_inner());
        for upd in updates {
            match upd {
                OutboxWriteBack::MarkPublished { id, published_at } => {
                    if let Some(ev) = guard.get_mut(id) {
                        ev.status = OutboxStatus::Published;
                        ev.published_at = Some(*published_at);
                        ev.lease_owner = None;
                        ev.lease_until = None;
                        ev.last_error = None;
                    }
                }
                OutboxWriteBack::MarkRetryOrFailed { id, error } => {
                    if let Some(ev) = guard.get_mut(id) {
                        ev.attempts += 1;
                        ev.last_error = Some(error.clone());
                        ev.lease_owner = None;
                        ev.lease_until = None;
                        if ev.attempts >= ev.max_attempts {
                            ev.status = OutboxStatus::Failed;
                        } else {
                            ev.status = OutboxStatus::Pending;
                        }
                    }
                }
                OutboxWriteBack::ReleaseLease { id } => {
                    if let Some(ev) = guard.get_mut(id) {
                        if ev.status == OutboxStatus::Leased {
                            ev.status = OutboxStatus::Pending;
                            ev.lease_owner = None;
                            ev.lease_until = None;
                        }
                    }
                }
            }
        }
    }

    async fn get(&self, id: u64) -> Option<OutboxEvent> {
        self.events
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
    }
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

/// In-memory Milvus client for tests and readiness probes.
pub struct InMemoryMilvusClient {
    collections: RwLock<BTreeMap<String, BTreeSet<String>>>,
    delete_calls: AtomicU64,
    healthy: RwLock<Result<(), String>>,
}

impl InMemoryMilvusClient {
    pub fn new() -> Self {
        Self {
            collections: RwLock::new(BTreeMap::new()),
            delete_calls: AtomicU64::new(0),
            healthy: RwLock::new(Ok(())),
        }
    }

    pub fn seed_entities(&self, collection: &str, ids: &[&str]) {
        let mut guard = self.collections.write().unwrap_or_else(|e| e.into_inner());
        let set = guard
            .entry(collection.to_string())
            .or_insert_with(BTreeSet::new);
        for id in ids {
            set.insert((*id).to_string());
        }
    }

    pub fn set_health(&self, status: Result<(), String>) {
        *self.healthy.write().unwrap_or_else(|e| e.into_inner()) = status;
    }

    pub fn delete_call_count(&self) -> u64 {
        self.delete_calls.load(Ordering::Relaxed)
    }

    pub fn remaining_count(&self, collection: &str) -> usize {
        self.collections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(collection)
            .map(|s| s.len())
            .unwrap_or(0)
    }
}

impl Default for InMemoryMilvusClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl MilvusClient for InMemoryMilvusClient {
    async fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String> {
        self.health_check().await?;
        self.delete_calls.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.collections.write().unwrap_or_else(|e| e.into_inner());
        let mut removed = 0usize;
        if let Some(set) = guard.get_mut(collection) {
            for id in ids {
                if set.remove(id) {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    async fn health_check(&self) -> Result<(), String> {
        self.healthy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// In-memory MinIO client for tests and readiness probes.
pub struct InMemoryMinioClient {
    buckets: RwLock<BTreeMap<String, BTreeSet<String>>>,
    delete_calls: AtomicU64,
    healthy: RwLock<Result<(), String>>,
}

impl InMemoryMinioClient {
    pub fn new() -> Self {
        Self {
            buckets: RwLock::new(BTreeMap::new()),
            delete_calls: AtomicU64::new(0),
            healthy: RwLock::new(Ok(())),
        }
    }

    pub fn seed_objects(&self, bucket: &str, keys: &[&str]) {
        let mut guard = self.buckets.write().unwrap_or_else(|e| e.into_inner());
        let set = guard.entry(bucket.to_string()).or_insert_with(BTreeSet::new);
        for k in keys {
            set.insert((*k).to_string());
        }
    }

    pub fn set_health(&self, status: Result<(), String>) {
        *self.healthy.write().unwrap_or_else(|e| e.into_inner()) = status;
    }

    pub fn delete_call_count(&self) -> u64 {
        self.delete_calls.load(Ordering::Relaxed)
    }

    pub fn remaining_count(&self, bucket: &str) -> usize {
        self.buckets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(bucket)
            .map(|s| s.len())
            .unwrap_or(0)
    }
}

impl Default for InMemoryMinioClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl MinioClient for InMemoryMinioClient {
    async fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String> {
        self.health_check().await?;
        self.delete_calls.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.buckets.write().unwrap_or_else(|e| e.into_inner());
        let mut removed = 0usize;
        if let Some(set) = guard.get_mut(bucket) {
            for k in keys {
                if set.remove(k) {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    async fn health_check(&self) -> Result<(), String> {
        self.healthy.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub struct InMemoryIdempotencyStore {
    done: RwLock<BTreeSet<String>>,
}

impl InMemoryIdempotencyStore {
    pub fn new() -> Self {
        Self {
            done: RwLock::new(BTreeSet::new()),
        }
    }
}

impl Default for InMemoryIdempotencyStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl IdempotencyStore for InMemoryIdempotencyStore {
    async fn is_processed(&self, event_id: &str) -> bool {
        self.done
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(event_id)
    }

    async fn mark_processed(&self, event_id: &str) {
        self.done
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(event_id.to_string());
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    struct FlakyBroker {
        published: RwLock<Vec<(String, String)>>,
        fail_on_index: RwLock<Option<usize>>,
        attempts: AtomicU64,
    }

    impl FlakyBroker {
        fn new(fail_on_index: Option<usize>) -> Self {
            Self {
                published: RwLock::new(Vec::new()),
                fail_on_index: RwLock::new(fail_on_index),
                attempts: AtomicU64::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl MessageBroker for FlakyBroker {
        async fn publish(&self, routing_key: &str, payload: &[u8]) -> Result<(), BrokerError> {
            let idx = self.attempts.fetch_add(1, Ordering::SeqCst) as usize;
            if *self.fail_on_index.read().unwrap() == Some(idx) {
                return Err(BrokerError::Connection("AMQP socket reset".to_string()));
            }
            self.published.write().unwrap().push((
                routing_key.to_string(),
                String::from_utf8_lossy(payload).to_string(),
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn outbox_relay_three_phase_and_connection_short_circuit() {
        let store = Arc::new(InMemoryOutboxStore::new());
        let e1 = store
            .enqueue("doc", "d1", QUEUE_RESOURCE_CLEANUP, r#"{"id":1}"#.into(), 3, 100)
            .await;
        let e2 = store
            .enqueue("doc", "d2", QUEUE_RESOURCE_CLEANUP, r#"{"id":2}"#.into(), 3, 100)
            .await;
        let e3 = store
            .enqueue("doc", "d3", QUEUE_RESOURCE_CLEANUP, r#"{"id":3}"#.into(), 3, 100)
            .await;

        // Fail connection on 2nd message (index 1) => e1 published, e2 retried, e3 short-circuited & released
        let broker = Arc::new(FlakyBroker::new(Some(1)));
        let relay = OutboxRelay::new(store.clone(), broker.clone());

        let stats = relay.run_once("worker-1", 10, 30, 101).await;
        assert_eq!(stats.claimed, 3);
        assert_eq!(stats.published, 1);
        assert!(stats.short_circuited);
        assert_eq!(stats.released_on_short_circuit, 1);
        // Broker was called only twice (index 0 succeeded, index 1 failed, index 2 never attempted)
        assert_eq!(broker.attempts.load(Ordering::SeqCst), 2);

        assert_eq!(
            store.get(e1.id).await.unwrap().status,
            OutboxStatus::Published
        );
        assert_eq!(store.get(e2.id).await.unwrap().status, OutboxStatus::Pending);
        assert_eq!(store.get(e2.id).await.unwrap().attempts, 1);
        assert_eq!(store.get(e3.id).await.unwrap().status, OutboxStatus::Pending);
        assert_eq!(store.get(e3.id).await.unwrap().attempts, 0);

        // Broker recovers => next tick publishes remaining 2 events cleanly
        *broker.fail_on_index.write().unwrap() = None;
        let stats2 = relay.run_once("worker-1", 10, 30, 105).await;
        assert_eq!(stats2.claimed, 2);
        assert_eq!(stats2.published, 2);
        assert!(!stats2.short_circuited);
        assert_eq!(
            store.get(e2.id).await.unwrap().status,
            OutboxStatus::Published
        );
        assert_eq!(
            store.get(e3.id).await.unwrap().status,
            OutboxStatus::Published
        );
    }

    #[tokio::test]
    async fn resource_cleanup_consumer_is_idempotent_and_retries_on_partial_failure() {
        let milvus = Arc::new(InMemoryMilvusClient::new());
        let minio = Arc::new(InMemoryMinioClient::new());
        let idem = Arc::new(InMemoryIdempotencyStore::new());

        milvus.seed_entities("kb_chunks", &["v1", "v2"]);
        minio.seed_objects("agent-uploads", &["doc1.pdf"]);

        let consumer = ResourceCleanupConsumer::new(milvus.clone(), minio.clone(), idem);
        assert_eq!(consumer.queue_name(), "q.resource.cleanup");

        let task = CleanupTask {
            event_id: "evt_clean_001".to_string(),
            resource_type: "knowledge_doc".to_string(),
            milvus_collection: Some("kb_chunks".to_string()),
            milvus_ids: vec!["v1".to_string(), "v2".to_string()],
            minio_bucket: Some("agent-uploads".to_string()),
            minio_keys: vec!["doc1.pdf".to_string()],
        };

        // Simulate transient MinIO outage: Milvus runs, MinIO fails => NOT marked processed
        minio.set_health(Err("minio timeout".to_string()));
        assert!(matches!(
            consumer.handle_task(&task).await,
            Err(CleanupError::Minio(_))
        ));
        assert_eq!(milvus.remaining_count("kb_chunks"), 0);
        assert_eq!(minio.remaining_count("agent-uploads"), 1);

        // MinIO recovers => retry succeeds and marks processed
        minio.set_health(Ok(()));
        let outcome = consumer.handle_task(&task).await.expect("retry succeeds");
        assert_eq!(
            outcome,
            CleanupOutcome::Executed {
                milvus_deleted: 0,
                minio_deleted: 1
            }
        );
        assert_eq!(minio.remaining_count("agent-uploads"), 0);

        // Duplicate redelivery => skipped without touching Milvus or MinIO
        let milvus_calls_before = milvus.delete_call_count();
        let minio_calls_before = minio.delete_call_count();
        assert_eq!(
            consumer.handle_task(&task).await.unwrap(),
            CleanupOutcome::DuplicateSkipped
        );
        assert_eq!(milvus.delete_call_count(), milvus_calls_before);
        assert_eq!(minio.delete_call_count(), minio_calls_before);
    }
}
