//! Conversations CRUD (`pinned_at` pinned-first ordering), plaintext messages / tool calls / HITL
//! queries, and lock-free atomic `compliance_status` updates (eliminating RunGate Checkpoint write locks).

use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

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
    pub reasoning_content: Option<String>,
    pub model_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub compliance_status: ComplianceStatus,
    pub compliance_reason: Option<String>,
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

    async fn append_message(&self, msg: MessageRecord) -> Option<String>;
    async fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord>;
    async fn list_recent_messages(&self, conversation_id: &str, limit: usize)
        -> Vec<MessageRecord>;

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
        self.add_message_rich(conversation_id, role, content, None, None, None)
            .await
    }

    pub async fn add_message_rich(
        &self,
        conversation_id: &str,
        role: &str,
        content: &str,
        reasoning_content: Option<&str>,
        model_id: Option<&str>,
        duration_ms: Option<u64>,
    ) -> Result<MessageRecord, ConversationError> {
        if self.store.get(conversation_id).await.is_none() {
            return Err(ConversationError::NotFound(conversation_id.to_string()));
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let mut msg = MessageRecord {
            id: format!("msg_{:06}", seq),
            conversation_id: conversation_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            reasoning_content: reasoning_content
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            model_id: model_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            duration_ms,
            compliance_status: ComplianceStatus::Pending,
            compliance_reason: None,
            created_at: unix_now_secs(),
        };
        if let Some(real_id) = self.store.append_message(msg.clone()).await {
            msg.id = real_id;
        }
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

    pub async fn get_recent_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Vec<MessageRecord> {
        self.store.list_recent_messages(conversation_id, limit).await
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

    #[test]
    fn atomic_compliance_slot_cas_transitions_and_versions() {
        let slot = AtomicComplianceSlot::new(ComplianceStatus::Pending);
        assert_eq!(slot.load(), (ComplianceStatus::Pending, 1));
        let (st, v2) = slot
            .atomic_update(Some(ComplianceStatus::Pending), ComplianceStatus::Flagged)
            .expect("pending -> flagged");
        assert_eq!((st, v2), (ComplianceStatus::Flagged, 2));
        assert_eq!(slot.load(), (ComplianceStatus::Flagged, 2));
        assert!(slot
            .atomic_update(Some(ComplianceStatus::Pending), ComplianceStatus::Blocked)
            .is_err());
    }
}
