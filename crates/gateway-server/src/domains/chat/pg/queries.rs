//! SQL query builders and PostgreSQL row mappers for conversations, messages, tool calls, and HITL.

//! PostgreSQL extended repositories for `conversation.{threads,messages,run_attempts,tool_calls,hitl_requests}`.
//!
//! Pure Rust standard library (zero external crates, rustc 1.63.0 compatible).
//! All SQL statements, CHECK enum values, and RETURNING clauses strictly align with
//! `deploy/migrations/001_schema.sql`.

use crate::pg::PgRow;

use super::types::*;

// ============================================================================
// 4. Parameterized SQL Templates (PostgreSQL Extended Query $1/$2 Binding)
// ============================================================================

pub(super) const SET_PINNED_SQL: &str = "UPDATE conversation.threads \
     SET pinned_at = CASE WHEN $1 THEN now() ELSE NULL END \
     WHERE id = $2::uuid AND user_id = $3 \
     RETURNING id::text AS id, user_id, title, title_source, \
     EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

pub(super) const RENAME_THREAD_SQL: &str = "UPDATE conversation.threads \
     SET title = $1, title_source = 'user' \
     WHERE id = $2::uuid AND user_id = $3 \
     RETURNING id::text AS id, user_id, title, title_source, \
     EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

pub(super) const APPLY_AUTO_TITLE_SQL: &str = "UPDATE conversation.threads \
     SET title = $1, title_source = 'auto' \
     WHERE id = $2::uuid AND user_id = $3 AND title_source = 'default' \
     RETURNING id::text AS id";

pub(super) const ATOMIC_COMPLIANCE_UPDATE_SQL: &str = "UPDATE conversation.messages \
     SET compliance_status = $1, \
         compliance_reason = COALESCE($2, compliance_reason), \
         compliance_checked_at = now(), \
         content = COALESCE($3, content) \
     WHERE id = $4::uuid \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, \
     compliance_status, compliance_reason, \
     EXTRACT(EPOCH FROM compliance_checked_at)::bigint AS checked_epoch";

pub(super) const ATOMIC_COMPLIANCE_UPDATE_CAS_SQL: &str = "UPDATE conversation.messages \
     SET compliance_status = $1, \
         compliance_reason = COALESCE($2, compliance_reason), \
         compliance_checked_at = now(), \
         content = COALESCE($3, content) \
     WHERE id = $4::uuid AND compliance_status = $5 \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, \
     compliance_status, compliance_reason, \
     EXTRACT(EPOCH FROM compliance_checked_at)::bigint AS checked_epoch";

pub(super) const CHECK_MESSAGE_COMPLIANCE_SQL: &str =
    "SELECT compliance_status FROM conversation.messages WHERE id = $1::uuid LIMIT 1";

pub(super) const APPEND_MESSAGE_FULL_SQL: &str = "WITH next_seq AS (\
        SELECT COALESCE(MAX(seq), 0) + 1 AS s \
        FROM conversation.messages \
        WHERE thread_id = $1::uuid\
    ), ins AS (\
        INSERT INTO conversation.messages \
            (thread_id, run_id, user_id, seq, role, content, reasoning_content, model_id, metadata, compliance_status) \
        SELECT $1::uuid, $2::uuid, $3, s, $4, $5, $6, $7, $8::jsonb, $9 \
        FROM next_seq \
        RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
            user_id, seq, role, content, reasoning_content, model_id, metadata::text AS metadata, \
            compliance_status, EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch\
    ), touch AS (\
        UPDATE conversation.threads SET updated_at = now() WHERE id = $1::uuid\
    ) SELECT * FROM ins";

pub(super) const CREATE_RUN_ATTEMPT_SQL: &str = "INSERT INTO conversation.run_attempts \
        (thread_id, user_id, agent_version, operation, status, finished_at) \
     VALUES ($1::uuid, $2, $3, $4, 'running', NULL) \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, agent_version, \
     operation, status, error_code, error_message, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch";

pub(super) const FINISH_RUN_ATTEMPT_SQL: &str = "UPDATE conversation.run_attempts \
     SET status = $1, \
         error_code = $2, \
         error_message = $3, \
         finished_at = GREATEST(now(), created_at) \
     WHERE id = $4::uuid AND status = 'running' \
     RETURNING id::text AS id";

pub(super) const RECORD_TOOL_CALL_SQL: &str = "INSERT INTO conversation.tool_calls \
        (thread_id, run_id, message_id, call_id, tool_name, arguments, result, status, error_message, finished_at) \
     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, $7::jsonb, $8, $9, CASE WHEN $10 THEN now() ELSE NULL END) \
     RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, call_id, tool_name, arguments::text AS arguments, \
     result::text AS result, status, error_message, \
     EXTRACT(EPOCH FROM started_at)::bigint AS started_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch";

pub(super) const LIST_TOOL_CALLS_FOR_THREAD_SQL: &str = "SELECT id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, call_id, tool_name, arguments::text AS arguments, \
     result::text AS result, status, error_message, \
     EXTRACT(EPOCH FROM started_at)::bigint AS started_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
     FROM conversation.tool_calls \
     WHERE thread_id = $1::uuid \
     ORDER BY created_at ASC, id ASC";

pub(super) const CREATE_HITL_REQUEST_SQL: &str = "INSERT INTO conversation.hitl_requests \
        (thread_id, run_id, message_id, user_id, action_type, payload, status, compliance_status) \
     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, 'pending', 'pending') \
     RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, user_id, action_type, payload::text AS payload, \
     status, compliance_status, compliance_reason, decision_by, decision_note, \
     EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

pub(super) const DECIDE_HITL_REQUEST_SQL: &str = "UPDATE conversation.hitl_requests \
     SET status = $1, \
         decision_by = $2, \
         decision_note = $3, \
         decided_at = now() \
     WHERE id = $4::uuid AND user_id = $2 AND status = 'pending' \
     RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, user_id, action_type, payload::text AS payload, \
     status, compliance_status, compliance_reason, decision_by, decision_note, \
     EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

pub(super) const CHECK_HITL_REQUEST_SQL: &str =
    "SELECT user_id, status FROM conversation.hitl_requests WHERE id = $1::uuid LIMIT 1";

pub(super) const LIST_PENDING_HITL_FOR_THREAD_SQL: &str = "SELECT id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, user_id, action_type, payload::text AS payload, \
     status, compliance_status, compliance_reason, decision_by, decision_note, \
     EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
     FROM conversation.hitl_requests \
     WHERE thread_id = $1::uuid AND status = 'pending' \
     ORDER BY created_at DESC";

// ============================================================================
// 5. Row Hydration Helpers
// ============================================================================

pub(super) fn row_to_thread(r: &PgRow) -> PgThreadRecord {
    PgThreadRecord {
        id: r.get_str("id"),
        user_id: r.get_i64("user_id").unwrap_or(0),
        title: r.get_str("title"),
        title_source: PgTitleSource::parse(&r.get_str("title_source"))
            .unwrap_or(PgTitleSource::Default),
        pinned_at: r.get_u64("pinned_epoch"),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
        updated_at: r.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_message(r: &PgRow) -> PgMessageFullRecord {
    PgMessageFullRecord {
        id: r.get_str("id"),
        thread_id: r.get_str("thread_id"),
        run_id: r.get("run_id").map(|s| s.to_string()),
        user_id: r.get_i64("user_id").unwrap_or(0),
        seq: r.get_i64("seq").unwrap_or(0),
        role: PgMessageRole::parse(&r.get_str("role")).unwrap_or(PgMessageRole::Assistant),
        content: r.get_str("content"),
        reasoning_content: r.get("reasoning_content").map(|s| s.to_string()),
        model_id: r.get("model_id").map(|s| s.to_string()),
        metadata_json: r
            .get("metadata")
            .map(|s| s.to_string())
            .unwrap_or_else(|| "{}".to_string()),
        compliance_status: PgComplianceStatus::parse(&r.get_str("compliance_status"))
            .unwrap_or(PgComplianceStatus::Pending),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_run_attempt(r: &PgRow) -> RunAttemptRecord {
    RunAttemptRecord {
        id: r.get_str("id"),
        thread_id: r.get_str("thread_id"),
        user_id: r.get_i64("user_id").unwrap_or(0),
        agent_version: r.get_str("agent_version"),
        operation: RunOperation::parse(&r.get_str("operation")).unwrap_or(RunOperation::Start),
        status: r.get_str("status"),
        error_code: r.get("error_code").map(|s| s.to_string()),
        error_message: r.get("error_message").map(|s| s.to_string()),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
        finished_at: r.get_u64("finished_epoch"),
    }
}

pub(super) fn row_to_tool_call(r: &PgRow) -> PgToolCallRecord {
    PgToolCallRecord {
        id: r.get_str("id"),
        thread_id: r.get_str("thread_id"),
        run_id: r.get("run_id").map(|s| s.to_string()),
        message_id: r.get("message_id").map(|s| s.to_string()),
        call_id: r.get_str("call_id"),
        tool_name: r.get_str("tool_name"),
        arguments_json: r
            .get("arguments")
            .map(|s| s.to_string())
            .unwrap_or_else(|| "{}".to_string()),
        result_json: r.get("result").map(|s| s.to_string()),
        status: ToolCallStatus::parse(&r.get_str("status")).unwrap_or(ToolCallStatus::Pending),
        error_message: r.get("error_message").map(|s| s.to_string()),
        started_at: r.get_u64("started_epoch").unwrap_or(0),
        finished_at: r.get_u64("finished_epoch"),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_hitl(r: &PgRow) -> PgHitlRequestRecord {
    PgHitlRequestRecord {
        id: r.get_str("id"),
        thread_id: r.get_str("thread_id"),
        run_id: r.get("run_id").map(|s| s.to_string()),
        message_id: r.get("message_id").map(|s| s.to_string()),
        user_id: r.get_i64("user_id").unwrap_or(0),
        action_type: r.get_str("action_type"),
        payload_json: r
            .get("payload")
            .map(|s| s.to_string())
            .unwrap_or_else(|| "{}".to_string()),
        status: r.get_str("status"),
        compliance_status: PgComplianceStatus::parse(&r.get_str("compliance_status"))
            .unwrap_or(PgComplianceStatus::Pending),
        compliance_reason: r.get("compliance_reason").map(|s| s.to_string()),
        decision_by: r.get_i64("decision_by"),
        decision_note: r.get("decision_note").map(|s| s.to_string()),
        decided_at: r.get_u64("decided_epoch"),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
        updated_at: r.get_u64("updated_epoch").unwrap_or(0),
    }
}
