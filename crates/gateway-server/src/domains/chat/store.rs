//! PostgreSQL repository for `conversation.{threads,messages,tool_calls,hitl_requests}`.

use crate::conversations::{
    ComplianceStatus, Conversation, ConversationError, ConversationStore, HitlDecision, HitlRecord,
    MessageRecord, ToolCallRecord,
};
use crate::json::{json_string, parse_json};
use crate::pg::{parse_pg_user_id, PgClient, PgRow};

fn is_uuid_like(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(idx, &b)| match idx {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

fn compliance_to_pg(status: ComplianceStatus) -> &'static str {
    match status {
        ComplianceStatus::Pending => "pending",
        ComplianceStatus::Clean => "passed",
        ComplianceStatus::Flagged => "flagged",
        ComplianceStatus::Blocked => "blocked",
    }
}

fn compliance_from_pg(raw: &str) -> ComplianceStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "passed" | "clean" => ComplianceStatus::Clean,
        "flagged" => ComplianceStatus::Flagged,
        "blocked" => ComplianceStatus::Blocked,
        _ => ComplianceStatus::Pending,
    }
}

fn normalize_tool_call_status(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "running" => "running",
        "succeeded" | "success" | "ok" | "done" => "succeeded",
        "failed" | "error" => "failed",
        "cancelled" | "canceled" => "cancelled",
        _ => "pending",
    }
}

fn parse_hitl_decision(raw: &str) -> HitlDecision {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approved" => HitlDecision::Approved,
        "rejected" => HitlDecision::Rejected,
        _ => HitlDecision::Pending,
    }
}

/// Real PostgreSQL `conversation.{threads,messages,tool_calls,hitl_requests}` store.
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

    fn row_to_message(row: &PgRow) -> MessageRecord {
        let reasoning = row
            .get("reasoning_content")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let model_id = row
            .get("model_id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let duration_ms = row
            .get("metadata")
            .and_then(|raw| parse_json(raw).ok())
            .and_then(|v| v.get_u64("duration_ms"));
        let compliance_status = row
            .get("compliance_status")
            .map(compliance_from_pg)
            .unwrap_or(ComplianceStatus::Pending);
        let compliance_reason = row
            .get("compliance_reason")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        MessageRecord {
            id: row.get_str("id"),
            conversation_id: row.get_str("thread_id"),
            role: row.get_str("role"),
            content: row.get_str("content"),
            reasoning_content: reasoning,
            model_id,
            duration_ms,
            compliance_status,
            compliance_reason,
            created_at: row.get_u64("created_epoch").unwrap_or(0),
        }
    }

    fn row_to_hitl(row: &PgRow) -> HitlRecord {
        let payload_str = row.get_str("payload");
        let parsed = parse_json(&payload_str).ok();
        let tool_call_id = parsed
            .as_ref()
            .and_then(|v| v.get_str("tool_call_id"))
            .map(ToOwned::to_owned)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| row.get_str("action_type"));
        let prompt = parsed
            .as_ref()
            .and_then(|v| v.get_str("prompt"))
            .map(ToOwned::to_owned)
            .unwrap_or_default();
        HitlRecord {
            id: row.get_str("id"),
            conversation_id: row.get_str("thread_id"),
            tool_call_id,
            prompt,
            decision: parse_hitl_decision(&row.get_str("status")),
            decided_by: {
                let s = row.get_str("decision_by");
                if s.is_empty() { None } else { Some(s) }
            },
            created_at: row.get_u64("created_epoch").unwrap_or(0),
            decided_at: row.get_u64("decided_epoch"),
        }
    }
}

fn is_default_thread_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || matches!(
            trimmed,
            "新对话" | "新会话" | "新语音对话" | "语音对话" | "New Chat" | "New Conversation" | "Untitled"
        )
}

#[async_trait::async_trait]
impl ConversationStore for PgConversationStore {
    async fn create(&self, conv: Conversation) -> Conversation {
        let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
        let title = if conv.title.trim().is_empty() {
            "新对话"
        } else {
            conv.title.trim()
        };
        let title_source = if is_default_thread_title(title) {
            "default"
        } else {
            "user"
        };
        let sql = "INSERT INTO conversation.threads (user_id, title, title_source) \
             VALUES ($1, $2, $3) \
             RETURNING id::text AS id, user_id::text AS user_id, title, ''::text AS model_id, \
             EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        match self
            .pg
            .query_params(sql, &[&uid, &title, &title_source])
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
        if !is_uuid_like(id) {
            return None;
        }
        let sql = "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.id = $1::uuid LIMIT 1";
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
        if !is_uuid_like(id) {
            return None;
        }
        let title_trimmed = title.trim();
        let sql = "UPDATE conversation.threads SET title = $1, title_source = 'user', updated_at = now() WHERE id = $2::uuid";
        let _ = self.pg.execute_params(sql, &[&title_trimmed, &id]).await;
        self.get(id).await
    }

    async fn set_pinned(&self, id: &str, pinned_at: Option<u64>, _updated_at: u64) -> Option<Conversation> {
        if !is_uuid_like(id) {
            return None;
        }
        let sql = if pinned_at.is_some() {
            "UPDATE conversation.threads SET pinned_at = now(), updated_at = now() WHERE id = $1::uuid"
        } else {
            "UPDATE conversation.threads SET pinned_at = NULL, updated_at = now() WHERE id = $1::uuid"
        };
        let _ = self.pg.execute_params(sql, &[&id]).await;
        self.get(id).await
    }

    async fn delete(&self, id: &str) -> bool {
        if !is_uuid_like(id) {
            return false;
        }
        let sql = "WITH del_msgs AS (DELETE FROM conversation.messages WHERE thread_id = $1::uuid), \
             del_tc AS (DELETE FROM conversation.tool_calls WHERE thread_id = $1::uuid), \
             del_hitl AS (DELETE FROM conversation.hitl_requests WHERE thread_id = $1::uuid) \
             DELETE FROM conversation.threads WHERE id = $1::uuid";
        self.pg.execute_params(sql, &[&id]).await.is_ok()
    }

    async fn atomic_update_compliance_status(
        &self,
        id: &str,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        let mut conv = self
            .get(id)
            .await
            .ok_or_else(|| ConversationError::NotFound(id.to_string()))?;
        let new_pg = compliance_to_pg(new_status);
        let reason_ref = reason.as_deref();

        if let Some(exp) = expected {
            let exp_pg = compliance_to_pg(exp);
            let cas_sql = "WITH target AS ( \
                    SELECT id, compliance_status FROM conversation.messages \
                    WHERE thread_id = $1::uuid \
                    ORDER BY seq DESC, created_at DESC LIMIT 1 \
                ), upd AS ( \
                    UPDATE conversation.messages m \
                    SET compliance_status = $2, \
                        compliance_reason = COALESCE($3, m.compliance_reason), \
                        compliance_checked_at = now() \
                    FROM target t \
                    WHERE m.id = t.id AND m.compliance_status = $4 \
                    RETURNING m.compliance_status \
                ) \
                SELECT (SELECT compliance_status FROM target) AS prev_status, \
                       EXISTS(SELECT 1 FROM upd) AS updated";
            if let Ok(rows) = self
                .pg
                .query_params(cas_sql, &[&id, &new_pg, &reason_ref, &exp_pg])
                .await
            {
                if let Some(row) = rows.first() {
                    let prev_str = row.get_str("prev_status");
                    let updated = row.get_bool("updated");
                    if !prev_str.is_empty() && !updated {
                        return Err(ConversationError::ComplianceCasConflict {
                            expected: exp,
                            actual: compliance_from_pg(&prev_str),
                        });
                    }
                }
            }
        } else {
            let sql = "WITH target AS ( \
                    SELECT id FROM conversation.messages \
                    WHERE thread_id = $1::uuid \
                    ORDER BY seq DESC, created_at DESC LIMIT 1 \
                ) \
                UPDATE conversation.messages m \
                SET compliance_status = $2, \
                    compliance_reason = COALESCE($3, m.compliance_reason), \
                    compliance_checked_at = now() \
                FROM target t WHERE m.id = t.id";
            let _ = self
                .pg
                .execute_params(sql, &[&id, &new_pg, &reason_ref])
                .await;
        }

        conv.compliance_status = new_status;
        conv.compliance_version += 1;
        conv.compliance_reason = reason;
        Ok(conv)
    }

    async fn append_message(&self, msg: MessageRecord) -> Option<String> {
        if !is_uuid_like(&msg.conversation_id) {
            return None;
        }
        let metadata_json = match msg.duration_ms {
            Some(dur) => format!(r#"{{"duration_ms":{dur}}}"#),
            None => "{}".to_string(),
        };
        let sql = "WITH target_thread AS ( \
                SELECT id, user_id FROM conversation.threads WHERE id = $1::uuid \
            ), next_seq AS ( \
                SELECT COALESCE(MAX(seq), 0) + 1 AS s FROM conversation.messages WHERE thread_id = $1::uuid \
            ), ins AS ( \
                INSERT INTO conversation.messages (thread_id, user_id, seq, role, content, reasoning_content, model_id, metadata) \
                SELECT t.id, t.user_id, n.s, $2, $3, $4, $5, $6::jsonb \
                FROM target_thread t CROSS JOIN next_seq n \
                RETURNING id \
            ), touch AS ( \
                UPDATE conversation.threads \
                SET updated_at = now() \
                WHERE id = $1::uuid AND EXISTS (SELECT 1 FROM ins) \
            ) \
            SELECT id::text AS id FROM ins";
        self.pg
            .query_params(
                sql,
                &[
                    &msg.conversation_id,
                    &msg.role,
                    &msg.content,
                    &msg.reasoning_content,
                    &msg.model_id,
                    &metadata_json,
                ],
            )
            .await
            .ok()
            .and_then(|rows| rows.first().map(|r| r.get_str("id")))
            .filter(|id| !id.is_empty())
    }

    async fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        if !is_uuid_like(conversation_id) {
            return Vec::new();
        }
        let sql = "SELECT id::text AS id, thread_id::text AS thread_id, role, content, \
             reasoning_content, model_id, metadata::text AS metadata, \
             compliance_status, compliance_reason, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.messages WHERE thread_id = $1::uuid \
             ORDER BY seq ASC, created_at ASC";
        self.pg
            .query_params(sql, &[&conversation_id])
            .await
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_message)
            .collect()
    }

    async fn list_recent_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Vec<MessageRecord> {
        if !is_uuid_like(conversation_id) {
            return Vec::new();
        }
        let lim = limit.max(1) as i64;
        let sql = "SELECT id, thread_id, role, content, reasoning_content, model_id, metadata, \
             compliance_status, compliance_reason, created_epoch FROM ( \
             SELECT id::text AS id, thread_id::text AS thread_id, role, content, \
             reasoning_content, model_id, metadata::text AS metadata, \
             compliance_status, compliance_reason, seq, created_at, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.messages WHERE thread_id = $1::uuid \
             ORDER BY seq DESC, created_at DESC \
             LIMIT $2 \
             ) recent ORDER BY seq ASC, created_at ASC";
        self.pg
            .query_params(sql, &[&conversation_id, &lim])
            .await
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_message)
            .collect()
    }

    async fn append_tool_call(&self, call: ToolCallRecord) {
        if !is_uuid_like(&call.conversation_id) {
            return;
        }
        let msg_uuid: Option<&str> = is_uuid_like(&call.message_id).then_some(call.message_id.as_str());
        let args_json = if call.arguments_json.trim().is_empty() {
            "{}"
        } else {
            call.arguments_json.trim()
        };
        let res_json = call
            .result_json
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let status = normalize_tool_call_status(&call.status);
        let finished = matches!(status, "succeeded" | "failed" | "cancelled");
        let sql = "INSERT INTO conversation.tool_calls \
             (thread_id, message_id, call_id, tool_name, arguments, result, status, finished_at) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5::jsonb, $6::jsonb, $7, CASE WHEN $8 THEN now() ELSE NULL END)";
        let _ = self
            .pg
            .execute_params(
                sql,
                &[
                    &call.conversation_id,
                    &msg_uuid,
                    &call.id,
                    &call.tool_name,
                    &args_json,
                    &res_json,
                    &status,
                    &finished,
                ],
            )
            .await;
    }

    async fn list_tool_calls(&self, conversation_id: &str) -> Vec<ToolCallRecord> {
        if !is_uuid_like(conversation_id) {
            return Vec::new();
        }
        let sql = "SELECT id::text AS id, thread_id::text AS thread_id, \
             COALESCE(message_id::text, '') AS message_id, \
             call_id, tool_name, arguments::text AS arguments, result::text AS result, status, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.tool_calls \
             WHERE thread_id = $1::uuid \
             ORDER BY created_at ASC, id ASC";
        self.pg
            .query_params(sql, &[&conversation_id])
            .await
            .unwrap_or_default()
            .iter()
            .map(|r| {
                let call_id = r.get_str("call_id");
                ToolCallRecord {
                    id: if call_id.is_empty() { r.get_str("id") } else { call_id },
                    conversation_id: r.get_str("thread_id"),
                    message_id: r.get_str("message_id"),
                    tool_name: r.get_str("tool_name"),
                    arguments_json: r.get_str("arguments"),
                    result_json: {
                        let s = r.get_str("result");
                        if s.is_empty() { None } else { Some(s) }
                    },
                    status: r.get_str("status"),
                    created_at: r.get_u64("created_epoch").unwrap_or(0),
                }
            })
            .collect()
    }

    async fn append_hitl(&self, hitl: HitlRecord) {
        if !is_uuid_like(&hitl.conversation_id) {
            return;
        }
        let action_type = if hitl.tool_call_id.trim().is_empty() {
            "approval"
        } else {
            hitl.tool_call_id.trim()
        };
        let payload = format!(
            r#"{{"tool_call_id":{},"prompt":{}}}"#,
            json_string(&hitl.tool_call_id),
            json_string(&hitl.prompt),
        );
        let status = hitl.decision.as_str();
        let sql = "INSERT INTO conversation.hitl_requests \
             (thread_id, user_id, action_type, payload, status, compliance_status) \
             SELECT t.id, t.user_id, $2, $3::jsonb, $4, 'pending' \
             FROM conversation.threads t WHERE t.id = $1::uuid";
        let _ = self
            .pg
            .execute_params(sql, &[&hitl.conversation_id, &action_type, &payload, &status])
            .await;
    }

    async fn decide_hitl(
        &self,
        conversation_id: &str,
        hitl_id: &str,
        decision: HitlDecision,
        decided_by: String,
        _decided_at: u64,
    ) -> Option<HitlRecord> {
        if !is_uuid_like(conversation_id) || !is_uuid_like(hitl_id) {
            return None;
        }
        let status = decision.as_str();
        let decider_uid: Option<i64> = parse_pg_user_id(&decided_by).ok();
        let sql = "UPDATE conversation.hitl_requests \
             SET status = $1, decision_by = $2, decided_at = now() \
             WHERE id = $3::uuid AND thread_id = $4::uuid AND status = 'pending' \
             RETURNING id::text AS id, thread_id::text AS thread_id, action_type, \
             payload::text AS payload, status, decision_by::text AS decision_by, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch";
        self.pg
            .query_params(sql, &[&status, &decider_uid, &hitl_id, &conversation_id])
            .await
            .ok()?
            .first()
            .map(Self::row_to_hitl)
    }

    async fn list_hitl(&self, conversation_id: &str) -> Vec<HitlRecord> {
        if !is_uuid_like(conversation_id) {
            return Vec::new();
        }
        let sql = "SELECT id::text AS id, thread_id::text AS thread_id, action_type, \
             payload::text AS payload, status, decision_by::text AS decision_by, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch \
             FROM conversation.hitl_requests \
             WHERE thread_id = $1::uuid \
             ORDER BY created_at DESC";
        self.pg
            .query_params(sql, &[&conversation_id])
            .await
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_hitl)
            .collect()
    }
}
