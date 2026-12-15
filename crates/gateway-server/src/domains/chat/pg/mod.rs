//! PostgreSQL extended repositories for `conversation.{threads,messages,run_attempts,tool_calls,hitl_requests}`.
//!
//! Pure Rust standard library (zero external crates, rustc 1.63.0 compatible).
//! All SQL statements, CHECK enum values, and RETURNING clauses strictly align with
//! `deploy/migrations/001_schema.sql`.

use tokio_postgres::types::ToSql;

use crate::pg::{PgClient, PgConnConfig};

/// Alias for PostgreSQL connection configuration from `crate::pg`.
pub type PgConfig = PgConnConfig;

mod queries;
mod types;
use queries::*;
pub use types::*;


// ============================================================================
// 6. PgConversationExt (Threads & Messages Extensions)
// ============================================================================

/// Extended PostgreSQL operations for `conversation.threads` and `conversation.messages`.
pub struct PgConversationExt;

impl PgConversationExt {
    /// Updates `pinned_at` ONLY (`CASE WHEN ... THEN now() ELSE NULL END`), strictly preserving
    /// `updated_at` so unpinning restores the thread's original activity position.
    pub async fn set_pinned_preserving_updated_at(
        pg: &PgClient,
        user_id: i64,
        thread_id: &str,
        pinned: bool,
    ) -> Result<PgThreadRecord, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let rows = pg
            .query_params(SET_PINNED_SQL, &[&pinned, &tid, &user_id])
            .await
            .map_err(PgStoreError::Db)?;
        rows.first()
            .map(row_to_thread)
            .ok_or_else(|| PgStoreError::NotFound(format!("thread {}", thread_id)))
    }

    /// Renames a thread and locks `title_source = 'user'` (never overwritten by auto-title).
    pub async fn rename_thread(
        pg: &PgClient,
        user_id: i64,
        thread_id: &str,
        title: &str,
    ) -> Result<PgThreadRecord, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let clean = validate_title(title)?;
        let rows = pg
            .query_params(RENAME_THREAD_SQL, &[&clean, &tid, &user_id])
            .await
            .map_err(PgStoreError::Db)?;
        rows.first()
            .map(row_to_thread)
            .ok_or_else(|| PgStoreError::NotFound(format!("thread {}", thread_id)))
    }

    /// Atomically applies an AI-generated title ONLY when `title_source = 'default'`.
    /// Returns `Ok(true)` if updated to `'auto'`, `Ok(false)` if already `'auto'`/`'user'` or absent.
    pub async fn apply_auto_title(
        pg: &PgClient,
        user_id: i64,
        thread_id: &str,
        title: &str,
    ) -> Result<bool, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let clean = validate_title(title)?;
        let rows = pg
            .query_params(APPLY_AUTO_TITLE_SQL, &[&clean, &tid, &user_id])
            .await
            .map_err(PgStoreError::Db)?;
        Ok(!rows.is_empty())
    }

    /// Lock-free single-row CAS update of `conversation.messages.compliance_status` using
    /// `001_schema.sql`'s exact enum `('pending', 'passed', 'flagged', 'blocked')`.
    pub async fn atomic_update_compliance_pg(
        pg: &PgClient,
        message_id: &str,
        expected_status: Option<PgComplianceStatus>,
        new_status: PgComplianceStatus,
        replacement_text: Option<&str>,
    ) -> Result<ComplianceUpdateResult, PgStoreError> {
        Self::atomic_update_compliance_pg_with_reason(
            pg,
            message_id,
            expected_status,
            new_status,
            replacement_text,
            None,
        )
        .await
    }

    /// Lock-free single-row CAS update with optional `compliance_reason`.
    pub async fn atomic_update_compliance_pg_with_reason(
        pg: &PgClient,
        message_id: &str,
        expected_status: Option<PgComplianceStatus>,
        new_status: PgComplianceStatus,
        replacement_text: Option<&str>,
        reason: Option<&str>,
    ) -> Result<ComplianceUpdateResult, PgStoreError> {
        let mid = validate_non_empty(message_id, "message_id")?;
        let new_status_str = new_status.as_str();
        let reason_opt = reason
            .map(|r| truncate_chars(r.trim(), 500))
            .filter(|r| !r.is_empty());
        let expected_str = expected_status.map(|exp| exp.as_str());

        let (sql, params): (&str, Vec<&(dyn ToSql + Sync)>) = if let Some(ref exp_str) = expected_str {
            (
                ATOMIC_COMPLIANCE_UPDATE_CAS_SQL,
                vec![&new_status_str, &reason_opt, &replacement_text, &mid, exp_str],
            )
        } else {
            (
                ATOMIC_COMPLIANCE_UPDATE_SQL,
                vec![&new_status_str, &reason_opt, &replacement_text, &mid],
            )
        };
        let rows = pg
            .query_params(sql, &params)
            .await
            .map_err(PgStoreError::Db)?;
        if let Some(row) = rows.first() {
            return Ok(ComplianceUpdateResult {
                message_id: row.get_str("id"),
                thread_id: row.get_str("thread_id"),
                user_id: row.get_i64("user_id").unwrap_or(0),
                compliance_status: PgComplianceStatus::parse(&row.get_str("compliance_status"))
                    .unwrap_or(new_status),
                compliance_reason: row.get("compliance_reason").map(|s| s.to_string()),
                compliance_checked_at: row.get_u64("checked_epoch").unwrap_or(0),
            });
        }

        // Distinguish NotFound vs CAS conflict without swallowing errors.
        let existing = pg
            .query_params(CHECK_MESSAGE_COMPLIANCE_SQL, &[&mid])
            .await
            .map_err(PgStoreError::Db)?;
        if let Some(row) = existing.first() {
            return Err(PgStoreError::CasConflict {
                expected: expected_status
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_else(|| "any".to_string()),
                actual: row.get_str("compliance_status"),
            });
        }
        Err(PgStoreError::NotFound(format!("message {}", message_id)))
    }

    /// Inserts a full message row with `run_id`, `reasoning_content`, `model_id`, `metadata`,
    /// and `compliance_status`, returning the real PostgreSQL UUID via `RETURNING id::text`.
    /// Propagates all DB errors — never fabricates auto-increment IDs or swallows failures.
    pub async fn append_message_full(
        pg: &PgClient,
        input: &PgMessageFullInput,
    ) -> Result<PgMessageFullRecord, PgStoreError> {
        let tid = validate_non_empty(&input.thread_id, "thread_id")?;
        let meta = validate_json_object(&input.metadata_json, "metadata")?;
        let run_id_opt = normalize_opt_str(input.run_id.as_deref());
        let model_id_opt = normalize_opt_str(input.model_id.as_deref());
        let role_str = input.role.as_str();
        let comp_str = input.compliance_status.as_str();
        let rows = pg
            .query_params(
                APPEND_MESSAGE_FULL_SQL,
                &[
                    &tid,
                    &run_id_opt,
                    &input.user_id,
                    &role_str,
                    &input.content,
                    &input.reasoning_content,
                    &model_id_opt,
                    &meta,
                    &comp_str,
                ],
            )
            .await
            .map_err(PgStoreError::Db)?;
        rows.first()
            .map(row_to_message)
            .ok_or_else(|| PgStoreError::Db("INSERT conversation.messages returned no row".to_string()))
    }
}

// ============================================================================
// 7. PgRunTrackingStore (run_attempts, tool_calls, hitl_requests)
// ============================================================================

/// Real PostgreSQL store for `conversation.run_attempts`, `conversation.tool_calls`,
/// and `conversation.hitl_requests`.
#[derive(Debug, Clone)]
pub struct PgRunTrackingStore {
    pg: PgClient,
}

impl PgRunTrackingStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    /// Creates a new `conversation.run_attempts` record in `running` state.
    pub async fn create_run_attempt(
        &self,
        thread_id: &str,
        user_id: i64,
        operation: RunOperation,
        agent_version: Option<&str>,
    ) -> Result<RunAttemptRecord, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let ver = agent_version
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("v2");
        let op_str = operation.as_str();
        let rows = self
            .pg
            .query_params(CREATE_RUN_ATTEMPT_SQL, &[&tid, &user_id, &ver, &op_str])
            .await
            .map_err(PgStoreError::Db)?;
        rows.first().map(row_to_run_attempt).ok_or_else(|| {
            PgStoreError::Db("INSERT conversation.run_attempts returned no row".to_string())
        })
    }

    /// Idempotently transitions a `running` attempt into a terminal state
    /// (`completed` | `interrupted` | `cancelled` | `error`) with `finished_at >= created_at`.
    pub async fn finish_run_attempt(
        &self,
        run_id: &str,
        status: RunTerminalStatus,
        error_code: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<bool, PgStoreError> {
        let rid = validate_non_empty(run_id, "run_id")?;
        let status_str = status.as_str();
        let code_opt = error_code
            .map(|s| truncate_chars(s.trim(), 64))
            .filter(|s| !s.is_empty());
        let msg_opt = error_message
            .map(|s| truncate_chars(s.trim(), 1000))
            .filter(|s| !s.is_empty());
        let rows = self
            .pg
            .query_params(
                FINISH_RUN_ATTEMPT_SQL,
                &[&status_str, &code_opt, &msg_opt, &rid],
            )
            .await
            .map_err(PgStoreError::Db)?;
        Ok(!rows.is_empty())
    }

    /// Persists a tool call execution record into `conversation.tool_calls`.
    pub async fn record_tool_call(
        &self,
        input: &NewToolCallInput,
    ) -> Result<PgToolCallRecord, PgStoreError> {
        let tid = validate_non_empty(&input.thread_id, "thread_id")?;
        let call_id = truncate_chars(validate_non_empty(&input.call_id, "call_id")?, 120);
        let tool_name = truncate_chars(validate_non_empty(&input.tool_name, "tool_name")?, 120);
        let args = validate_json_any(&input.arguments_json, "arguments")?;
        let result_opt = match input.result_json.as_deref() {
            Some(raw) if !raw.trim().is_empty() => Some(validate_json_any(raw, "result")?),
            _ => None,
        };
        let run_id_opt = normalize_opt_str(input.run_id.as_deref());
        let msg_id_opt = normalize_opt_str(input.message_id.as_deref());
        let status_str = input.status.as_str();
        let err_opt = input
            .error_message
            .as_deref()
            .map(|s| truncate_chars(s.trim(), 1000))
            .filter(|s| !s.is_empty());
        let is_terminal = input.status.is_terminal();

        let rows = self
            .pg
            .query_params(
                RECORD_TOOL_CALL_SQL,
                &[
                    &tid,
                    &run_id_opt,
                    &msg_id_opt,
                    &call_id,
                    &tool_name,
                    &args,
                    &result_opt,
                    &status_str,
                    &err_opt,
                    &is_terminal,
                ],
            )
            .await
            .map_err(PgStoreError::Db)?;
        rows.first().map(row_to_tool_call).ok_or_else(|| {
            PgStoreError::Db("INSERT conversation.tool_calls returned no row".to_string())
        })
    }

    /// Lists all tool calls for a thread ordered chronologically.
    pub async fn list_tool_calls_for_thread(
        &self,
        thread_id: &str,
    ) -> Result<Vec<PgToolCallRecord>, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let rows = self
            .pg
            .query_params(LIST_TOOL_CALLS_FOR_THREAD_SQL, &[&tid])
            .await
            .map_err(PgStoreError::Db)?;
        Ok(rows.iter().map(row_to_tool_call).collect())
    }

    /// Creates a new pending HITL approval request in `conversation.hitl_requests`.
    pub async fn create_hitl_request(
        &self,
        input: &NewHitlRequestInput,
    ) -> Result<PgHitlRequestRecord, PgStoreError> {
        let tid = validate_non_empty(&input.thread_id, "thread_id")?;
        let action_type =
            truncate_chars(validate_non_empty(&input.action_type, "action_type")?, 64);
        let payload = validate_json_object(&input.payload_json, "payload")?;
        let run_id_opt = normalize_opt_str(input.run_id.as_deref());
        let msg_id_opt = normalize_opt_str(input.message_id.as_deref());

        let rows = self
            .pg
            .query_params(
                CREATE_HITL_REQUEST_SQL,
                &[
                    &tid,
                    &run_id_opt,
                    &msg_id_opt,
                    &input.user_id,
                    &action_type,
                    &payload,
                ],
            )
            .await
            .map_err(PgStoreError::Db)?;
        rows.first().map(row_to_hitl).ok_or_else(|| {
            PgStoreError::Db("INSERT conversation.hitl_requests returned no row".to_string())
        })
    }

    /// Atomically records a user's HITL decision.
    /// Verifies ownership (`user_id`) and `status = 'pending'` state machine; never returns fake success.
    pub async fn decide_hitl_request(
        &self,
        user_id: i64,
        approval_id: &str,
        decision: HitlDecisionStatus,
        comment: Option<&str>,
    ) -> Result<PgHitlRequestRecord, PgStoreError> {
        let aid = validate_non_empty(approval_id, "approval_id")?;
        let dec_str = decision.as_str();
        let note_opt = comment
            .map(|s| truncate_chars(s.trim(), 500))
            .filter(|s| !s.is_empty());
        let rows = self
            .pg
            .query_params(
                DECIDE_HITL_REQUEST_SQL,
                &[&dec_str, &user_id, &note_opt, &aid],
            )
            .await
            .map_err(PgStoreError::Db)?;
        if let Some(row) = rows.first() {
            return Ok(row_to_hitl(row));
        }

        // Diagnose exact reason for 0 affected rows: NotFound vs Forbidden vs AlreadyDecided.
        let existing = self
            .pg
            .query_params(CHECK_HITL_REQUEST_SQL, &[&aid])
            .await
            .map_err(PgStoreError::Db)?;
        if let Some(row) = existing.first() {
            let owner_id = row.get_i64("user_id").unwrap_or(-1);
            if owner_id != user_id {
                return Err(PgStoreError::Forbidden(format!(
                    "hitl request {} does not belong to user {}",
                    approval_id, user_id
                )));
            }
            let current_status = row.get_str("status");
            return Err(PgStoreError::InvalidStateTransition {
                current: current_status,
                target: decision.as_str().to_string(),
            });
        }
        Err(PgStoreError::NotFound(format!(
            "hitl request {}",
            approval_id
        )))
    }

    /// Lists all pending HITL requests for a thread (newest first).
    pub async fn list_pending_hitl_for_thread(
        &self,
        thread_id: &str,
    ) -> Result<Vec<PgHitlRequestRecord>, PgStoreError> {
        let tid = validate_non_empty(thread_id, "thread_id")?;
        let rows = self
            .pg
            .query_params(LIST_PENDING_HITL_FOR_THREAD_SQL, &[&tid])
            .await
            .map_err(PgStoreError::Db)?;
        Ok(rows.iter().map(row_to_hitl).collect())
    }
}


#[cfg(test)]
mod tests;
