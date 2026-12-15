//! PostgreSQL repository for the Admin Console & Operations domain:
//! - `system.{settings, system_prompts, announcements, mail_accounts, daily_metrics}`
//! - `identity.{roles, permissions, role_permissions}`
//! - Anti-self-lockout guard (`validate_admin_user_mutation`).
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Mail account SMTP passwords are always encrypted at rest via SEC-01 [`CipherEngine`].

use std::collections::BTreeMap;
use std::fmt;

use crate::crypto::CipherEngine;
use crate::json::parse_json;
use crate::pg::{pg_decode_bytea, PgClient, PgRow};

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

fn validate_nonblank(field: &str, value: &str, max_len: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{} exceeds maximum length of {}", field, max_len));
    }
    Ok(trimmed.to_string())
}

fn row_to_announcement(row: &PgRow) -> AnnouncementRecord {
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

fn row_to_setting(row: &PgRow) -> SystemSettingRecord {
    SystemSettingRecord {
        key: row.get_str("key"),
        value_json: row.get_str("value"),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        updated_by: row.get_i64("updated_by"),
    }
}

fn row_to_prompt(row: &PgRow) -> SystemPromptRecord {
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

fn row_to_mail_account(row: &PgRow) -> MailAccountRecord {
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

fn row_to_daily_metric(row: &PgRow) -> DailyMetricRecord {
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

// ============================================================================
// system.announcements CRUD + public active-only query
// ============================================================================

/// List all announcements (including drafts) for the admin console.
pub async fn list_all_announcements(pg: &PgClient) -> Result<Vec<AnnouncementRecord>, String> {
    let sql = "SELECT id::text AS id, title, content, level, published, created_by, \
               EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
               EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
               FROM system.announcements \
               ORDER BY updated_at DESC";
    let rows = pg.query_params(sql, &[]).await?;
    Ok(rows.iter().map(row_to_announcement).collect())
}

/// Public-facing active announcement query: strictly returns ONLY `published = true`.
pub async fn list_published_announcements(pg: &PgClient) -> Result<Vec<AnnouncementRecord>, String> {
    let rows = pg
        .query_params(build_list_published_announcements_sql(), &[])
        .await?;
    Ok(rows.iter().map(row_to_announcement).collect())
}

pub(crate) fn build_list_published_announcements_sql() -> &'static str {
    "SELECT id::text AS id, title, content, level, published, created_by, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
     FROM system.announcements \
     WHERE published = true \
     ORDER BY updated_at DESC"
}

/// Create a new announcement in `system.announcements`.
pub async fn create_announcement(
    pg: &PgClient,
    title: &str,
    content: &str,
    level: &str,
    published: bool,
    created_by: Option<i64>,
) -> Result<AnnouncementRecord, String> {
    let title_clean = validate_nonblank("title", title, 120)?;
    let content_clean = validate_nonblank("content", content, 10_000)?;
    let level_clean = level.trim();
    if !ALLOWED_ANNOUNCEMENT_LEVELS.contains(&level_clean) {
        return Err(format!(
            "invalid announcement level '{}': expected info, warning, or important",
            level_clean
        ));
    }
    let rows = pg
        .query_params(
            "INSERT INTO system.announcements (title, content, level, published, created_by) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id::text AS id, title, content, level, published, created_by, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            &[&title_clean, &content_clean, &level_clean, &published, &created_by],
        )
        .await?;
    rows.first()
        .map(row_to_announcement)
        .ok_or_else(|| "create_announcement returned no row".to_string())
}

/// Update an existing announcement in `system.announcements`.
pub async fn update_announcement(
    pg: &PgClient,
    id: &str,
    title: &str,
    content: &str,
    level: &str,
    published: bool,
) -> Result<AnnouncementRecord, String> {
    let id_clean = validate_nonblank("id", id, 64)?;
    let title_clean = validate_nonblank("title", title, 120)?;
    let content_clean = validate_nonblank("content", content, 10_000)?;
    let level_clean = level.trim();
    if !ALLOWED_ANNOUNCEMENT_LEVELS.contains(&level_clean) {
        return Err(format!("invalid announcement level '{}'", level_clean));
    }
    let rows = pg
        .query_params(
            "UPDATE system.announcements \
             SET title = $1, content = $2, level = $3, published = $4 \
             WHERE id::text = $5 \
             RETURNING id::text AS id, title, content, level, published, created_by, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            &[&title_clean, &content_clean, &level_clean, &published, &id_clean],
        )
        .await?;
    rows.first()
        .map(row_to_announcement)
        .ok_or_else(|| format!("announcement not found: {}", id_clean))
}

/// Delete an announcement by ID. Returns `true` if deleted.
pub async fn delete_announcement(pg: &PgClient, id: &str) -> Result<bool, String> {
    let id_clean = validate_nonblank("id", id, 64)?;
    let rows = pg
        .query_params(
            "DELETE FROM system.announcements WHERE id::text = $1 RETURNING id::text AS id",
            &[&id_clean],
        )
        .await?;
    Ok(!rows.is_empty())
}

// ============================================================================
// system.settings (e.g., registration_enabled)
// ============================================================================

/// Read a single setting from `system.settings`.
pub async fn get_setting(pg: &PgClient, key: &str) -> Result<Option<SystemSettingRecord>, String> {
    let key_clean = validate_nonblank("key", key, 80)?;
    let rows = pg
        .query_params(
            "SELECT key, value::text AS value, updated_by, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM system.settings WHERE key = $1 LIMIT 1",
            &[&key_clean],
        )
        .await?;
    Ok(rows.first().map(row_to_setting))
}

/// Upsert a JSON value in `system.settings`.
pub async fn upsert_setting(
    pg: &PgClient,
    key: &str,
    value_json: &str,
    updated_by: Option<i64>,
) -> Result<SystemSettingRecord, String> {
    let key_clean = validate_nonblank("key", key, 80)?;
    let trimmed_val = value_json.trim();
    parse_json(trimmed_val).map_err(|e| format!("setting value must be valid JSON: {}", e))?;
    let rows = pg
        .query_params(
            "INSERT INTO system.settings (key, value, updated_by) \
             VALUES ($1, $2::jsonb, $3) \
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_by = EXCLUDED.updated_by \
             RETURNING key, value::text AS value, updated_by, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            &[&key_clean, &trimmed_val, &updated_by],
        )
        .await?;
    rows.first()
        .map(row_to_setting)
        .ok_or_else(|| "upsert_setting returned no row".to_string())
}

/// Convenience helper for checking `system.settings['registration_enabled']` (defaults to `true`).
pub async fn is_registration_enabled(pg: &PgClient) -> Result<bool, String> {
    match get_setting(pg, "registration_enabled").await? {
        Some(rec) => Ok(parse_json(&rec.value_json)
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true)),
        None => Ok(true),
    }
}

// ============================================================================
// system.system_prompts
// ============================================================================

/// List all system prompts ordered by key.
pub async fn list_system_prompts(pg: &PgClient) -> Result<Vec<SystemPromptRecord>, String> {
    let sql = "SELECT key, name, content, version, updated_by, \
               EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
               EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
               FROM system.system_prompts \
               ORDER BY key ASC";
    let rows = pg.query_params(sql, &[]).await?;
    Ok(rows.iter().map(row_to_prompt).collect())
}

/// Insert or update a system prompt, atomically incrementing `version` on update.
pub async fn upsert_system_prompt(
    pg: &PgClient,
    key: &str,
    name: &str,
    content: &str,
    updated_by: Option<i64>,
) -> Result<SystemPromptRecord, String> {
    let key_clean = validate_nonblank("key", key, 80)?;
    let name_clean = validate_nonblank("name", name, 120)?;
    if content.trim().is_empty() {
        return Err("system prompt content cannot be empty".to_string());
    }
    let rows = pg
        .query_params(
            "INSERT INTO system.system_prompts (key, name, content, version, updated_by) \
             VALUES ($1, $2, $3, 1, $4) \
             ON CONFLICT (key) DO UPDATE SET \
               name = EXCLUDED.name, \
               content = EXCLUDED.content, \
               version = system.system_prompts.version + 1, \
               updated_by = EXCLUDED.updated_by \
             RETURNING key, name, content, version, updated_by, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            &[&key_clean, &name_clean, &content, &updated_by],
        )
        .await?;
    rows.first()
        .map(row_to_prompt)
        .ok_or_else(|| "upsert_system_prompt returned no row".to_string())
}

// ============================================================================
// system.mail_accounts (SEC-01 encrypted password_ciphertext)
// ============================================================================

/// List SMTP mail accounts ordered by dispatch priority (`priority ASC, last_used_at ASC NULLS FIRST`).
pub async fn list_mail_accounts(pg: &PgClient) -> Result<Vec<MailAccountRecord>, String> {
    let sql = "SELECT id::text AS id, name, smtp_host, smtp_port, use_tls, username, \
               password_ciphertext, from_email, from_name, enabled, priority, \
               EXTRACT(EPOCH FROM last_used_at)::bigint AS last_used_epoch, \
               last_error, \
               EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
               EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
               FROM system.mail_accounts \
               ORDER BY priority ASC, last_used_at ASC NULLS FIRST, created_at ASC";
    let rows = pg.query_params(sql, &[]).await?;
    Ok(rows.iter().map(row_to_mail_account).collect())
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedMailAccountInsert {
    pub name: String,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub use_tls: bool,
    pub username: String,
    pub password_ciphertext: Vec<u8>,
    pub from_email: String,
    pub from_name: String,
    pub enabled: bool,
    pub priority: i32,
}

const CREATE_MAIL_ACCOUNT_SQL: &str = "INSERT INTO system.mail_accounts \
     (name, smtp_host, smtp_port, use_tls, username, password_ciphertext, \
      from_email, from_name, enabled, priority) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
     RETURNING id::text AS id, name, smtp_host, smtp_port, use_tls, username, \
     password_ciphertext, from_email, from_name, enabled, priority, \
     EXTRACT(EPOCH FROM last_used_at)::bigint AS last_used_epoch, \
     last_error, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

/// Create a new SMTP mail account with SEC-01 encrypted `password_ciphertext`.
pub async fn create_mail_account(
    pg: &PgClient,
    cipher: &dyn CipherEngine,
    input: &CreateMailAccountInput,
) -> Result<MailAccountRecord, String> {
    let prepared = prepare_create_mail_account(cipher, input)?;
    let rows = pg
        .query_params(
            CREATE_MAIL_ACCOUNT_SQL,
            &[
                &prepared.name,
                &prepared.smtp_host,
                &prepared.smtp_port,
                &prepared.use_tls,
                &prepared.username,
                &prepared.password_ciphertext,
                &prepared.from_email,
                &prepared.from_name,
                &prepared.enabled,
                &prepared.priority,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_mail_account)
        .ok_or_else(|| "create_mail_account returned no row".to_string())
}

pub(crate) fn prepare_create_mail_account(
    cipher: &dyn CipherEngine,
    input: &CreateMailAccountInput,
) -> Result<PreparedMailAccountInsert, String> {
    let name = validate_nonblank("name", &input.name, 80)?;
    let smtp_host = validate_nonblank("smtp_host", &input.smtp_host, 255)?;
    if input.smtp_port < 1 || input.smtp_port > 65535 {
        return Err("smtp_port must be between 1 and 65535".to_string());
    }
    if input.priority < 0 || input.priority > 10000 {
        return Err("priority must be between 0 and 10000".to_string());
    }
    let username = validate_nonblank("username", &input.username, 255)?;
    if input.raw_password.is_empty() {
        return Err("mail account password cannot be empty".to_string());
    }
    let from_email = validate_nonblank("from_email", &input.from_email, 255)?.to_ascii_lowercase();
    if !from_email.contains('@') {
        return Err("from_email must be a valid email address".to_string());
    }
    let from_name = if input.from_name.trim().is_empty() {
        "Universal Agent".to_string()
    } else {
        validate_nonblank("from_name", &input.from_name, 120)?
    };

    let ver = cipher.active_key_version();
    let encrypted = cipher
        .encrypt_reversible(ver, input.raw_password.as_bytes())
        .map_err(|e| format!("encrypt mail password failed: {}", e))?;

    Ok(PreparedMailAccountInsert {
        name,
        smtp_host,
        smtp_port: input.smtp_port,
        use_tls: input.use_tls,
        username,
        password_ciphertext: encrypted.into_bytes(),
        from_email,
        from_name,
        enabled: input.enabled,
        priority: input.priority,
    })
}

/// Delete an SMTP mail account by ID. Returns `true` if deleted.
pub async fn delete_mail_account(pg: &PgClient, id: &str) -> Result<bool, String> {
    let id_clean = validate_nonblank("id", id, 64)?;
    let rows = pg
        .query_params(
            "DELETE FROM system.mail_accounts WHERE id::text = $1 RETURNING id::text AS id",
            &[&id_clean],
        )
        .await?;
    Ok(!rows.is_empty())
}

/// Decrypt a stored mail account's SEC-01 password ciphertext.
pub fn decrypt_mail_account_password(
    cipher: &dyn CipherEngine,
    account: &MailAccountRecord,
) -> Result<String, String> {
    let (_, plain_bytes) = cipher
        .decrypt_reversible(&account.password_encrypted)
        .map_err(|e| format!("decrypt mail password failed: {}", e))?;
    String::from_utf8(plain_bytes).map_err(|_| "mail password is not valid utf-8".to_string())
}

// ============================================================================
// system.daily_metrics
// ============================================================================

/// Query daily metrics for the most recent `days` days (clamped to `1..=365`).
pub async fn list_daily_metrics(pg: &PgClient, days: u32) -> Result<Vec<DailyMetricRecord>, String> {
    let limit = days.max(1).min(365) as i64;
    let rows = pg
        .query_params(
            "SELECT metric_date::text AS metric_date, active_users, new_users, chat_runs, \
             chat_runs_completed, chat_runs_failed, documents_uploaded, mail_sent, mail_failed, \
             api_requests, EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM system.daily_metrics \
             ORDER BY metric_date DESC \
             LIMIT $1",
            &[&limit],
        )
        .await?;
    Ok(rows.iter().map(row_to_daily_metric).collect())
}

/// Idempotent `GREATEST(...)` flush into `system.daily_metrics` so concurrent replicas
/// or replays never overwrite higher counters.
pub async fn upsert_daily_metrics_greatest(
    pg: &PgClient,
    metric: &DailyMetricRecord,
) -> Result<DailyMetricRecord, String> {
    let date_clean = validate_nonblank("metric_date", &metric.metric_date, 32)?;
    let active_users = metric.active_users.max(0);
    let new_users = metric.new_users.max(0);
    let chat_runs = metric.chat_runs.max(0);
    let chat_runs_completed = metric.chat_runs_completed.max(0);
    let chat_runs_failed = metric.chat_runs_failed.max(0);
    let documents_uploaded = metric.documents_uploaded.max(0);
    let mail_sent = metric.mail_sent.max(0);
    let mail_failed = metric.mail_failed.max(0);
    let api_requests = metric.api_requests.max(0);
    let rows = pg
        .query_params(
            "INSERT INTO system.daily_metrics \
             (metric_date, active_users, new_users, chat_runs, chat_runs_completed, \
              chat_runs_failed, documents_uploaded, mail_sent, mail_failed, api_requests) \
             VALUES ($1::date, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
             ON CONFLICT (metric_date) DO UPDATE SET \
               active_users = GREATEST(EXCLUDED.active_users, system.daily_metrics.active_users), \
               new_users = GREATEST(EXCLUDED.new_users, system.daily_metrics.new_users), \
               chat_runs = GREATEST(EXCLUDED.chat_runs, system.daily_metrics.chat_runs), \
               chat_runs_completed = GREATEST(EXCLUDED.chat_runs_completed, system.daily_metrics.chat_runs_completed), \
               chat_runs_failed = GREATEST(EXCLUDED.chat_runs_failed, system.daily_metrics.chat_runs_failed), \
               documents_uploaded = GREATEST(EXCLUDED.documents_uploaded, system.daily_metrics.documents_uploaded), \
               mail_sent = GREATEST(EXCLUDED.mail_sent, system.daily_metrics.mail_sent), \
               mail_failed = GREATEST(EXCLUDED.mail_failed, system.daily_metrics.mail_failed), \
               api_requests = GREATEST(EXCLUDED.api_requests, system.daily_metrics.api_requests) \
             RETURNING metric_date::text AS metric_date, active_users, new_users, chat_runs, \
             chat_runs_completed, chat_runs_failed, documents_uploaded, mail_sent, mail_failed, \
             api_requests, EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            &[
                &date_clean,
                &active_users,
                &new_users,
                &chat_runs,
                &chat_runs_completed,
                &chat_runs_failed,
                &documents_uploaded,
                &mail_sent,
                &mail_failed,
                &api_requests,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_daily_metric)
        .ok_or_else(|| "upsert_daily_metrics_greatest returned no row".to_string())
}

// ============================================================================
// identity.{roles, permissions, role_permissions}
// ============================================================================

/// List all RBAC roles with their bound permission codes.
pub async fn list_roles_with_permissions(pg: &PgClient) -> Result<Vec<RoleRecord>, String> {
    let role_rows = pg
        .query_params(
            "SELECT code, name, description, is_system, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM identity.roles ORDER BY is_system DESC, code ASC",
            &[],
        )
        .await?;
    let perm_rows = pg
        .query_params(
            "SELECT role_code, permission_code FROM identity.role_permissions \
             ORDER BY role_code ASC, permission_code ASC",
            &[],
        )
        .await?;

    let mut perms_by_role: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in &perm_rows {
        let rc = row.get_str("role_code");
        let pc = row.get_str("permission_code");
        perms_by_role.entry(rc).or_insert_with(Vec::new).push(pc);
    }

    let mut out = Vec::with_capacity(role_rows.len());
    for row in &role_rows {
        let code = row.get_str("code");
        let permissions = perms_by_role.remove(&code).unwrap_or_default();
        out.push(RoleRecord {
            code,
            name: row.get_str("name"),
            description: row.get_str("description"),
            is_system: row.get_bool("is_system"),
            permissions,
            created_at: row.get_u64("created_epoch").unwrap_or(0),
        });
    }
    Ok(out)
}

/// List all RBAC permission definitions from `identity.permissions`.
pub async fn list_permissions(pg: &PgClient) -> Result<Vec<PermissionRecord>, String> {
    let rows = pg
        .query_params(
            "SELECT code, description, EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM identity.permissions ORDER BY code ASC",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| PermissionRecord {
            code: row.get_str("code"),
            description: row.get_str("description"),
            created_at: row.get_u64("created_epoch").unwrap_or(0),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::StdCipherEngine;

    #[test]
    fn anti_self_lockout_guard_blocks_all_four_dangerous_mutations() {
        // 1. Self-disable blocked
        assert_eq!(
            validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::Disable),
            Err(AdminMutationGuardError::CannotDisableSelf)
        );
        // 2. Self-delete blocked
        assert_eq!(
            validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::Delete),
            Err(AdminMutationGuardError::CannotDeleteSelf)
        );
        // 3. Self-revoke-admin blocked
        assert_eq!(
            validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::RevokeAdmin),
            Err(AdminMutationGuardError::CannotRevokeOwnAdmin)
        );
        // 4. Clearing the last remaining admin blocked for Disable / Delete / RevokeAdmin
        for action in [
            AdminUserMutationAction::Disable,
            AdminUserMutationAction::Delete,
            AdminUserMutationAction::RevokeAdmin,
        ] {
            assert_eq!(
                validate_admin_user_mutation(1, 2, 0, action),
                Err(AdminMutationGuardError::LastAdminRequired)
            );
        }
        // Safe mutations succeed when actor != target and at least 1 admin remains
        assert!(validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::Disable).is_ok());
        assert!(validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::Delete).is_ok());
        assert!(
            validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::RevokeAdmin).is_ok()
        );
        assert!(
            validate_admin_user_mutation(1, 1, 1, AdminUserMutationAction::UpdateProfile).is_ok()
        );
    }

    #[test]
    fn mail_account_password_is_sec01_encrypted_and_from_email_lowercased() {
        let cipher = StdCipherEngine::new(1, b"console-mail-master-key-32bytes!");
        let input = CreateMailAccountInput {
            name: "Primary SMTP".to_string(),
            smtp_host: "smtp.example.com".to_string(),
            smtp_port: 465,
            use_tls: true,
            username: "noreply@example.com".to_string(),
            raw_password: "SmtpSecretPassword#2026".to_string(),
            from_email: "NoReply@Example.COM".to_string(),
            from_name: "Agent System".to_string(),
            enabled: true,
            priority: 10,
        };

        let prepared = prepare_create_mail_account(&cipher, &input).expect("valid mail params");
        assert!(CREATE_MAIL_ACCOUNT_SQL.contains("INSERT INTO system.mail_accounts"));
        assert!(CREATE_MAIL_ACCOUNT_SQL.contains("VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"));
        assert_eq!(prepared.from_email, "noreply@example.com");
        let ct_str = String::from_utf8(prepared.password_ciphertext).expect("utf8 ciphertext");
        assert!(ct_str.starts_with("sec01:v1:"));
        assert!(!ct_str.contains(&input.raw_password));

        // Invalid port rejected
        let mut bad_port = input.clone();
        bad_port.smtp_port = 70000;
        assert!(prepare_create_mail_account(&cipher, &bad_port).is_err());
    }

    #[test]
    fn published_announcements_query_filters_out_drafts() {
        let sql = build_list_published_announcements_sql();
        assert!(sql.contains("FROM system.announcements"));
        assert!(sql.contains("WHERE published = true"));
    }
}
