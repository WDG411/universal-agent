//! Conversation & run-tracking domain enums, records, errors, and input validators.

//! PostgreSQL extended repositories for `conversation.{threads,messages,run_attempts,tool_calls,hitl_requests}`.
//!
//! Pure Rust standard library (zero external crates, rustc 1.63.0 compatible).
//! All SQL statements, CHECK enum values, and RETURNING clauses strictly align with
//! `deploy/migrations/001_schema.sql`.

use std::fmt;

use crate::json::parse_json;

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

pub(super) fn validate_title(title: &str) -> Result<&str, PgStoreError> {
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

pub(super) fn validate_non_empty<'a>(val: &'a str, field: &str) -> Result<&'a str, PgStoreError> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(PgStoreError::InvalidInput(format!("{} 不能为空", field)));
    }
    Ok(trimmed)
}

pub(super) fn validate_json_object(raw: &str, field: &str) -> Result<String, PgStoreError> {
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

pub(super) fn validate_json_any(raw: &str, field: &str) -> Result<String, PgStoreError> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() { "{}" } else { trimmed };
    parse_json(effective)
        .map_err(|e| PgStoreError::InvalidInput(format!("{} 不是合法 JSON: {}", field, e)))?;
    Ok(effective.to_string())
}

pub(super) fn normalize_opt_str(opt: Option<&str>) -> Option<String> {
    opt.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

