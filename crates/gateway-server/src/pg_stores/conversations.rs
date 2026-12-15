//! PostgreSQL repository for `conversation.threads` and `conversation.messages`.

use crate::conversations::{
    ComplianceStatus, Conversation, ConversationError, ConversationStore, HitlDecision, HitlRecord,
    MessageRecord, ToolCallRecord,
};
use crate::pg::{PgClient, PgRow};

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

#[async_trait::async_trait]
impl ConversationStore for PgConversationStore {
    async fn create(&self, conv: Conversation) -> Conversation {
        let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
        let title = if conv.title.trim().is_empty() {
            "新会话"
        } else {
            conv.title.trim()
        };
        let sql = "INSERT INTO conversation.threads (user_id, title, title_source) \
             VALUES ($1, $2, 'user') \
             RETURNING id::text AS id, user_id::text AS user_id, title, ''::text AS model_id, \
             EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        match self
            .pg
            .query_params(sql, &[&uid, &title])
            .await
            .ok()
            .and_then(|r| r.into_iter().next())
        {
            Some(row) => {
                let mut c = Self::row_to_conv(&row);
                c.model_id = conv.model_id;
                c
            }
            None => conv,
        }
    }

    async fn get(&self, id: &str) -> Option<Conversation> {
        let sql = "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.id::text = $1 LIMIT 1";
        self.pg
            .query_params(sql, &[&id])
            .await
            .ok()?
            .first()
            .map(Self::row_to_conv)
    }

    async fn list_by_user(&self, user_id: &str) -> Vec<Conversation> {
        let uid = match parse_pg_user_id(user_id) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        let sql = "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.user_id = $1 \
             ORDER BY t.pinned_at DESC NULLS LAST, t.updated_at DESC";
        self.pg
            .query_params(sql, &[&uid])
            .await
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_conv)
            .collect()
    }

    async fn update_title(&self, id: &str, title: String, _updated_at: u64) -> Option<Conversation> {
        let title_trimmed = title.trim();
        let sql = "UPDATE conversation.threads SET title = $1, title_source = 'user', updated_at = now() WHERE id::text = $2";
        let _ = self.pg.execute_params(sql, &[&title_trimmed, &id]).await;
        self.get(id).await
    }

    async fn set_pinned(&self, id: &str, pinned_at: Option<u64>, _updated_at: u64) -> Option<Conversation> {
        let sql = if pinned_at.is_some() {
            "UPDATE conversation.threads SET pinned_at = now(), updated_at = now() WHERE id::text = $1"
        } else {
            "UPDATE conversation.threads SET pinned_at = NULL, updated_at = now() WHERE id::text = $1"
        };
        let _ = self.pg.execute_params(sql, &[&id]).await;
        self.get(id).await
    }

    async fn delete(&self, id: &str) -> bool {
        let ok_msgs = self
            .pg
            .execute_params(
                "DELETE FROM conversation.messages WHERE thread_id::text = $1",
                &[&id],
            )
            .await
            .is_ok();
        let ok_thread = self
            .pg
            .execute_params(
                "DELETE FROM conversation.threads WHERE id::text = $1",
                &[&id],
            )
            .await
            .is_ok();
        ok_msgs && ok_thread
    }

    async fn atomic_update_compliance_status(
        &self,
        id: &str,
        _expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        let mut c = self
            .get(id)
            .await
            .ok_or_else(|| ConversationError::NotFound(id.to_string()))?;
        c.compliance_status = new_status;
        c.compliance_version += 1;
        c.compliance_reason = reason;
        Ok(c)
    }

    async fn append_message(&self, msg: MessageRecord) {
        if let Some(conv) = self.get(&msg.conversation_id).await {
            let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
            let insert_sql = "WITH next_seq AS (\
                    SELECT COALESCE(MAX(seq), 0) + 1 AS s FROM conversation.messages WHERE thread_id = $1::uuid\
                ) INSERT INTO conversation.messages (thread_id, user_id, seq, role, content) \
                SELECT $1::uuid, $2, s, $3, $4 FROM next_seq";
            let _ = self
                .pg
                .execute_params(
                    insert_sql,
                    &[&msg.conversation_id, &uid, &msg.role, &msg.content],
                )
                .await;
            let _ = self
                .pg
                .execute_params(
                    "UPDATE conversation.threads SET updated_at = now() WHERE id = $1::uuid",
                    &[&msg.conversation_id],
                )
                .await;
        }
    }

    async fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        let sql = "SELECT id::text AS id, thread_id::text AS thread_id, role, content, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.messages WHERE thread_id::text = $1 \
             ORDER BY seq ASC, created_at ASC";
        self.pg
            .query_params(sql, &[&conversation_id])
            .await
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

    async fn append_tool_call(&self, _call: ToolCallRecord) {}

    async fn list_tool_calls(&self, _conversation_id: &str) -> Vec<ToolCallRecord> {
        Vec::new()
    }

    async fn append_hitl(&self, _hitl: HitlRecord) {}

    async fn decide_hitl(
        &self,
        _conversation_id: &str,
        _hitl_id: &str,
        _decision: HitlDecision,
        _decided_by: String,
        _decided_at: u64,
    ) -> Option<HitlRecord> {
        None
    }

    async fn list_hitl(&self, _conversation_id: &str) -> Vec<HitlRecord> {
        Vec::new()
    }
}
