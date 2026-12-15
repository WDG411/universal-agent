//! Console admin PG record types, anti-self-lockout guard, and row mappers.

//! PostgreSQL repository for the Admin Console & Operations domain:
//! - `system.{settings, system_prompts, announcements, mail_accounts, daily_metrics}`
//! - `identity.{roles, permissions, role_permissions}`
//! - Anti-self-lockout guard (`validate_admin_user_mutation`).
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Mail account SMTP passwords are always encrypted at rest via SEC-01 [`CipherEngine`].

use std::fmt;

use crate::pg::{pg_decode_bytea, PgRow};

pub const ALLOWED_ANNOUNCEMENT_LEVELS: &[&str] = &["info", "warning", "important"];

// ============================================================================
// Domain Records
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnouncementRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    pub level: String,
    pub published: bool,
    pub created_by: Option<i64>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemSettingRecord {
    pub key: String,
    pub value_json: String,
    pub updated_at: u64,
    pub updated_by: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPromptRecord {
    pub key: String,
    pub name: String,
    pub content: String,
    pub version: i32,
    pub updated_by: Option<i64>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailAccountRecord {
    pub id: String,
    pub name: String,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub use_tls: bool,
    pub username: String,
    /// SEC-01 encrypted ciphertext string (`sec01:v<N>:...`), never plaintext.
    pub password_encrypted: String,
    pub from_email: String,
    pub from_name: String,
    pub enabled: bool,
    pub priority: i32,
    pub last_used_at: Option<u64>,
    pub last_error: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateMailAccountInput {
    pub name: String,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub use_tls: bool,
    pub username: String,
    pub raw_password: String,
    pub from_email: String,
    pub from_name: String,
    pub enabled: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyMetricRecord {
    pub metric_date: String,
    pub active_users: i32,
    pub new_users: i32,
    pub chat_runs: i32,
    pub chat_runs_completed: i32,
    pub chat_runs_failed: i32,
    pub documents_uploaded: i32,
    pub mail_sent: i32,
    pub mail_failed: i32,
    pub api_requests: i64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleRecord {
    pub code: String,
    pub name: String,
    pub description: String,
    pub is_system: bool,
    pub permissions: Vec<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRecord {
    pub code: String,
    pub description: String,
    pub created_at: u64,
}

// ============================================================================
// Anti-Self-Lockout Guard
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminUserMutationAction {
    Disable,
    Delete,
    RevokeAdmin,
    Enable,
    UpdateProfile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminMutationGuardError {
    CannotDisableSelf,
    CannotDeleteSelf,
    CannotRevokeOwnAdmin,
    LastAdminRequired,
}

impl AdminMutationGuardError {
    pub fn code(&self) -> &'static str {
        match self {
            AdminMutationGuardError::CannotDisableSelf => "CANNOT_DISABLE_SELF",
            AdminMutationGuardError::CannotDeleteSelf => "CANNOT_DELETE_SELF",
            AdminMutationGuardError::CannotRevokeOwnAdmin => "CANNOT_REVOKE_OWN_ADMIN",
            AdminMutationGuardError::LastAdminRequired => "LAST_ADMIN_REQUIRED",
        }
    }
}

impl fmt::Display for AdminMutationGuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdminMutationGuardError::CannotDisableSelf => {
                write!(f, "CANNOT_DISABLE_SELF: cannot disable your own account")
            }
            AdminMutationGuardError::CannotDeleteSelf => {
                write!(f, "CANNOT_DELETE_SELF: cannot delete your own account")
            }
            AdminMutationGuardError::CannotRevokeOwnAdmin => {
                write!(f, "CANNOT_REVOKE_OWN_ADMIN: cannot revoke your own admin role")
            }
            AdminMutationGuardError::LastAdminRequired => {
                write!(f, "LAST_ADMIN_REQUIRED: at least one active admin must remain")
            }
        }
    }
}

impl std::error::Error for AdminMutationGuardError {}

/// Guard against admin self-lockout and zero-admin states.
///
/// - `actor_id`: the admin user performing the mutation.
/// - `target_id`: the target user being mutated.
/// - `remaining_admins`: number of active admin users that would remain if the mutation succeeds
///   (`0` triggers [`AdminMutationGuardError::LastAdminRequired`]).
/// - `action`: the mutation being attempted.
pub fn validate_admin_user_mutation(
    actor_id: i64,
    target_id: i64,
    remaining_admins: usize,
    action: AdminUserMutationAction,
) -> Result<(), AdminMutationGuardError> {
    let is_self = actor_id == target_id;
    match action {
        AdminUserMutationAction::Disable => {
            if is_self {
                return Err(AdminMutationGuardError::CannotDisableSelf);
            }
            if remaining_admins == 0 {
                return Err(AdminMutationGuardError::LastAdminRequired);
            }
            Ok(())
        }
        AdminUserMutationAction::Delete => {
            if is_self {
                return Err(AdminMutationGuardError::CannotDeleteSelf);
            }
            if remaining_admins == 0 {
                return Err(AdminMutationGuardError::LastAdminRequired);
            }
            Ok(())
        }
        AdminUserMutationAction::RevokeAdmin => {
            if is_self {
                return Err(AdminMutationGuardError::CannotRevokeOwnAdmin);
            }
            if remaining_admins == 0 {
                return Err(AdminMutationGuardError::LastAdminRequired);
            }
            Ok(())
        }
        AdminUserMutationAction::Enable | AdminUserMutationAction::UpdateProfile => Ok(()),
    }
}

// ============================================================================
// Validation & Row Mapping Helpers
// ============================================================================

pub(super) fn validate_nonblank(field: &str, value: &str, max_len: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{} exceeds maximum length of {}", field, max_len));
    }
    Ok(trimmed.to_string())
}

pub(super) fn row_to_announcement(row: &PgRow) -> AnnouncementRecord {
    AnnouncementRecord {
        id: row.get_str("id"),
        title: row.get_str("title"),
        content: row.get_str("content"),
        level: row.get_str("level"),
        published: row.get_bool("published"),
        created_by: row.get_i64("created_by"),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_setting(row: &PgRow) -> SystemSettingRecord {
    SystemSettingRecord {
        key: row.get_str("key"),
        value_json: row.get_str("value"),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        updated_by: row.get_i64("updated_by"),
    }
}

pub(super) fn row_to_prompt(row: &PgRow) -> SystemPromptRecord {
    SystemPromptRecord {
        key: row.get_str("key"),
        name: row.get_str("name"),
        content: row.get_str("content"),
        version: row.get_i64("version").unwrap_or(1) as i32,
        updated_by: row.get_i64("updated_by"),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_mail_account(row: &PgRow) -> MailAccountRecord {
    let password_encrypted = row
        .get("password_ciphertext")
        .and_then(pg_decode_bytea)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    MailAccountRecord {
        id: row.get_str("id"),
        name: row.get_str("name"),
        smtp_host: row.get_str("smtp_host"),
        smtp_port: row.get_i64("smtp_port").unwrap_or(465) as i32,
        use_tls: row.get_bool("use_tls"),
        username: row.get_str("username"),
        password_encrypted,
        from_email: row.get_str("from_email"),
        from_name: row.get_str("from_name"),
        enabled: row.get_bool("enabled"),
        priority: row.get_i64("priority").unwrap_or(100) as i32,
        last_used_at: row.get_u64("last_used_epoch"),
        last_error: row
            .get("last_error")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_daily_metric(row: &PgRow) -> DailyMetricRecord {
    DailyMetricRecord {
        metric_date: row.get_str("metric_date"),
        active_users: row.get_i64("active_users").unwrap_or(0) as i32,
        new_users: row.get_i64("new_users").unwrap_or(0) as i32,
        chat_runs: row.get_i64("chat_runs").unwrap_or(0) as i32,
        chat_runs_completed: row.get_i64("chat_runs_completed").unwrap_or(0) as i32,
        chat_runs_failed: row.get_i64("chat_runs_failed").unwrap_or(0) as i32,
        documents_uploaded: row.get_i64("documents_uploaded").unwrap_or(0) as i32,
        mail_sent: row.get_i64("mail_sent").unwrap_or(0) as i32,
        mail_failed: row.get_i64("mail_failed").unwrap_or(0) as i32,
        api_requests: row.get_i64("api_requests").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}
