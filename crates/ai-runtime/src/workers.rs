//! RabbitMQ asynchronous worker consumers:
//! 1. `q.knowledge.ingest` — idempotent knowledge-base ingestion consumer.
//! 2. `q.chat.compliance` — async compliance consumer (0 DB writes on pass; atomic
//!    status update + Redis Streams `compliance_violation` push only on violation;
//!    disabled by default for voice).
//! 3. `q.memory.extract` — long-term user memory async extraction & `<30ms` recall injector.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use crate::rag::{
    ChatChannel, ContextSummaryGenerator, HybridRagPipeline, MinerUParser, ParentChildChunker,
};

pub const QUEUE_KNOWLEDGE_INGEST: &str = "q.knowledge.ingest";
pub const QUEUE_CHAT_COMPLIANCE: &str = "q.chat.compliance";
pub const QUEUE_MEMORY_EXTRACT: &str = "q.memory.extract";
pub const REDIS_STREAM_COMPLIANCE_VIOLATION: &str = "compliance_violation";

/// Generic RabbitMQ message delivery wrapper.
#[derive(Debug, Clone)]
pub struct Delivery<T> {
    pub delivery_tag: u64,
    pub message_id: String,
    pub redelivered: bool,
    pub payload: T,
}

/// Disposition returned by a RabbitMQ consumer after processing a delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AckAction {
    Ack,
    NackRequeue,
    RejectDeadLetter { reason: String },
}

/// Decoupled RabbitMQ queue consumer trait.
pub trait QueueConsumer<T>: Send + Sync {
    fn queue_name(&self) -> &'static str;
    fn handle(&self, delivery: &Delivery<T>) -> AckAction;
}

/// Common worker infrastructure error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerError {
    Transient(String),
    Permanent(String),
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerError::Transient(msg) => write!(f, "Transient worker error: {}", msg),
            WorkerError::Permanent(msg) => write!(f, "Permanent worker error: {}", msg),
        }
    }
}

impl Error for WorkerError {}

// ============================================================================
// 1. `q.knowledge.ingest` Idempotent Ingestion Consumer
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeIngestJob {
    pub idempotency_key: String,
    pub kb_id: String,
    pub doc_id: String,
    pub mime_type: String,
    pub object_key: String,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdempotencyState {
    New,
    AlreadyCompleted,
    InProgress,
}

/// Tracks idempotency keys so redelivered jobs never double-index chunks.
pub trait IdempotencyStore: Send + Sync {
    fn acquire(&self, key: &str, content_sha256: &str) -> Result<IdempotencyState, WorkerError>;
    fn mark_completed(&self, key: &str, indexed_chunks: usize) -> Result<(), WorkerError>;
    fn mark_failed(&self, key: &str, reason: &str) -> Result<(), WorkerError>;
}

/// Fetches raw uploaded document bytes (e.g., from MinIO).
pub trait DocumentBlobReader: Send + Sync {
    fn read_blob(&self, object_key: &str) -> Result<Vec<u8>, WorkerError>;
}

/// Idempotent consumer for `q.knowledge.ingest`.
pub struct KnowledgeIngestWorker<'a> {
    idempotency: &'a dyn IdempotencyStore,
    blob_reader: &'a dyn DocumentBlobReader,
    parser: &'a dyn MinerUParser,
    chunker: &'a ParentChildChunker,
    summarizer: &'a dyn ContextSummaryGenerator,
    rag: &'a HybridRagPipeline<'a>,
}

impl<'a> KnowledgeIngestWorker<'a> {
    pub fn new(
        idempotency: &'a dyn IdempotencyStore,
        blob_reader: &'a dyn DocumentBlobReader,
        parser: &'a dyn MinerUParser,
        chunker: &'a ParentChildChunker,
        summarizer: &'a dyn ContextSummaryGenerator,
        rag: &'a HybridRagPipeline<'a>,
    ) -> Self {
        Self {
            idempotency,
            blob_reader,
            parser,
            chunker,
            summarizer,
            rag,
        }
    }
}

impl<'a> QueueConsumer<KnowledgeIngestJob> for KnowledgeIngestWorker<'a> {
    fn queue_name(&self) -> &'static str {
        QUEUE_KNOWLEDGE_INGEST
    }

    fn handle(&self, delivery: &Delivery<KnowledgeIngestJob>) -> AckAction {
        let job = &delivery.payload;
        let state = match self
            .idempotency
            .acquire(&job.idempotency_key, &job.content_sha256)
        {
            Ok(s) => s,
            Err(WorkerError::Transient(_)) => return AckAction::NackRequeue,
            Err(WorkerError::Permanent(reason)) => return AckAction::RejectDeadLetter { reason },
        };

        match state {
            IdempotencyState::AlreadyCompleted => return AckAction::Ack,
            IdempotencyState::InProgress => return AckAction::NackRequeue,
            IdempotencyState::New => {}
        }

        let raw_bytes = match self.blob_reader.read_blob(&job.object_key) {
            Ok(b) => b,
            Err(WorkerError::Transient(msg)) => {
                let _ = self.idempotency.mark_failed(&job.idempotency_key, &msg);
                return AckAction::NackRequeue;
            }
            Err(WorkerError::Permanent(reason)) => {
                let _ = self.idempotency.mark_failed(&job.idempotency_key, &reason);
                return AckAction::RejectDeadLetter { reason };
            }
        };

        match self.rag.ingest_document(
            &job.kb_id,
            &job.doc_id,
            &raw_bytes,
            &job.mime_type,
            self.parser,
            self.chunker,
            self.summarizer,
        ) {
            Ok(count) => match self.idempotency.mark_completed(&job.idempotency_key, count) {
                Ok(()) => AckAction::Ack,
                Err(_) => AckAction::NackRequeue,
            },
            Err(e) => {
                let msg = e.to_string();
                let _ = self.idempotency.mark_failed(&job.idempotency_key, &msg);
                AckAction::NackRequeue
            }
        }
    }
}

// ============================================================================
// 2. `q.chat.compliance` Async Compliance Consumer
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceCheckJob {
    pub message_id: String,
    pub session_id: String,
    pub user_id: String,
    pub channel: ChatChannel,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceViolation {
    pub rule_id: String,
    pub category: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComplianceVerdict {
    Pass,
    Violation(ComplianceViolation),
}

pub trait ComplianceEvaluator: Send + Sync {
    fn evaluate(&self, text: &str) -> Result<ComplianceVerdict, WorkerError>;
}

/// Atomic relational message status updater (invoked ONLY on violation).
pub trait ComplianceStatusStore: Send + Sync {
    fn atomic_mark_violation(
        &self,
        message_id: &str,
        session_id: &str,
        violation: &ComplianceViolation,
    ) -> Result<(), WorkerError>;
}

/// Decoupled Redis Streams publisher (e.g., `XADD compliance_violation * ...`).
pub trait RedisStreamPublisher: Send + Sync {
    fn xadd(
        &self,
        stream: &str,
        fields: &[(String, String)],
    ) -> Result<String, WorkerError>;
}

#[derive(Debug, Clone, Copy)]
pub struct ComplianceWorkerConfig {
    /// Disabled by default for voice channel.
    pub voice_enabled: bool,
}

impl Default for ComplianceWorkerConfig {
    fn default() -> Self {
        Self {
            voice_enabled: false,
        }
    }
}

/// Consumer for `q.chat.compliance`.
/// - Voice channel skipped by default (0 DB writes, 0 Redis events).
/// - Pass verdict performs 0 DB writes and 0 Redis events.
/// - Violation verdict atomically updates message status and pushes to Redis Streams
///   `compliance_violation`.
pub struct ChatComplianceWorker<'a> {
    config: ComplianceWorkerConfig,
    evaluator: &'a dyn ComplianceEvaluator,
    status_store: &'a dyn ComplianceStatusStore,
    redis_streams: &'a dyn RedisStreamPublisher,
}

impl<'a> ChatComplianceWorker<'a> {
    pub fn new(
        config: ComplianceWorkerConfig,
        evaluator: &'a dyn ComplianceEvaluator,
        status_store: &'a dyn ComplianceStatusStore,
        redis_streams: &'a dyn RedisStreamPublisher,
    ) -> Self {
        Self {
            config,
            evaluator,
            status_store,
            redis_streams,
        }
    }
}

impl<'a> QueueConsumer<ComplianceCheckJob> for ChatComplianceWorker<'a> {
    fn queue_name(&self) -> &'static str {
        QUEUE_CHAT_COMPLIANCE
    }

    fn handle(&self, delivery: &Delivery<ComplianceCheckJob>) -> AckAction {
        let job = &delivery.payload;

        // Voice compliance is disabled by default.
        if job.channel == ChatChannel::Voice && !self.config.voice_enabled {
            return AckAction::Ack;
        }

        let verdict = match self.evaluator.evaluate(&job.text) {
            Ok(v) => v,
            Err(WorkerError::Transient(_)) => return AckAction::NackRequeue,
            Err(WorkerError::Permanent(reason)) => return AckAction::RejectDeadLetter { reason },
        };

        match verdict {
            // Zero DB writes and zero Redis publishes on pass.
            ComplianceVerdict::Pass => AckAction::Ack,
            ComplianceVerdict::Violation(violation) => {
                if let Err(err) = self.status_store.atomic_mark_violation(
                    &job.message_id,
                    &job.session_id,
                    &violation,
                ) {
                    return match err {
                        WorkerError::Transient(_) => AckAction::NackRequeue,
                        WorkerError::Permanent(reason) => AckAction::RejectDeadLetter { reason },
                    };
                }

                let fields = vec![
                    (String::from("message_id"), job.message_id.clone()),
                    (String::from("session_id"), job.session_id.clone()),
                    (String::from("user_id"), job.user_id.clone()),
                    (String::from("rule_id"), violation.rule_id),
                    (String::from("category"), violation.category),
                    (String::from("reason"), violation.reason),
                ];

                match self
                    .redis_streams
                    .xadd(REDIS_STREAM_COMPLIANCE_VIOLATION, &fields)
                {
                    Ok(_) => AckAction::Ack,
                    Err(WorkerError::Transient(_)) => AckAction::NackRequeue,
                    Err(WorkerError::Permanent(reason)) => AckAction::RejectDeadLetter { reason },
                }
            }
        }
    }
}

// ============================================================================
// 3. `q.memory.extract` Long-Term Memory Extraction & <30ms Recall Injector
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryExtractJob {
    pub session_id: String,
    pub user_id: String,
    pub turn_id: String,
    pub user_message: String,
    pub assistant_message: String,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMemoryItem {
    pub memory_id: String,
    pub user_id: String,
    pub fact: String,
    pub tags: Vec<String>,
    /// Importance score `1..=10`.
    pub importance: u8,
    pub updated_at_ms: u64,
}

pub trait MemoryExtractor: Send + Sync {
    fn extract(&self, job: &MemoryExtractJob) -> Result<Vec<UserMemoryItem>, WorkerError>;
}

pub trait UserMemoryStore: Send + Sync {
    fn upsert_memories(
        &self,
        user_id: &str,
        items: &[UserMemoryItem],
    ) -> Result<usize, WorkerError>;

    fn list_user_memories(&self, user_id: &str) -> Result<Vec<UserMemoryItem>, WorkerError>;
}

/// Consumer for `q.memory.extract` that asynchronously distills durable user facts
/// and updates both persistent storage and the optional hot recall injector.
pub struct MemoryExtractWorker<'a> {
    extractor: &'a dyn MemoryExtractor,
    store: &'a dyn UserMemoryStore,
    hot_injector: Option<&'a FastMemoryRecallInjector>,
}

impl<'a> MemoryExtractWorker<'a> {
    pub fn new(
        extractor: &'a dyn MemoryExtractor,
        store: &'a dyn UserMemoryStore,
        hot_injector: Option<&'a FastMemoryRecallInjector>,
    ) -> Self {
        Self {
            extractor,
            store,
            hot_injector,
        }
    }
}

impl<'a> QueueConsumer<MemoryExtractJob> for MemoryExtractWorker<'a> {
    fn queue_name(&self) -> &'static str {
        QUEUE_MEMORY_EXTRACT
    }

    fn handle(&self, delivery: &Delivery<MemoryExtractJob>) -> AckAction {
        let job = &delivery.payload;
        let items = match self.extractor.extract(job) {
            Ok(v) => v,
            Err(WorkerError::Transient(_)) => return AckAction::NackRequeue,
            Err(WorkerError::Permanent(reason)) => return AckAction::RejectDeadLetter { reason },
        };

        if items.is_empty() {
            return AckAction::Ack;
        }

        if let Err(err) = self.store.upsert_memories(&job.user_id, &items) {
            return match err {
                WorkerError::Transient(_) => AckAction::NackRequeue,
                WorkerError::Permanent(reason) => AckAction::RejectDeadLetter { reason },
            };
        }

        if let Some(injector) = self.hot_injector {
            injector.warm_upsert(&job.user_id, &items);
        }

        AckAction::Ack
    }
}

/// Result of fast `<30ms` memory recall and prompt injection.
#[derive(Debug, Clone)]
pub struct MemoryInjection {
    pub items: Vec<UserMemoryItem>,
    pub prompt_block: String,
    pub elapsed: Duration,
    pub within_budget: bool,
}

/// Hot in-memory `<30ms` long-term user memory recall injector.
pub struct FastMemoryRecallInjector {
    budget: Duration,
    cache: RwLock<HashMap<String, Vec<UserMemoryItem>>>,
}

impl FastMemoryRecallInjector {
    pub fn new(budget: Duration) -> Self {
        Self {
            budget,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_default_30ms_budget() -> Self {
        Self::new(Duration::from_millis(30))
    }

    /// Upserts extracted memories into the hot per-user cache, deduplicating by `memory_id`.
    pub fn warm_upsert(&self, user_id: &str, items: &[UserMemoryItem]) {
        if let Ok(mut guard) = self.cache.write() {
            let entry = guard.entry(user_id.to_string()).or_default();
            for item in items {
                if let Some(existing) = entry.iter_mut().find(|m| m.memory_id == item.memory_id) {
                    *existing = item.clone();
                } else {
                    entry.push(item.clone());
                }
            }
        }
    }

    /// Recalls top-`limit` relevant memories for `user_id` within the configured latency budget
    /// (default `<30ms`) and formats them for system-prompt injection.
    pub fn recall_and_format(
        &self,
        user_id: &str,
        query: &str,
        limit: usize,
        fallback_store: Option<&dyn UserMemoryStore>,
    ) -> MemoryInjection {
        let start = Instant::now();

        let mut candidates = self
            .cache
            .read()
            .ok()
            .and_then(|g| g.get(user_id).cloned())
            .unwrap_or_default();

        if candidates.is_empty() {
            if let Some(store) = fallback_store {
                if start.elapsed() < self.budget {
                    if let Ok(loaded) = store.list_user_memories(user_id) {
                        self.warm_upsert(user_id, &loaded);
                        candidates = loaded;
                    }
                }
            }
        }

        let query_terms = tokenize_terms(query);
        let mut scored: Vec<(u32, UserMemoryItem)> = candidates
            .into_iter()
            .map(|item| {
                let item_terms = tokenize_terms(&item.fact);
                let mut overlap: u32 = 0;
                for t in &query_terms {
                    if item_terms.contains(t) || item.tags.iter().any(|tag| tag == t) {
                        overlap += 10;
                    }
                }
                let score = overlap + u32::from(item.importance);
                (score, item)
            })
            .collect();

        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.updated_at_ms.cmp(&a.1.updated_at_ms))
                .then_with(|| a.1.memory_id.cmp(&b.1.memory_id))
        });

        let items: Vec<UserMemoryItem> = scored.into_iter().take(limit).map(|(_, m)| m).collect();

        let prompt_block = if items.is_empty() {
            String::new()
        } else {
            let mut out = String::from("<user_long_term_memory>\n");
            for item in &items {
                out.push_str("- ");
                out.push_str(&item.fact);
                out.push('\n');
            }
            out.push_str("</user_long_term_memory>");
            out
        };

        let elapsed = start.elapsed();
        MemoryInjection {
            items,
            prompt_block,
            elapsed,
            within_budget: elapsed < self.budget,
        }
    }
}

fn tokenize_terms(text: &str) -> HashSet<String> {
    let mut terms = HashSet::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let lower = raw.to_lowercase();
        if !lower.is_empty() {
            terms.insert(lower);
        }
    }
    terms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rag::{
        ChunkerConfig, DefaultContextSummarizer, HybridEmbedder, HybridRagConfig,
        IndexedChildChunk, MilvusHybridStore, ParentChunk, ParsedDocument, ParsedPage,
        ParsedParagraph, RagError, RerankCandidate, RerankedScore, Reranker, SparseVector,
        VectorHit,
    };
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    // --- Shared mocks for knowledge ingest ---
    struct MemIdempotency {
        done: Mutex<HashSet<String>>,
    }

    impl MemIdempotency {
        fn new() -> Self {
            Self {
                done: Mutex::new(HashSet::new()),
            }
        }
    }

    impl IdempotencyStore for MemIdempotency {
        fn acquire(&self, key: &str, _sha: &str) -> Result<IdempotencyState, WorkerError> {
            if self.done.lock().unwrap().contains(key) {
                Ok(IdempotencyState::AlreadyCompleted)
            } else {
                Ok(IdempotencyState::New)
            }
        }

        fn mark_completed(&self, key: &str, _indexed_chunks: usize) -> Result<(), WorkerError> {
            self.done.lock().unwrap().insert(key.to_string());
            Ok(())
        }

        fn mark_failed(&self, _key: &str, _reason: &str) -> Result<(), WorkerError> {
            Ok(())
        }
    }

    struct MemBlobReader {
        reads: AtomicUsize,
    }

    impl DocumentBlobReader for MemBlobReader {
        fn read_blob(&self, _object_key: &str) -> Result<Vec<u8>, WorkerError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(b"Rust backend architecture document.".to_vec())
        }
    }

    struct StubParser;
    impl MinerUParser for StubParser {
        fn parse_document(
            &self,
            doc_id: &str,
            raw_bytes: &[u8],
            _mime: &str,
        ) -> Result<ParsedDocument, RagError> {
            Ok(ParsedDocument {
                doc_id: doc_id.to_string(),
                title: String::from("Doc"),
                pages: vec![ParsedPage {
                    page_number: 1,
                    paragraphs: vec![ParsedParagraph {
                        paragraph_index: 1,
                        text: String::from_utf8_lossy(raw_bytes).to_string(),
                        section_heading: None,
                    }],
                }],
            })
        }
    }

    struct StubEmbedder;
    impl HybridEmbedder for StubEmbedder {
        fn embed_dense(&self, _text: &str) -> Result<Vec<f32>, RagError> {
            Ok(vec![1.0, 0.0])
        }
        fn embed_sparse(&self, _text: &str) -> Result<SparseVector, RagError> {
            let mut m = BTreeMap::new();
            m.insert(1, 1.0);
            Ok(m)
        }
    }

    struct StubMilvus {
        upserts: AtomicUsize,
    }
    impl MilvusHybridStore for StubMilvus {
        fn upsert_chunks(
            &self,
            _kb: &str,
            _p: &[ParentChunk],
            c: &[IndexedChildChunk],
        ) -> Result<usize, RagError> {
            self.upserts.fetch_add(1, Ordering::SeqCst);
            Ok(c.len())
        }
        fn search_dense(&self, _: &str, _: &[f32], _: usize) -> Result<Vec<VectorHit>, RagError> {
            Ok(vec![])
        }
        fn search_sparse(
            &self,
            _: &str,
            _: &SparseVector,
            _: usize,
        ) -> Result<Vec<VectorHit>, RagError> {
            Ok(vec![])
        }
        fn get_parents(
            &self,
            _: &str,
            _: &[String],
        ) -> Result<HashMap<String, ParentChunk>, RagError> {
            Ok(HashMap::new())
        }
    }

    struct StubReranker;
    impl Reranker for StubReranker {
        fn rerank(
            &self,
            _: &str,
            _: &[RerankCandidate],
            _: usize,
        ) -> Result<Vec<RerankedScore>, RagError> {
            Ok(vec![])
        }
    }

    #[test]
    fn knowledge_ingest_worker_is_idempotent() {
        let idem = MemIdempotency::new();
        let blobs = MemBlobReader {
            reads: AtomicUsize::new(0),
        };
        let milvus = StubMilvus {
            upserts: AtomicUsize::new(0),
        };
        let rag = HybridRagPipeline::new(
            HybridRagConfig::default(),
            &StubEmbedder,
            &milvus,
            &StubReranker,
        );
        let chunker = ParentChildChunker::new(ChunkerConfig::default()).unwrap();
        let worker = KnowledgeIngestWorker::new(
            &idem,
            &blobs,
            &StubParser,
            &chunker,
            &DefaultContextSummarizer,
            &rag,
        );
        assert_eq!(worker.queue_name(), QUEUE_KNOWLEDGE_INGEST);

        let delivery = Delivery {
            delivery_tag: 1,
            message_id: String::from("m1"),
            redelivered: false,
            payload: KnowledgeIngestJob {
                idempotency_key: String::from("ingest:doc1:v1"),
                kb_id: String::from("kb1"),
                doc_id: String::from("doc1"),
                mime_type: String::from("text/plain"),
                object_key: String::from("uploads/doc1.txt"),
                content_sha256: String::from("abc123"),
            },
        };

        assert_eq!(worker.handle(&delivery), AckAction::Ack);
        assert_eq!(blobs.reads.load(Ordering::SeqCst), 1);
        assert_eq!(milvus.upserts.load(Ordering::SeqCst), 1);

        // Redelivered duplicate job: Ack immediately with 0 extra reads/upserts.
        assert_eq!(worker.handle(&delivery), AckAction::Ack);
        assert_eq!(blobs.reads.load(Ordering::SeqCst), 1);
        assert_eq!(milvus.upserts.load(Ordering::SeqCst), 1);
    }

    // --- Compliance worker tests ---
    struct KeywordCompliance;
    impl ComplianceEvaluator for KeywordCompliance {
        fn evaluate(&self, text: &str) -> Result<ComplianceVerdict, WorkerError> {
            if text.contains("FORBIDDEN") {
                Ok(ComplianceVerdict::Violation(ComplianceViolation {
                    rule_id: String::from("R-100"),
                    category: String::from("safety"),
                    reason: String::from("matched forbidden term"),
                }))
            } else {
                Ok(ComplianceVerdict::Pass)
            }
        }
    }

    struct SpyStatusStore {
        writes: AtomicUsize,
    }
    impl ComplianceStatusStore for SpyStatusStore {
        fn atomic_mark_violation(
            &self,
            _message_id: &str,
            _session_id: &str,
            _violation: &ComplianceViolation,
        ) -> Result<(), WorkerError> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    struct SpyRedisStreams {
        events: Mutex<Vec<(String, Vec<(String, String)>)>>,
    }
    impl RedisStreamPublisher for SpyRedisStreams {
        fn xadd(
            &self,
            stream: &str,
            fields: &[(String, String)],
        ) -> Result<String, WorkerError> {
            self.events
                .lock()
                .unwrap()
                .push((stream.to_string(), fields.to_vec()));
            Ok(String::from("1700000000000-0"))
        }
    }

    #[test]
    fn compliance_worker_zero_writes_on_pass_and_skips_voice_by_default() {
        let store = SpyStatusStore {
            writes: AtomicUsize::new(0),
        };
        let redis = SpyRedisStreams {
            events: Mutex::new(Vec::new()),
        };
        let worker = ChatComplianceWorker::new(
            ComplianceWorkerConfig::default(),
            &KeywordCompliance,
            &store,
            &redis,
        );
        assert_eq!(worker.queue_name(), QUEUE_CHAT_COMPLIANCE);

        // 1. Voice message with forbidden text is skipped by default (0 writes, 0 events).
        let voice_delivery = Delivery {
            delivery_tag: 1,
            message_id: String::from("v1"),
            redelivered: false,
            payload: ComplianceCheckJob {
                message_id: String::from("msg_v1"),
                session_id: String::from("s1"),
                user_id: String::from("u1"),
                channel: ChatChannel::Voice,
                text: String::from("FORBIDDEN in voice"),
            },
        };
        assert_eq!(worker.handle(&voice_delivery), AckAction::Ack);
        assert_eq!(store.writes.load(Ordering::SeqCst), 0);
        assert!(redis.events.lock().unwrap().is_empty());

        // 2. Passing text message performs 0 DB writes and 0 Redis publishes.
        let pass_delivery = Delivery {
            delivery_tag: 2,
            message_id: String::from("c1"),
            redelivered: false,
            payload: ComplianceCheckJob {
                message_id: String::from("msg_1"),
                session_id: String::from("s1"),
                user_id: String::from("u1"),
                channel: ChatChannel::Text,
                text: String::from("Normal helpful message"),
            },
        };
        assert_eq!(worker.handle(&pass_delivery), AckAction::Ack);
        assert_eq!(store.writes.load(Ordering::SeqCst), 0);
        assert!(redis.events.lock().unwrap().is_empty());

        // 3. Violating text message atomically updates DB and pushes Redis Stream `compliance_violation`.
        let bad_delivery = Delivery {
            delivery_tag: 3,
            message_id: String::from("c2"),
            redelivered: false,
            payload: ComplianceCheckJob {
                message_id: String::from("msg_2"),
                session_id: String::from("s1"),
                user_id: String::from("u1"),
                channel: ChatChannel::Text,
                text: String::from("Contains FORBIDDEN content"),
            },
        };
        assert_eq!(worker.handle(&bad_delivery), AckAction::Ack);
        assert_eq!(store.writes.load(Ordering::SeqCst), 1);
        let events = redis.events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, REDIS_STREAM_COMPLIANCE_VIOLATION);
    }

    // --- Memory extract & <30ms recall tests ---
    struct SimpleMemoryExtractor;
    impl MemoryExtractor for SimpleMemoryExtractor {
        fn extract(&self, job: &MemoryExtractJob) -> Result<Vec<UserMemoryItem>, WorkerError> {
            Ok(vec![UserMemoryItem {
                memory_id: format!("mem:{}", job.turn_id),
                user_id: job.user_id.clone(),
                fact: format!("User prefers Rust and {}", job.user_message),
                tags: vec![String::from("rust"), String::from("backend")],
                importance: 8,
                updated_at_ms: job.timestamp_ms,
            }])
        }
    }

    struct InMemUserMemoryStore {
        data: Mutex<HashMap<String, Vec<UserMemoryItem>>>,
    }
    impl InMemUserMemoryStore {
        fn new() -> Self {
            Self {
                data: Mutex::new(HashMap::new()),
            }
        }
    }
    impl UserMemoryStore for InMemUserMemoryStore {
        fn upsert_memories(
            &self,
            user_id: &str,
            items: &[UserMemoryItem],
        ) -> Result<usize, WorkerError> {
            let mut guard = self.data.lock().unwrap();
            let list = guard.entry(user_id.to_string()).or_default();
            list.extend(items.iter().cloned());
            Ok(items.len())
        }

        fn list_user_memories(&self, user_id: &str) -> Result<Vec<UserMemoryItem>, WorkerError> {
            Ok(self
                .data
                .lock()
                .unwrap()
                .get(user_id)
                .cloned()
                .unwrap_or_default())
        }
    }

    #[test]
    fn memory_extract_and_sub_30ms_recall_injector() {
        let store = InMemUserMemoryStore::new();
        let injector = FastMemoryRecallInjector::with_default_30ms_budget();
        let worker = MemoryExtractWorker::new(&SimpleMemoryExtractor, &store, Some(&injector));
        assert_eq!(worker.queue_name(), QUEUE_MEMORY_EXTRACT);

        let delivery = Delivery {
            delivery_tag: 10,
            message_id: String::from("me1"),
            redelivered: false,
            payload: MemoryExtractJob {
                session_id: String::from("s1"),
                user_id: String::from("u42"),
                turn_id: String::from("t1"),
                user_message: String::from("zero-dependency crates"),
                assistant_message: String::from("Noted!"),
                timestamp_ms: 1_700_000_000_000,
            },
        };

        assert_eq!(worker.handle(&delivery), AckAction::Ack);

        let injection = injector.recall_and_format("u42", "Rust backend", 3, Some(&store));
        assert!(injection.within_budget);
        assert!(injection.elapsed < Duration::from_millis(30));
        assert_eq!(injection.items.len(), 1);
        assert!(injection.prompt_block.contains("User prefers Rust"));
    }
}
