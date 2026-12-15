//! Conversations CRUD (`pinned_at` pinned-first ordering), plaintext messages / tool calls / HITL
//! queries, and lock-free atomic `compliance_status` updates (eliminating RunGate Checkpoint write locks).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, RwLock};

use crate::crypto::unix_now_secs;
use crate::json::{json_opt_string, json_string};
use crate::streams::EventStreamHub;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ComplianceStatus {
    Pending = 0,
    Clean = 1,
    Flagged = 2,
    Blocked = 3,
}

impl ComplianceStatus {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => ComplianceStatus::Clean,
            2 => ComplianceStatus::Flagged,
            3 => ComplianceStatus::Blocked,
            _ => ComplianceStatus::Pending,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ComplianceStatus::Pending => "pending",
            ComplianceStatus::Clean => "clean",
            ComplianceStatus::Flagged => "flagged",
            ComplianceStatus::Blocked => "blocked",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(ComplianceStatus::Pending),
            "clean" => Some(ComplianceStatus::Clean),
            "flagged" => Some(ComplianceStatus::Flagged),
            "blocked" => Some(ComplianceStatus::Blocked),
            _ => None,
        }
    }

    pub fn is_violation(&self) -> bool {
        matches!(self, ComplianceStatus::Flagged | ComplianceStatus::Blocked)
    }
}

/// Lock-free atomic compliance state slot per conversation.
/// Replaces the legacy `RunGate` checkpoint write-lock: concurrent compliance workers
/// update status & monotonic version via atomic CAS without blocking conversation reads/writes.
pub struct AtomicComplianceSlot {
    status: AtomicU8,
    version: AtomicU64,
}

impl AtomicComplianceSlot {
    pub fn new(initial: ComplianceStatus) -> Self {
        Self {
            status: AtomicU8::new(initial as u8),
            version: AtomicU64::new(1),
        }
    }

    pub fn load(&self) -> (ComplianceStatus, u64) {
        let ver = self.version.load(Ordering::Acquire);
        let st = ComplianceStatus::from_u8(self.status.load(Ordering::Acquire));
        (st, ver)
    }

    /// Lock-free atomic status update (supports optional expected status CAS guard).
    pub fn atomic_update(
        &self,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
    ) -> Result<(ComplianceStatus, u64), ComplianceStatus> {
        match expected {
            Some(exp) => {
                self.status
                    .compare_exchange(
                        exp as u8,
                        new_status as u8,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .map_err(ComplianceStatus::from_u8)?;
            }
            None => {
                self.status.store(new_status as u8, Ordering::Release);
            }
        }
        let ver = self.version.fetch_add(1, Ordering::AcqRel) + 1;
        Ok((new_status, ver))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub user_id: String,
    pub title: String,
    pub model_id: String,
    pub pinned_at: Option<u64>,
    pub compliance_status: ComplianceStatus,
    pub compliance_reason: Option<String>,
    pub compliance_version: u64,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRecord {
    pub id: String,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallRecord {
    pub id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub result_json: Option<String>,
    pub status: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitlDecision {
    Pending,
    Approved,
    Rejected,
}

impl HitlDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            HitlDecision::Pending => "pending",
            HitlDecision::Approved => "approved",
            HitlDecision::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitlRecord {
    pub id: String,
    pub conversation_id: String,
    pub tool_call_id: String,
    pub prompt: String,
    pub decision: HitlDecision,
    pub decided_by: Option<String>,
    pub created_at: u64,
    pub decided_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationError {
    NotFound(String),
    Forbidden,
    ComplianceCasConflict {
        expected: ComplianceStatus,
        actual: ComplianceStatus,
    },
}

impl fmt::Display for ConversationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConversationError::NotFound(id) => write!(f, "conversation not found: {}", id),
            ConversationError::Forbidden => write!(f, "forbidden conversation access"),
            ConversationError::ComplianceCasConflict { expected, actual } => write!(
                f,
                "compliance CAS conflict: expected {}, actual {}",
                expected.as_str(),
                actual.as_str()
            ),
        }
    }
}

impl std::error::Error for ConversationError {}

/// PostgreSQL repository abstraction for conversations, messages, tool calls, and HITL records.
#[async_trait::async_trait]
pub trait ConversationStore: Send + Sync {
    async fn create(&self, conv: Conversation) -> Conversation;
    async fn get(&self, id: &str) -> Option<Conversation>;
    async fn list_by_user(&self, user_id: &str) -> Vec<Conversation>;
    async fn update_title(&self, id: &str, title: String, updated_at: u64) -> Option<Conversation>;
    async fn set_pinned(
        &self,
        id: &str,
        pinned_at: Option<u64>,
        updated_at: u64,
    ) -> Option<Conversation>;
    async fn delete(&self, id: &str) -> bool;

    /// Lock-free atomic compliance status update (zero write-lock on conversation checkpoint).
    async fn atomic_update_compliance_status(
        &self,
        id: &str,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError>;

    async fn append_message(&self, msg: MessageRecord);
    async fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord>;

    async fn append_tool_call(&self, call: ToolCallRecord);
    async fn list_tool_calls(&self, conversation_id: &str) -> Vec<ToolCallRecord>;

    async fn append_hitl(&self, hitl: HitlRecord);
    async fn decide_hitl(
        &self,
        conversation_id: &str,
        hitl_id: &str,
        decision: HitlDecision,
        decided_by: String,
        decided_at: u64,
    ) -> Option<HitlRecord>;
    async fn list_hitl(&self, conversation_id: &str) -> Vec<HitlRecord>;
}

/// Thread-safe in-memory conversation store with lock-free per-conversation compliance slots.
pub struct InMemoryConversationStore {
    conversations: RwLock<BTreeMap<String, Conversation>>,
    compliance_slots: RwLock<BTreeMap<String, Arc<AtomicComplianceSlot>>>,
    compliance_reasons: RwLock<BTreeMap<String, Option<String>>>,
    messages: RwLock<BTreeMap<String, Vec<MessageRecord>>>,
    tool_calls: RwLock<BTreeMap<String, Vec<ToolCallRecord>>>,
    hitl_records: RwLock<BTreeMap<String, Vec<HitlRecord>>>,
}

impl InMemoryConversationStore {
    pub fn new() -> Self {
        Self {
            conversations: RwLock::new(BTreeMap::new()),
            compliance_slots: RwLock::new(BTreeMap::new()),
            compliance_reasons: RwLock::new(BTreeMap::new()),
            messages: RwLock::new(BTreeMap::new()),
            tool_calls: RwLock::new(BTreeMap::new()),
            hitl_records: RwLock::new(BTreeMap::new()),
        }
    }

    fn hydrate_compliance(&self, mut conv: Conversation) -> Conversation {
        if let Some(slot) = self
            .compliance_slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&conv.id)
        {
            let (st, ver) = slot.load();
            conv.compliance_status = st;
            conv.compliance_version = ver;
        }
        if let Some(reason) = self
            .compliance_reasons
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&conv.id)
        {
            conv.compliance_reason = reason.clone();
        }
        conv
    }
}

impl Default for InMemoryConversationStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl ConversationStore for InMemoryConversationStore {
    async fn create(&self, conv: Conversation) -> Conversation {
        let id = conv.id.clone();
        let initial_status = conv.compliance_status;
        self.compliance_slots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), Arc::new(AtomicComplianceSlot::new(initial_status)));
        self.compliance_reasons
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), conv.compliance_reason.clone());
        self.conversations
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, conv.clone());
        conv
    }

    async fn get(&self, id: &str) -> Option<Conversation> {
        let conv = self
            .conversations
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()?;
        Some(self.hydrate_compliance(conv))
    }

    async fn list_by_user(&self, user_id: &str) -> Vec<Conversation> {
        let mut items: Vec<Conversation> = self
            .conversations
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|c| c.user_id == user_id)
            .cloned()
            .map(|c| self.hydrate_compliance(c))
            .collect();

        // Pinned conversations first (`pinned_at DESC NULLS LAST`), then `updated_at DESC`, then `id ASC`.
        items.sort_by(|a, b| match (a.pinned_at, b.pinned_at) {
            (Some(pa), Some(pb)) => pb
                .cmp(&pa)
                .then(b.updated_at.cmp(&a.updated_at))
                .then(a.id.cmp(&b.id)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)),
        });
        items
    }

    async fn update_title(&self, id: &str, title: String, updated_at: u64) -> Option<Conversation> {
        let mut guard = self
            .conversations
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let conv = guard.get_mut(id)?;
        conv.title = title;
        conv.updated_at = updated_at;
        let cloned = conv.clone();
        drop(guard);
        Some(self.hydrate_compliance(cloned))
    }

    async fn set_pinned(
        &self,
        id: &str,
        pinned_at: Option<u64>,
        updated_at: u64,
    ) -> Option<Conversation> {
        let mut guard = self
            .conversations
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let conv = guard.get_mut(id)?;
        conv.pinned_at = pinned_at;
        conv.updated_at = updated_at;
        let cloned = conv.clone();
        drop(guard);
        Some(self.hydrate_compliance(cloned))
    }

    async fn delete(&self, id: &str) -> bool {
        let removed = self
            .conversations
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
            .is_some();
        if removed {
            self.compliance_slots
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            self.compliance_reasons
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            self.messages
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            self.tool_calls
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            self.hitl_records
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
        }
        removed
    }

    async fn atomic_update_compliance_status(
        &self,
        id: &str,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        // Read-only lookup of the Arc<AtomicComplianceSlot>; actual mutation is lock-free atomic CAS.
        let slot = {
            self.compliance_slots
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(id)
                .cloned()
                .ok_or_else(|| ConversationError::NotFound(id.to_string()))?
        };
        if let Err(actual) = slot.atomic_update(expected, new_status) {
            return Err(ConversationError::ComplianceCasConflict {
                expected: expected.unwrap_or(ComplianceStatus::Pending),
                actual,
            });
        }
        if let Some(r) = reason {
            self.compliance_reasons
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.to_string(), Some(r));
        }
        self.get(id)
            .await
            .ok_or_else(|| ConversationError::NotFound(id.to_string()))
    }

    async fn append_message(&self, msg: MessageRecord) {
        self.messages
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(msg.conversation_id.clone())
            .or_insert_with(Vec::new)
            .push(msg);
    }

    async fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        self.messages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)
            .cloned()
            .unwrap_or_default()
    }

    async fn append_tool_call(&self, call: ToolCallRecord) {
        self.tool_calls
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(call.conversation_id.clone())
            .or_insert_with(Vec::new)
            .push(call);
    }

    async fn list_tool_calls(&self, conversation_id: &str) -> Vec<ToolCallRecord> {
        self.tool_calls
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)
            .cloned()
            .unwrap_or_default()
    }

    async fn append_hitl(&self, hitl: HitlRecord) {
        self.hitl_records
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(hitl.conversation_id.clone())
            .or_insert_with(Vec::new)
            .push(hitl);
    }

    async fn decide_hitl(
        &self,
        conversation_id: &str,
        hitl_id: &str,
        decision: HitlDecision,
        decided_by: String,
        decided_at: u64,
    ) -> Option<HitlRecord> {
        let mut guard = self.hitl_records.write().unwrap_or_else(|e| e.into_inner());
        let list = guard.get_mut(conversation_id)?;
        let item = list.iter_mut().find(|h| h.id == hitl_id)?;
        item.decision = decision;
        item.decided_by = Some(decided_by);
        item.decided_at = Some(decided_at);
        Some(item.clone())
    }

    async fn list_hitl(&self, conversation_id: &str) -> Vec<HitlRecord> {
        self.hitl_records
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)
            .cloned()
            .unwrap_or_default()
    }
}

/// Service layer coordinating conversation CRUD, message/tool/HITL reads, and compliance events.
pub struct ConversationService {
    store: Arc<dyn ConversationStore>,
    streams: Arc<EventStreamHub>,
    id_seq: AtomicU64,
}

impl ConversationService {
    pub fn new(store: Arc<dyn ConversationStore>, streams: Arc<EventStreamHub>) -> Self {
        Self {
            store,
            streams,
            id_seq: AtomicU64::new(1),
        }
    }

    pub async fn create_conversation(
        &self,
        user_id: &str,
        title: &str,
        model_id: &str,
        now_override: Option<u64>,
    ) -> Conversation {
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let now = now_override.unwrap_or_else(unix_now_secs);
        let conv = Conversation {
            id: format!("conv_{:06}", seq),
            user_id: user_id.to_string(),
            title: title.to_string(),
            model_id: model_id.to_string(),
            pinned_at: None,
            compliance_status: ComplianceStatus::Pending,
            compliance_reason: None,
            compliance_version: 1,
            created_at: now,
            updated_at: now,
        };
        self.store.create(conv).await
    }

    pub async fn get_conversation_for_user(
        &self,
        conversation_id: &str,
        user_id: &str,
        is_admin: bool,
    ) -> Result<Conversation, ConversationError> {
        let conv = self
            .store
            .get(conversation_id)
            .await
            .ok_or_else(|| ConversationError::NotFound(conversation_id.to_string()))?;
        if !is_admin && conv.user_id != user_id {
            return Err(ConversationError::Forbidden);
        }
        Ok(conv)
    }

    pub async fn list_conversations(&self, user_id: &str) -> Vec<Conversation> {
        self.store.list_by_user(user_id).await
    }

    pub async fn pin_conversation(
        &self,
        conversation_id: &str,
        user_id: &str,
        pinned: bool,
        now_override: Option<u64>,
    ) -> Result<Conversation, ConversationError> {
        self.get_conversation_for_user(conversation_id, user_id, false)
            .await?;
        let now = now_override.unwrap_or_else(unix_now_secs);
        let pinned_at = if pinned { Some(now) } else { None };
        self.store
            .set_pinned(conversation_id, pinned_at, now)
            .await
            .ok_or_else(|| ConversationError::NotFound(conversation_id.to_string()))
    }

    pub async fn rename_conversation(
        &self,
        conversation_id: &str,
        user_id: &str,
        new_title: &str,
    ) -> Result<Conversation, ConversationError> {
        self.get_conversation_for_user(conversation_id, user_id, false)
            .await?;
        self.store
            .update_title(conversation_id, new_title.to_string(), unix_now_secs())
            .await
            .ok_or_else(|| ConversationError::NotFound(conversation_id.to_string()))
    }

    pub async fn delete_conversation(
        &self,
        conversation_id: &str,
        user_id: &str,
        is_admin: bool,
    ) -> Result<(), ConversationError> {
        self.get_conversation_for_user(conversation_id, user_id, is_admin)
            .await?;
        if self.store.delete(conversation_id).await {
            Ok(())
        } else {
            Err(ConversationError::NotFound(conversation_id.to_string()))
        }
    }

    /// Lock-free atomic update of `compliance_status`. Emits `compliance_violation` to
    /// `EventStreamHub` automatically when transitioning into `Flagged` or `Blocked`.
    pub async fn update_compliance_status(
        &self,
        conversation_id: &str,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        let updated = self
            .store
            .atomic_update_compliance_status(conversation_id, expected, new_status, reason.clone())
            .await?;
        if new_status.is_violation() {
            let payload = format!(
                r#"{{"conversation_id":{},"status":{},"version":{},"reason":{}}}"#,
                json_string(&updated.id),
                json_string(updated.compliance_status.as_str()),
                updated.compliance_version,
                json_opt_string(updated.compliance_reason.as_deref()),
            );
            let _ = self
                .streams
                .publish_compliance_violation(&updated.id, payload)
                .await;
        }
        Ok(updated)
    }

    pub async fn add_message(
        &self,
        conversation_id: &str,
        role: &str,
        content: &str,
    ) -> Result<MessageRecord, ConversationError> {
        if self.store.get(conversation_id).await.is_none() {
            return Err(ConversationError::NotFound(conversation_id.to_string()));
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let msg = MessageRecord {
            id: format!("msg_{:06}", seq),
            conversation_id: conversation_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            created_at: unix_now_secs(),
        };
        self.store.append_message(msg.clone()).await;
        Ok(msg)
    }

    pub async fn add_tool_call(
        &self,
        conversation_id: &str,
        message_id: &str,
        tool_name: &str,
        arguments_json: &str,
        result_json: Option<String>,
        status: &str,
    ) -> Result<ToolCallRecord, ConversationError> {
        if self.store.get(conversation_id).await.is_none() {
            return Err(ConversationError::NotFound(conversation_id.to_string()));
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let call = ToolCallRecord {
            id: format!("tc_{:06}", seq),
            conversation_id: conversation_id.to_string(),
            message_id: message_id.to_string(),
            tool_name: tool_name.to_string(),
            arguments_json: arguments_json.to_string(),
            result_json,
            status: status.to_string(),
            created_at: unix_now_secs(),
        };
        self.store.append_tool_call(call.clone()).await;
        Ok(call)
    }

    pub async fn add_hitl_request(
        &self,
        conversation_id: &str,
        tool_call_id: &str,
        prompt: &str,
    ) -> Result<HitlRecord, ConversationError> {
        if self.store.get(conversation_id).await.is_none() {
            return Err(ConversationError::NotFound(conversation_id.to_string()));
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let rec = HitlRecord {
            id: format!("hitl_{:06}", seq),
            conversation_id: conversation_id.to_string(),
            tool_call_id: tool_call_id.to_string(),
            prompt: prompt.to_string(),
            decision: HitlDecision::Pending,
            decided_by: None,
            created_at: unix_now_secs(),
            decided_at: None,
        };
        self.store.append_hitl(rec.clone()).await;
        Ok(rec)
    }

    pub async fn resolve_hitl(
        &self,
        conversation_id: &str,
        hitl_id: &str,
        decision: HitlDecision,
        decided_by: &str,
    ) -> Result<HitlRecord, ConversationError> {
        self.store
            .decide_hitl(
                conversation_id,
                hitl_id,
                decision,
                decided_by.to_string(),
                unix_now_secs(),
            )
            .await
            .ok_or_else(|| ConversationError::NotFound(hitl_id.to_string()))
    }

    pub async fn get_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        self.store.list_messages(conversation_id).await
    }

    pub async fn get_tool_calls(&self, conversation_id: &str) -> Vec<ToolCallRecord> {
        self.store.list_tool_calls(conversation_id).await
    }

    pub async fn get_hitl_records(&self, conversation_id: &str) -> Vec<HitlRecord> {
        self.store.list_hitl(conversation_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::streams::{EventKind, InMemoryRedisStreamBackend};

    #[tokio::test]
    async fn pinned_ordering_and_plaintext_history_queries() {
        let store = Arc::new(InMemoryConversationStore::new());
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            100,
        ));
        let svc = ConversationService::new(store, streams);

        let c1 = svc
            .create_conversation("u1", "Old Chat", "deepseek-v3", Some(100))
            .await;
        let c2 = svc
            .create_conversation("u1", "Mid Chat", "deepseek-v3", Some(200))
            .await;
        let c3 = svc
            .create_conversation("u1", "New Chat", "deepseek-v3", Some(300))
            .await;

        // Pin c1 at t=400, c2 at t=500 => order must be [c2, c1, c3]
        svc.pin_conversation(&c1.id, "u1", true, Some(400))
            .await
            .unwrap();
        svc.pin_conversation(&c2.id, "u1", true, Some(500))
            .await
            .unwrap();

        let list = svc.list_conversations("u1").await;
        let ids: Vec<&str> = list.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec![c2.id.as_str(), c1.id.as_str(), c3.id.as_str()]);

        // Plaintext messages, tool calls, and HITL records
        let msg = svc.add_message(&c1.id, "user", "Run SQL audit").await.unwrap();
        let tc = svc
            .add_tool_call(
                &c1.id,
                &msg.id,
                "sql_query",
                r#"{"sql":"SELECT 1"}"#,
                Some(r#"{"rows":1}"#.to_string()),
                "completed",
            )
            .await
            .unwrap();
        let hitl = svc
            .add_hitl_request(&c1.id, &tc.id, "Approve production query?")
            .await
            .unwrap();
        let decided = svc
            .resolve_hitl(&c1.id, &hitl.id, HitlDecision::Approved, "admin_1")
            .await
            .unwrap();
        assert_eq!(decided.decision, HitlDecision::Approved);
        assert_eq!(svc.get_messages(&c1.id).await.len(), 1);
        assert_eq!(svc.get_tool_calls(&c1.id).await.len(), 1);
        assert_eq!(
            svc.get_hitl_records(&c1.id).await[0].decision,
            HitlDecision::Approved
        );
    }

    #[tokio::test]
    async fn lock_free_atomic_compliance_update_and_stream_event() {
        let store = Arc::new(InMemoryConversationStore::new());
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            100,
        ));
        let svc = Arc::new(ConversationService::new(store, streams.clone()));
        let conv = svc
            .create_conversation("u1", "Audit Chat", "gpt-4o", Some(100))
            .await;

        // CAS mismatch fails cleanly without locking
        let err = svc
            .update_compliance_status(
                &conv.id,
                Some(ComplianceStatus::Clean),
                ComplianceStatus::Blocked,
                Some("mismatch".to_string()),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            ConversationError::ComplianceCasConflict {
                expected: ComplianceStatus::Clean,
                actual: ComplianceStatus::Pending
            }
        ));

        // CAS match Pending -> Blocked succeeds and publishes compliance_violation
        let updated = svc
            .update_compliance_status(
                &conv.id,
                Some(ComplianceStatus::Pending),
                ComplianceStatus::Blocked,
                Some("PII leak detected".to_string()),
            )
            .await
            .unwrap();
        assert_eq!(updated.compliance_status, ComplianceStatus::Blocked);
        assert_eq!(updated.compliance_version, 2);

        let events = streams
            .replay_from(&EventStreamHub::chat_stream_key(&conv.id), None, 10)
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, EventKind::ComplianceViolation);
        assert!(events[0].data_json.contains("PII leak detected"));
    }
}
