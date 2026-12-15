//! PostgreSQL extended repositories for `conversation.{threads,messages,run_attempts,tool_calls,hitl_requests}`.
//!
//! Pure Rust standard library (zero external crates, rustc 1.63.0 compatible).
//! All SQL statements, CHECK enum values, and RETURNING clauses strictly align with
//! `deploy/migrations/001_schema.sql`.

use std::fmt;

use tokio_postgres::types::ToSql;

use crate::json::parse_json;
use crate::pg::{PgClient, PgConnConfig, PgRow};

/// Alias for PostgreSQL connection configuration from `crate::pg`.
pub type PgConfig = PgConnConfig;

// ============================================================================
// 1. Domain Enums & Error Types (Strictly Aligned with 001_schema.sql CHECKs)
// ============================================================================

/// Title source state machine: `CHECK (title_source IN ('default', 'auto', 'user'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PgTitleSource {
    Default,
    Auto,
    User,
}

impl PgTitleSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            PgTitleSource::Default => "default",
            PgTitleSource::Auto => "auto",
            PgTitleSource::User => "user",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "default" => Some(PgTitleSource::Default),
            "auto" => Some(PgTitleSource::Auto),
            "user" => Some(PgTitleSource::User),
            _ => None,
        }
    }
}

/// Compliance status enum: `CHECK (compliance_status IN ('pending', 'passed', 'flagged', 'blocked'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PgComplianceStatus {
    Pending,
    Passed,
    Flagged,
    Blocked,
}

impl PgComplianceStatus {
    pub const VALID_VALUES: &'static [&'static str] = &["pending", "passed", "flagged", "blocked"];

    pub fn as_str(&self) -> &'static str {
        match self {
            PgComplianceStatus::Pending => "pending",
            PgComplianceStatus::Passed => "passed",
            PgComplianceStatus::Flagged => "flagged",
            PgComplianceStatus::Blocked => "blocked",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(PgComplianceStatus::Pending),
            "passed" => Some(PgComplianceStatus::Passed),
            "flagged" => Some(PgComplianceStatus::Flagged),
            "blocked" => Some(PgComplianceStatus::Blocked),
            _ => None,
        }
    }

    pub fn is_valid_str(s: &str) -> bool {
        Self::parse(s).is_some()
    }

    pub fn is_violation(&self) -> bool {
        matches!(self, PgComplianceStatus::Flagged | PgComplianceStatus::Blocked)
    }
}

/// Message role enum: `CHECK (role IN ('system', 'user', 'assistant', 'tool'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PgMessageRole {
    System,
    User,
    Assistant,
    Tool,
}

impl PgMessageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            PgMessageRole::System => "system",
            PgMessageRole::User => "user",
            PgMessageRole::Assistant => "assistant",
            PgMessageRole::Tool => "tool",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" => Some(PgMessageRole::System),
            "user" => Some(PgMessageRole::User),
            "assistant" => Some(PgMessageRole::Assistant),
            "tool" => Some(PgMessageRole::Tool),
            _ => None,
        }
    }
}

/// Run operation enum: `CHECK (operation IN ('start', 'resume'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOperation {
    Start,
    Resume,
}

impl RunOperation {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunOperation::Start => "start",
            RunOperation::Resume => "resume",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" => Some(RunOperation::Start),
            "resume" => Some(RunOperation::Resume),
            _ => None,
        }
    }
}

/// Terminal statuses for `conversation.run_attempts`:
/// `CHECK (status IN ('running', 'completed', 'interrupted', 'cancelled', 'error'))`
/// paired with `ck_run_attempts_finished_consistency CHECK ((status = 'running') = (finished_at IS NULL))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunTerminalStatus {
    Completed,
    Interrupted,
    Cancelled,
    Error,
}

impl RunTerminalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunTerminalStatus::Completed => "completed",
            RunTerminalStatus::Interrupted => "interrupted",
            RunTerminalStatus::Cancelled => "cancelled",
            RunTerminalStatus::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "completed" => Some(RunTerminalStatus::Completed),
            "interrupted" => Some(RunTerminalStatus::Interrupted),
            "cancelled" => Some(RunTerminalStatus::Cancelled),
            "error" => Some(RunTerminalStatus::Error),
            _ => None,
        }
    }
}

/// Tool call status enum: `CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl ToolCallStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolCallStatus::Pending => "pending",
            ToolCallStatus::Running => "running",
            ToolCallStatus::Succeeded => "succeeded",
            ToolCallStatus::Failed => "failed",
            ToolCallStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(ToolCallStatus::Pending),
            "running" => Some(ToolCallStatus::Running),
            "succeeded" => Some(ToolCallStatus::Succeeded),
            "failed" => Some(ToolCallStatus::Failed),
            "cancelled" => Some(ToolCallStatus::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ToolCallStatus::Succeeded | ToolCallStatus::Failed | ToolCallStatus::Cancelled
        )
    }
}

/// HITL request target decision statuses (transitions out of `pending`):
/// `CHECK (status IN ('pending', 'approved', 'rejected', 'expired'))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitlDecisionStatus {
    Approved,
    Rejected,
    Expired,
}

impl HitlDecisionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            HitlDecisionStatus::Approved => "approved",
            HitlDecisionStatus::Rejected => "rejected",
            HitlDecisionStatus::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "approved" => Some(HitlDecisionStatus::Approved),
            "rejected" => Some(HitlDecisionStatus::Rejected),
            "expired" => Some(HitlDecisionStatus::Expired),
            _ => None,
        }
    }
}

/// Structured error type for PostgreSQL conversation & run tracking operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PgStoreError {
    InvalidInput(String),
    NotFound(String),
    Forbidden(String),
    CasConflict { expected: String, actual: String },
    InvalidStateTransition { current: String, target: String },
    Db(String),
}

impl fmt::Display for PgStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PgStoreError::InvalidInput(msg) => write!(f, "invalid input: {}", msg),
            PgStoreError::NotFound(msg) => write!(f, "not found: {}", msg),
            PgStoreError::Forbidden(msg) => write!(f, "forbidden: {}", msg),
            PgStoreError::CasConflict { expected, actual } => {
                write!(f, "CAS conflict: expected {}, actual {}", expected, actual)
            }
            PgStoreError::InvalidStateTransition { current, target } => write!(
                f,
                "invalid state transition: current {}, target {}",
                current, target
            ),
            PgStoreError::Db(msg) => write!(f, "database error: {}", msg),
        }
    }
}

impl std::error::Error for PgStoreError {}

// ============================================================================
// 2. Record & Input Structs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgThreadRecord {
    pub id: String,
    pub user_id: i64,
    pub title: String,
    pub title_source: PgTitleSource,
    pub pinned_at: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgMessageFullInput {
    pub thread_id: String,
    pub run_id: Option<String>,
    pub user_id: i64,
    pub role: PgMessageRole,
    pub content: String,
    pub reasoning_content: Option<String>,
    pub model_id: Option<String>,
    /// Must be a valid JSON object string (defaults to `"{}"`).
    pub metadata_json: String,
    pub compliance_status: PgComplianceStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgMessageFullRecord {
    pub id: String,
    pub thread_id: String,
    pub run_id: Option<String>,
    pub user_id: i64,
    pub seq: i64,
    pub role: PgMessageRole,
    pub content: String,
    pub reasoning_content: Option<String>,
    pub model_id: Option<String>,
    pub metadata_json: String,
    pub compliance_status: PgComplianceStatus,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceUpdateResult {
    pub message_id: String,
    pub thread_id: String,
    pub user_id: i64,
    pub compliance_status: PgComplianceStatus,
    pub compliance_reason: Option<String>,
    pub compliance_checked_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAttemptRecord {
    pub id: String,
    pub thread_id: String,
    pub user_id: i64,
    pub agent_version: String,
    pub operation: RunOperation,
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: u64,
    pub finished_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToolCallInput {
    pub thread_id: String,
    pub run_id: Option<String>,
    pub message_id: Option<String>,
    pub call_id: String,
    pub tool_name: String,
    /// Must be valid JSON (defaults to `"{}"`).
    pub arguments_json: String,
    pub result_json: Option<String>,
    pub status: ToolCallStatus,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgToolCallRecord {
    pub id: String,
    pub thread_id: String,
    pub run_id: Option<String>,
    pub message_id: Option<String>,
    pub call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub result_json: Option<String>,
    pub status: ToolCallStatus,
    pub error_message: Option<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHitlRequestInput {
    pub thread_id: String,
    pub run_id: Option<String>,
    pub message_id: Option<String>,
    pub user_id: i64,
    pub action_type: String,
    /// Must be a valid JSON object string (satisfies `ck_hitl_payload_object`).
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgHitlRequestRecord {
    pub id: String,
    pub thread_id: String,
    pub run_id: Option<String>,
    pub message_id: Option<String>,
    pub user_id: i64,
    pub action_type: String,
    pub payload_json: String,
    pub status: String,
    pub compliance_status: PgComplianceStatus,
    pub compliance_reason: Option<String>,
    pub decision_by: Option<i64>,
    pub decision_note: Option<String>,
    pub decided_at: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
}

// ============================================================================
// 3. Validation & SQL Formatting Helpers
// ============================================================================

fn validate_title(title: &str) -> Result<&str, PgStoreError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(PgStoreError::InvalidInput("标题不能为空".to_string()));
    }
    if trimmed.chars().count() > 200 {
        return Err(PgStoreError::InvalidInput(
            "标题长度不能超过 200 字符".to_string(),
        ));
    }
    Ok(trimmed)
}

fn validate_non_empty<'a>(val: &'a str, field: &str) -> Result<&'a str, PgStoreError> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(PgStoreError::InvalidInput(format!("{} 不能为空", field)));
    }
    Ok(trimmed)
}

fn validate_json_object(raw: &str, field: &str) -> Result<String, PgStoreError> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() { "{}" } else { trimmed };
    let parsed = parse_json(effective)
        .map_err(|e| PgStoreError::InvalidInput(format!("{} 不是合法 JSON: {}", field, e)))?;
    if parsed.as_object().is_none() {
        return Err(PgStoreError::InvalidInput(format!(
            "{} 必须是 JSON 对象",
            field
        )));
    }
    Ok(effective.to_string())
}

fn validate_json_any(raw: &str, field: &str) -> Result<String, PgStoreError> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() { "{}" } else { trimmed };
    parse_json(effective)
        .map_err(|e| PgStoreError::InvalidInput(format!("{} 不是合法 JSON: {}", field, e)))?;
    Ok(effective.to_string())
}

fn normalize_opt_str(opt: Option<&str>) -> Option<String> {
    opt.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

// ============================================================================
// 4. Parameterized SQL Templates (PostgreSQL Extended Query $1/$2 Binding)
// ============================================================================

const SET_PINNED_SQL: &str = "UPDATE conversation.threads \
     SET pinned_at = CASE WHEN $1 THEN now() ELSE NULL END \
     WHERE id = $2::uuid AND user_id = $3 \
     RETURNING id::text AS id, user_id, title, title_source, \
     EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

const RENAME_THREAD_SQL: &str = "UPDATE conversation.threads \
     SET title = $1, title_source = 'user' \
     WHERE id = $2::uuid AND user_id = $3 \
     RETURNING id::text AS id, user_id, title, title_source, \
     EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

const APPLY_AUTO_TITLE_SQL: &str = "UPDATE conversation.threads \
     SET title = $1, title_source = 'auto' \
     WHERE id = $2::uuid AND user_id = $3 AND title_source = 'default' \
     RETURNING id::text AS id";

const ATOMIC_COMPLIANCE_UPDATE_SQL: &str = "UPDATE conversation.messages \
     SET compliance_status = $1, \
         compliance_reason = COALESCE($2, compliance_reason), \
         compliance_checked_at = now(), \
         content = COALESCE($3, content) \
     WHERE id = $4::uuid \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, \
     compliance_status, compliance_reason, \
     EXTRACT(EPOCH FROM compliance_checked_at)::bigint AS checked_epoch";

const ATOMIC_COMPLIANCE_UPDATE_CAS_SQL: &str = "UPDATE conversation.messages \
     SET compliance_status = $1, \
         compliance_reason = COALESCE($2, compliance_reason), \
         compliance_checked_at = now(), \
         content = COALESCE($3, content) \
     WHERE id = $4::uuid AND compliance_status = $5 \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, \
     compliance_status, compliance_reason, \
     EXTRACT(EPOCH FROM compliance_checked_at)::bigint AS checked_epoch";

const CHECK_MESSAGE_COMPLIANCE_SQL: &str =
    "SELECT compliance_status FROM conversation.messages WHERE id = $1::uuid LIMIT 1";

const APPEND_MESSAGE_FULL_SQL: &str = "WITH next_seq AS (\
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

const CREATE_RUN_ATTEMPT_SQL: &str = "INSERT INTO conversation.run_attempts \
        (thread_id, user_id, agent_version, operation, status, finished_at) \
     VALUES ($1::uuid, $2, $3, $4, 'running', NULL) \
     RETURNING id::text AS id, thread_id::text AS thread_id, user_id, agent_version, \
     operation, status, error_code, error_message, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch";

const FINISH_RUN_ATTEMPT_SQL: &str = "UPDATE conversation.run_attempts \
     SET status = $1, \
         error_code = $2, \
         error_message = $3, \
         finished_at = GREATEST(now(), created_at) \
     WHERE id = $4::uuid AND status = 'running' \
     RETURNING id::text AS id";

const RECORD_TOOL_CALL_SQL: &str = "INSERT INTO conversation.tool_calls \
        (thread_id, run_id, message_id, call_id, tool_name, arguments, result, status, error_message, finished_at) \
     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, $7::jsonb, $8, $9, CASE WHEN $10 THEN now() ELSE NULL END) \
     RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, call_id, tool_name, arguments::text AS arguments, \
     result::text AS result, status, error_message, \
     EXTRACT(EPOCH FROM started_at)::bigint AS started_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch";

const LIST_TOOL_CALLS_FOR_THREAD_SQL: &str = "SELECT id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, call_id, tool_name, arguments::text AS arguments, \
     result::text AS result, status, error_message, \
     EXTRACT(EPOCH FROM started_at)::bigint AS started_epoch, \
     EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
     FROM conversation.tool_calls \
     WHERE thread_id = $1::uuid \
     ORDER BY created_at ASC, id ASC";

const CREATE_HITL_REQUEST_SQL: &str = "INSERT INTO conversation.hitl_requests \
        (thread_id, run_id, message_id, user_id, action_type, payload, status, compliance_status) \
     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, 'pending', 'pending') \
     RETURNING id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
     message_id::text AS message_id, user_id, action_type, payload::text AS payload, \
     status, compliance_status, compliance_reason, decision_by, decision_note, \
     EXTRACT(EPOCH FROM decided_at)::bigint AS decided_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

const DECIDE_HITL_REQUEST_SQL: &str = "UPDATE conversation.hitl_requests \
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

const CHECK_HITL_REQUEST_SQL: &str =
    "SELECT user_id, status FROM conversation.hitl_requests WHERE id = $1::uuid LIMIT 1";

const LIST_PENDING_HITL_FOR_THREAD_SQL: &str = "SELECT id::text AS id, thread_id::text AS thread_id, run_id::text AS run_id, \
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

fn row_to_thread(r: &PgRow) -> PgThreadRecord {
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

fn row_to_message(r: &PgRow) -> PgMessageFullRecord {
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

fn row_to_run_attempt(r: &PgRow) -> RunAttemptRecord {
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

fn row_to_tool_call(r: &PgRow) -> PgToolCallRecord {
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

fn row_to_hitl(r: &PgRow) -> PgHitlRequestRecord {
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
mod tests {
    use super::*;

    #[test]
    fn compliance_status_strictly_matches_schema_check() {
        assert_eq!(
            PgComplianceStatus::VALID_VALUES,
            &["pending", "passed", "flagged", "blocked"]
        );
        assert_eq!(
            PgComplianceStatus::parse("pending"),
            Some(PgComplianceStatus::Pending)
        );
        assert_eq!(
            PgComplianceStatus::parse("PASSED"),
            Some(PgComplianceStatus::Passed)
        );
        assert_eq!(
            PgComplianceStatus::parse("flagged"),
            Some(PgComplianceStatus::Flagged)
        );
        assert_eq!(
            PgComplianceStatus::parse("blocked"),
            Some(PgComplianceStatus::Blocked)
        );
        // Legacy "clean" must be rejected to enforce 001_schema.sql CHECK constraint
        assert_eq!(PgComplianceStatus::parse("clean"), None);
        assert!(!PgComplianceStatus::is_valid_str("clean"));
        assert!(!PgComplianceStatus::is_valid_str("unknown"));
        assert!(PgComplianceStatus::Flagged.is_violation());
        assert!(PgComplianceStatus::Blocked.is_violation());
        assert!(!PgComplianceStatus::Passed.is_violation());
    }

    #[test]
    fn state_machine_enum_mappings_align_with_schema() {
        assert_eq!(PgTitleSource::Default.as_str(), "default");
        assert_eq!(PgTitleSource::Auto.as_str(), "auto");
        assert_eq!(PgTitleSource::User.as_str(), "user");
        assert_eq!(PgTitleSource::parse("invalid"), None);

        assert_eq!(RunOperation::Start.as_str(), "start");
        assert_eq!(RunOperation::Resume.as_str(), "resume");
        assert_eq!(RunOperation::parse("cancel"), None);

        assert_eq!(RunTerminalStatus::Completed.as_str(), "completed");
        assert_eq!(RunTerminalStatus::Interrupted.as_str(), "interrupted");
        assert_eq!(RunTerminalStatus::Cancelled.as_str(), "cancelled");
        assert_eq!(RunTerminalStatus::Error.as_str(), "error");
        // "running" is not a terminal status
        assert_eq!(RunTerminalStatus::parse("running"), None);

        assert_eq!(ToolCallStatus::Pending.as_str(), "pending");
        assert_eq!(ToolCallStatus::Running.as_str(), "running");
        assert_eq!(ToolCallStatus::Succeeded.as_str(), "succeeded");
        assert_eq!(ToolCallStatus::Failed.as_str(), "failed");
        assert_eq!(ToolCallStatus::Cancelled.as_str(), "cancelled");
        assert!(!ToolCallStatus::Running.is_terminal());
        assert!(ToolCallStatus::Succeeded.is_terminal());

        assert_eq!(HitlDecisionStatus::Approved.as_str(), "approved");
        assert_eq!(HitlDecisionStatus::Rejected.as_str(), "rejected");
        assert_eq!(HitlDecisionStatus::Expired.as_str(), "expired");
        assert_eq!(HitlDecisionStatus::parse("pending"), None);
    }

    #[test]
    fn set_pinned_sql_never_modifies_updated_at() {
        assert!(SET_PINNED_SQL.contains("SET pinned_at = CASE WHEN $1 THEN now() ELSE NULL END"));
        assert!(!SET_PINNED_SQL.contains("updated_at ="));
        assert!(SET_PINNED_SQL.contains("WHERE id = $2::uuid AND user_id = $3"));
    }

    #[test]
    fn rename_and_auto_title_sql_respect_title_source_guard() {
        assert!(RENAME_THREAD_SQL.contains("SET title = $1, title_source = 'user'"));
        assert!(RENAME_THREAD_SQL.contains("WHERE id = $2::uuid AND user_id = $3"));

        assert!(APPLY_AUTO_TITLE_SQL.contains("SET title = $1, title_source = 'auto'"));
        assert!(APPLY_AUTO_TITLE_SQL.contains("AND title_source = 'default'"));

        assert_eq!(validate_title("Rust 网关重构").unwrap(), "Rust 网关重构");
        assert!(matches!(
            validate_title("   "),
            Err(PgStoreError::InvalidInput(_))
        ));
    }

    #[test]
    fn compliance_cas_and_append_message_sql_structure() {
        assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("SET compliance_status = $1"));
        assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("COALESCE($2, compliance_reason)"));
        assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("COALESCE($3, content)"));
        assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("WHERE id = $4::uuid AND compliance_status = $5"));
        assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("RETURNING id::text AS id"));
        assert!(ATOMIC_COMPLIANCE_UPDATE_SQL.contains("WHERE id = $4::uuid "));
        assert!(CHECK_MESSAGE_COMPLIANCE_SQL.contains("WHERE id = $1::uuid"));

        assert!(APPEND_MESSAGE_FULL_SQL.contains("INSERT INTO conversation.messages"));
        assert!(APPEND_MESSAGE_FULL_SQL.contains("reasoning_content, model_id, metadata, compliance_status"));
        assert!(APPEND_MESSAGE_FULL_SQL.contains("$8::jsonb, $9"));
        assert!(APPEND_MESSAGE_FULL_SQL.contains("RETURNING id::text AS id"));

        // Non-object metadata must be rejected to satisfy ck_messages_metadata_object
        assert!(validate_json_object(r#"{"duration_ms":320}"#, "metadata").is_ok());
        assert!(matches!(
            validate_json_object("[1,2,3]", "metadata"),
            Err(PgStoreError::InvalidInput(_))
        ));
    }

    #[test]
    fn run_tracking_and_hitl_sql_templates() {
        assert!(CREATE_RUN_ATTEMPT_SQL.contains("VALUES ($1::uuid, $2, $3, $4, 'running', NULL)"));
        assert!(CREATE_RUN_ATTEMPT_SQL.contains("RETURNING id::text AS id"));

        assert!(FINISH_RUN_ATTEMPT_SQL.contains("SET status = $1"));
        assert!(FINISH_RUN_ATTEMPT_SQL.contains("finished_at = GREATEST(now(), created_at)"));
        assert!(FINISH_RUN_ATTEMPT_SQL.contains("WHERE id = $4::uuid AND status = 'running'"));

        assert!(RECORD_TOOL_CALL_SQL.contains("INSERT INTO conversation.tool_calls"));
        assert!(RECORD_TOOL_CALL_SQL.contains("$6::jsonb, $7::jsonb, $8, $9, CASE WHEN $10 THEN now() ELSE NULL END"));
        assert!(LIST_TOOL_CALLS_FOR_THREAD_SQL.contains("WHERE thread_id = $1::uuid"));

        assert!(CREATE_HITL_REQUEST_SQL.contains("VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, 'pending', 'pending')"));
        assert!(DECIDE_HITL_REQUEST_SQL.contains("SET status = $1"));
        assert!(DECIDE_HITL_REQUEST_SQL.contains("WHERE id = $4::uuid AND user_id = $2 AND status = 'pending'"));
        assert!(CHECK_HITL_REQUEST_SQL.contains("WHERE id = $1::uuid"));
        assert!(LIST_PENDING_HITL_FOR_THREAD_SQL.contains("WHERE thread_id = $1::uuid AND status = 'pending'"));
    }
}
