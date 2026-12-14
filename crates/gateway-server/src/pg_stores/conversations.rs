//! PostgreSQL repository for `conversation.threads` and `conversation.messages`.

use crate::conversations::{
    ComplianceStatus, Conversation, ConversationError, ConversationStore, HitlDecision, HitlRecord,
    MessageRecord, ToolCallRecord,
};
use crate::pg::{pg_quote, PgClient, PgRow};

use super::parse_pg_user_id;

/// Real PostgreSQL `conversation.threads` + `conversation.messages` store.
pub struct PgConversationStore {
    pg: PgClient,
}

impl PgConversationStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    fn row_to_conv(row: &PgRow) -> Conversation {
        Conversation {
            id: row.get_str("id"),
            user_id: row.get_str("user_id"),
            title: row.get_str("title"),
            model_id: row.get_str("model_id"),
            pinned_at: row.get_u64("pinned_epoch"),
            compliance_status: ComplianceStatus::Pending,
            compliance_version: 1,
            compliance_reason: None,
            created_at: row.get_u64("created_epoch").unwrap_or(0),
            updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        }
    }
}

impl ConversationStore for PgConversationStore {
    fn create(&self, conv: Conversation) -> Conversation {
        let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
        let title = if conv.title.trim().is_empty() {
            "新会话"
        } else {
            conv.title.trim()
        };
        let sql = format!(
            "INSERT INTO conversation.threads (user_id, title, title_source) \
             VALUES ({}, {}, 'user') \
             RETURNING id::text AS id, user_id::text AS user_id, title, ''::text AS model_id, \
             EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            uid,
            pg_quote(title),
        );
        match self.pg.query(&sql).ok().and_then(|r| r.into_iter().next()) {
            Some(row) => {
                let mut c = Self::row_to_conv(&row);
                c.model_id = conv.model_id;
                c
            }
            None => conv,
        }
    }

    fn get(&self, id: &str) -> Option<Conversation> {
        let sql = format!(
            "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.id::text = {} LIMIT 1",
            pg_quote(id),
        );
        self.pg.query(&sql).ok()?.first().map(Self::row_to_conv)
    }

    fn list_by_user(&self, user_id: &str) -> Vec<Conversation> {
        let uid = match parse_pg_user_id(user_id) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        let sql = format!(
            "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.user_id = {} \
             ORDER BY t.pinned_at DESC NULLS LAST, t.updated_at DESC",
            uid
        );
        self.pg
            .query(&sql)
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_conv)
            .collect()
    }

    fn update_title(&self, id: &str, title: String, _updated_at: u64) -> Option<Conversation> {
        let sql = format!(
            "UPDATE conversation.threads SET title = {}, title_source = 'user', updated_at = now() WHERE id::text = {}",
            pg_quote(title.trim()),
            pg_quote(id),
        );
        let _ = self.pg.execute(&sql);
        self.get(id)
    }

    fn set_pinned(&self, id: &str, pinned_at: Option<u64>, _updated_at: u64) -> Option<Conversation> {
        let pin_expr = if pinned_at.is_some() { "now()" } else { "NULL" };
        let sql = format!(
            "UPDATE conversation.threads SET pinned_at = {}, updated_at = now() WHERE id::text = {}",
            pin_expr,
            pg_quote(id),
        );
        let _ = self.pg.execute(&sql);
        self.get(id)
    }

    fn delete(&self, id: &str) -> bool {
        let sql = format!(
            "DELETE FROM conversation.messages WHERE thread_id::text = {}; \
             DELETE FROM conversation.threads WHERE id::text = {};",
            pg_quote(id),
            pg_quote(id),
        );
        self.pg.execute(&sql).is_ok()
    }

    fn atomic_update_compliance_status(
        &self,
        id: &str,
        _expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        let mut c = self
            .get(id)
            .ok_or_else(|| ConversationError::NotFound(id.to_string()))?;
        c.compliance_status = new_status;
        c.compliance_version += 1;
        c.compliance_reason = reason;
        Ok(c)
    }

    fn append_message(&self, msg: MessageRecord) {
        if let Some(conv) = self.get(&msg.conversation_id) {
            let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
            let sql = format!(
                "WITH next_seq AS (\
                    SELECT COALESCE(MAX(seq), 0) + 1 AS s FROM conversation.messages WHERE thread_id = {}::uuid\
                ) INSERT INTO conversation.messages (thread_id, user_id, seq, role, content) \
                SELECT {}::uuid, {}, s, {}, {} FROM next_seq; \
                UPDATE conversation.threads SET updated_at = now() WHERE id = {}::uuid;",
                pg_quote(&msg.conversation_id),
                pg_quote(&msg.conversation_id),
                uid,
                pg_quote(&msg.role),
                pg_quote(&msg.content),
                pg_quote(&msg.conversation_id),
            );
            let _ = self.pg.execute(&sql);
        }
    }

    fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        let sql = format!(
            "SELECT id::text AS id, thread_id::text AS thread_id, role, content, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.messages WHERE thread_id::text = {} \
             ORDER BY seq ASC, created_at ASC",
            pg_quote(conversation_id),
        );
        self.pg
            .query(&sql)
            .unwrap_or_default()
            .iter()
            .map(|r| MessageRecord {
                id: r.get_str("id"),
                conversation_id: r.get_str("thread_id"),
                role: r.get_str("role"),
                content: r.get_str("content"),
                created_at: r.get_u64("created_epoch").unwrap_or(0),
            })
            .collect()
    }

    fn append_tool_call(&self, _call: ToolCallRecord) {}

    fn list_tool_calls(&self, _conversation_id: &str) -> Vec<ToolCallRecord> {
        Vec::new()
    }

    fn append_hitl(&self, _hitl: HitlRecord) {}

    fn decide_hitl(
        &self,
        _conversation_id: &str,
        _hitl_id: &str,
        _decision: HitlDecision,
        _decided_by: String,
        _decided_at: u64,
    ) -> Option<HitlRecord> {
        None
    }

    fn list_hitl(&self, _conversation_id: &str) -> Vec<HitlRecord> {
        Vec::new()
    }
}
