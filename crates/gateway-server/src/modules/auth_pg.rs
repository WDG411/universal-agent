//! PostgreSQL-backed revocable session & refresh-token rotation store,
//! user profile/password update helpers, and public registration role guard.
//! Aligns 100% with `deploy/migrations/001_schema.sql` (`identity.users`,
//! `identity.sessions`, `identity.refresh_tokens`). Pure std, rustc 1.63.0 compatible.

use crate::auth::Role;
use crate::crypto::{sha256, sha256_hex, CipherEngine};
use crate::pg::{pg_opt_quote, pg_quote, pg_quote_bytea, PgClient, PgConnConfig};

/// Maximum length of stored `identity.sessions.user_agent` (per 01-auth.md).
pub const MAX_USER_AGENT_CHARS: usize = 512;

/// Forced role for all public self-registration requests (prevents privilege escalation).
pub const PUBLIC_REGISTER_ROLE: Role = Role::User;

/// Guard for public registration: always returns `Role::User`, never `Role::Admin`.
pub fn enforce_public_register_role() -> Role {
    PUBLIC_REGISTER_ROLE
}

/// Sanitize any untrusted role input on public registration paths: ignores external input
/// (even `"admin"`) and unconditionally returns `Role::User`.
pub fn sanitize_public_register_role(_requested_role: Option<&str>) -> Role {
    enforce_public_register_role()
}

/// Compute lowercase hex SHA-256 digest for a raw refresh token.
pub fn hash_refresh_token(raw_token: &str) -> String {
    sha256_hex(raw_token.as_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedSession {
    pub session_id: String,
    pub user_id: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotatedSession {
    pub session_id: String,
    pub user_id: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatedUserProfile {
    pub user_id: String,
    pub username: String,
    pub email: String,
    pub updated_at: u64,
}

/// PostgreSQL store for `identity.sessions`, `identity.refresh_tokens`, and user profile/password updates.
#[derive(Debug, Clone)]
pub struct PgRefreshSessionStore {
    pg: PgClient,
}

impl PgRefreshSessionStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    pub fn from_url(database_url: &str) -> Result<Self, String> {
        Ok(Self {
            pg: PgClient::from_url(database_url)?,
        })
    }

    pub fn from_config(cfg: &PgConnConfig) -> Result<Self, String> {
        let url = format!(
            "postgres://{}:{}@{}:{}/{}",
            cfg.user, cfg.password, cfg.host, cfg.port, cfg.database
        );
        Self::from_url(&url)
    }

    /// Create a new row in `identity.sessions` and its initial row in `identity.refresh_tokens`
    /// atomically in a single CTE statement.
    pub fn create_session(
        &self,
        user_id: &str,
        refresh_token_hash: &str,
        ttl_secs: u64,
        user_agent: Option<&str>,
        ip: Option<&str>,
    ) -> Result<CreatedSession, String> {
        let sql = build_create_session_sql(user_id, refresh_token_hash, ttl_secs, user_agent, ip)?;
        let rows = self.pg.query(&sql)?;
        let row = rows
            .first()
            .ok_or_else(|| "create_session returned no row".to_string())?;
        Ok(CreatedSession {
            session_id: row.get_str("session_id"),
            user_id: row.get_str("user_id"),
            expires_at: row.get_u64("expires_epoch").unwrap_or(0),
        })
    }

    /// Atomically rotate a refresh token with reuse detection:
    /// - If `old_token_hash` does not exist => `Err("INVALID_REFRESH_TOKEN")`.
    /// - If the token was already used (`used_at IS NOT NULL`) or its session was revoked
    ///   (`revoked_at IS NOT NULL`) => immediately revokes the entire session family and
    ///   returns `Err("REFRESH_REUSED")`.
    /// - If the session has expired => `Err("SESSION_REVOKED")`.
    /// - Otherwise marks the old token used (`used_at = now()`), inserts `new_token_hash`,
    ///   and updates `identity.sessions.last_seen_at` under `FOR UPDATE` row lock.
    pub fn rotate_refresh_token(
        &self,
        old_token_hash: &str,
        new_token_hash: &str,
        ttl_secs: u64,
    ) -> Result<RotatedSession, String> {
        validate_rotation_inputs(old_token_hash, new_token_hash, ttl_secs)?;

        let lookup_sql = build_lookup_refresh_token_sql(old_token_hash)?;
        let rows = self.pg.query(&lookup_sql)?;
        let row = rows
            .first()
            .ok_or_else(|| "INVALID_REFRESH_TOKEN".to_string())?;

        let session_id = row.get_str("session_id");
        let user_id = row.get_str("user_id");
        let is_used = row.get_bool("is_used");
        let is_revoked = row.get_bool("is_revoked");
        let is_expired = row.get_bool("is_expired");
        let expires_epoch = row.get_u64("expires_epoch").unwrap_or(0);

        match evaluate_rotation_state(is_used, is_revoked, is_expired) {
            Ok(()) => {}
            Err(code) if code == "REFRESH_REUSED" => {
                // Immediately revoke the entire session family on replay detection.
                let _ = self.revoke_session(&session_id);
                return Err("REFRESH_REUSED".to_string());
            }
            Err(code) => return Err(code),
        }

        let rotate_sql =
            build_rotate_refresh_token_sql(&session_id, old_token_hash, new_token_hash)?;
        let updated = self.pg.query(&rotate_sql)?;
        if updated.is_empty() {
            // Concurrent rotation consumed the token first -> treat as replay and revoke family.
            let _ = self.revoke_session(&session_id);
            return Err("REFRESH_REUSED".to_string());
        }

        Ok(RotatedSession {
            session_id,
            user_id,
            expires_at: expires_epoch,
        })
    }

    /// Revoke a single session (`identity.sessions.revoked_at = COALESCE(revoked_at, now())`).
    pub fn revoke_session(&self, session_id: &str) -> Result<bool, String> {
        let sql = build_revoke_session_sql(session_id)?;
        let rows = self.pg.query(&sql)?;
        Ok(!rows.is_empty())
    }

    /// Revoke all active sessions belonging to `user_id`. Returns the count of revoked sessions.
    pub fn revoke_all_user_sessions(&self, user_id: &str) -> Result<usize, String> {
        let sql = build_revoke_all_user_sessions_sql(user_id)?;
        let rows = self.pg.query(&sql)?;
        Ok(rows.len())
    }

    /// Update a user's display/username in `identity.users` (`username` column in `001_schema.sql`).
    pub fn update_user_profile(
        &self,
        user_id: &str,
        display_name: &str,
    ) -> Result<UpdatedUserProfile, String> {
        let sql = build_update_user_profile_sql(user_id, display_name)?;
        let rows = self.pg.query(&sql).map_err(|e| {
            if e.contains("duplicate key") || e.contains("unique constraint") {
                "USERNAME_ALREADY_EXISTS".to_string()
            } else {
                e
            }
        })?;
        let row = rows
            .first()
            .ok_or_else(|| "USER_NOT_FOUND".to_string())?;
        Ok(UpdatedUserProfile {
            user_id: row.get_str("id"),
            username: row.get_str("username"),
            email: row.get_str("email"),
            updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        })
    }

    /// Persist a new SEC-01 encrypted `password_hash` and `password_key_version` on `identity.users`.
    pub fn change_user_password(
        &self,
        user_id: &str,
        new_password_hash: &str,
        key_version: u16,
    ) -> Result<(), String> {
        let sql = build_change_user_password_sql(user_id, new_password_hash, key_version)?;
        let rows = self.pg.query(&sql)?;
        if rows.is_empty() {
            return Err("USER_NOT_FOUND".to_string());
        }
        Ok(())
    }

    /// Encrypt `new_plaintext_password` with `cipher` under its active key version and update `identity.users`.
    pub fn change_user_password_with_cipher(
        &self,
        user_id: &str,
        new_plaintext_password: &str,
        cipher: &dyn CipherEngine,
    ) -> Result<u16, String> {
        if new_plaintext_password.len() < 6 || new_plaintext_password.len() > 128 {
            return Err("INVALID_INPUT: password length must be 6..=128 characters".to_string());
        }
        let ver = cipher.active_key_version();
        let encrypted = cipher
            .encrypt_reversible(ver, new_plaintext_password.as_bytes())
            .map_err(|e| format!("crypto error: {}", e))?;
        self.change_user_password(user_id, &encrypted, ver)?;
        Ok(ver)
    }
}

// ============================================================================
// Pure SQL builders & state evaluation helpers (testable without live PG)
// ============================================================================

fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("INVALID_INPUT: invalid bigint user_id '{}'", user_id))
}

/// Convert a refresh-token hash string into a PostgreSQL `bytea` literal.
/// If `token_hash` is already a 64-character hex string (32-byte SHA-256 digest),
/// encodes it directly as `'\x<hex>'::bytea`; otherwise hashes it with SHA-256 first.
pub fn token_hash_to_bytea_sql(token_hash: &str) -> Result<String, String> {
    let trimmed = token_hash.trim();
    if trimmed.is_empty() {
        return Err("INVALID_INPUT: refresh token hash cannot be empty".to_string());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("'\\x{}'::bytea", trimmed.to_ascii_lowercase()))
    } else {
        let digest = sha256(trimmed.as_bytes());
        Ok(pg_quote_bytea(&digest))
    }
}

fn sanitize_user_agent(user_agent: Option<&str>) -> Option<String> {
    user_agent
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(MAX_USER_AGENT_CHARS).collect())
}

fn format_inet_sql(ip: Option<&str>) -> String {
    match ip.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(raw) => {
            if raw.parse::<std::net::IpAddr>().is_ok() {
                format!("{}::inet", pg_quote(raw))
            } else {
                "NULL".to_string()
            }
        }
        None => "NULL".to_string(),
    }
}

pub fn build_create_session_sql(
    user_id: &str,
    refresh_token_hash: &str,
    ttl_secs: u64,
    user_agent: Option<&str>,
    ip: Option<&str>,
) -> Result<String, String> {
    let uid = parse_pg_user_id(user_id)?;
    if ttl_secs == 0 {
        return Err("INVALID_INPUT: ttl_secs must be greater than 0".to_string());
    }
    let hash_bytea = token_hash_to_bytea_sql(refresh_token_hash)?;
    let ua_clean = sanitize_user_agent(user_agent);
    let ua_sql = pg_opt_quote(ua_clean.as_deref());
    let ip_sql = format_inet_sql(ip);

    Ok(format!(
        "WITH new_sess AS (\
            INSERT INTO identity.sessions (user_id, ip_address, user_agent, last_seen_at, expires_at) \
            VALUES ({}, {}, {}, now(), now() + interval '{} seconds') \
            RETURNING id, user_id, EXTRACT(EPOCH FROM expires_at)::bigint AS expires_epoch\
        ), tok AS (\
            INSERT INTO identity.refresh_tokens (token_hash, session_id) \
            SELECT {}, id FROM new_sess\
        ) \
        SELECT id::text AS session_id, user_id::text AS user_id, expires_epoch FROM new_sess",
        uid, ip_sql, ua_sql, ttl_secs, hash_bytea
    ))
}

fn validate_rotation_inputs(
    old_token_hash: &str,
    new_token_hash: &str,
    ttl_secs: u64,
) -> Result<(), String> {
    if old_token_hash.trim().is_empty() || new_token_hash.trim().is_empty() {
        return Err("INVALID_REFRESH_TOKEN".to_string());
    }
    if old_token_hash.trim().eq_ignore_ascii_case(new_token_hash.trim()) {
        return Err("INVALID_INPUT: new refresh token hash must differ from old hash".to_string());
    }
    if ttl_secs == 0 {
        return Err("INVALID_INPUT: ttl_secs must be greater than 0".to_string());
    }
    Ok(())
}

pub fn build_lookup_refresh_token_sql(old_token_hash: &str) -> Result<String, String> {
    let hash_bytea = token_hash_to_bytea_sql(old_token_hash)?;
    Ok(format!(
        "SELECT rt.session_id::text AS session_id, \
                s.user_id::text AS user_id, \
                (rt.used_at IS NOT NULL) AS is_used, \
                (s.revoked_at IS NOT NULL) AS is_revoked, \
                (now() >= s.expires_at) AS is_expired, \
                EXTRACT(EPOCH FROM s.expires_at)::bigint AS expires_epoch \
         FROM identity.refresh_tokens rt \
         JOIN identity.sessions s ON s.id = rt.session_id \
         WHERE rt.token_hash = {} \
         LIMIT 1",
        hash_bytea
    ))
}

/// Evaluate whether a refresh token row may rotate or must trigger family revocation.
pub fn evaluate_rotation_state(
    is_used: bool,
    is_revoked: bool,
    is_expired: bool,
) -> Result<(), String> {
    if is_used || is_revoked {
        return Err("REFRESH_REUSED".to_string());
    }
    if is_expired {
        return Err("SESSION_REVOKED".to_string());
    }
    Ok(())
}

pub fn build_rotate_refresh_token_sql(
    session_id: &str,
    old_token_hash: &str,
    new_token_hash: &str,
) -> Result<String, String> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Err("INVALID_INPUT: session_id cannot be empty".to_string());
    }
    let old_bytea = token_hash_to_bytea_sql(old_token_hash)?;
    let new_bytea = token_hash_to_bytea_sql(new_token_hash)?;

    Ok(format!(
        "WITH locked_sess AS (\
            SELECT id FROM identity.sessions \
            WHERE id = {}::uuid AND revoked_at IS NULL AND now() < expires_at \
            FOR UPDATE\
        ), mark_used AS (\
            UPDATE identity.refresh_tokens \
            SET used_at = now() \
            WHERE token_hash = {} AND session_id IN (SELECT id FROM locked_sess) AND used_at IS NULL \
            RETURNING session_id\
        ), ins_new AS (\
            INSERT INTO identity.refresh_tokens (token_hash, session_id) \
            SELECT {}, session_id FROM mark_used \
            RETURNING session_id\
        ), touch_sess AS (\
            UPDATE identity.sessions \
            SET last_seen_at = now() \
            WHERE id IN (SELECT session_id FROM ins_new)\
        ) \
        SELECT session_id::text AS session_id FROM ins_new",
        pg_quote(sid),
        old_bytea,
        new_bytea
    ))
}

pub fn build_revoke_session_sql(session_id: &str) -> Result<String, String> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Err("INVALID_INPUT: session_id cannot be empty".to_string());
    }
    Ok(format!(
        "UPDATE identity.sessions \
         SET revoked_at = COALESCE(revoked_at, now()) \
         WHERE id = {}::uuid \
         RETURNING id::text AS id",
        pg_quote(sid)
    ))
}

pub fn build_revoke_all_user_sessions_sql(user_id: &str) -> Result<String, String> {
    let uid = parse_pg_user_id(user_id)?;
    Ok(format!(
        "UPDATE identity.sessions \
         SET revoked_at = now() \
         WHERE user_id = {} AND revoked_at IS NULL \
         RETURNING id::text AS id",
        uid
    ))
}

pub fn build_update_user_profile_sql(user_id: &str, display_name: &str) -> Result<String, String> {
    let uid = parse_pg_user_id(user_id)?;
    let trimmed = display_name.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 80 {
        return Err("INVALID_INPUT: display_name must be 2..=80 characters".to_string());
    }
    Ok(format!(
        "UPDATE identity.users \
         SET username = {}, updated_at = now() \
         WHERE id = {} \
         RETURNING id::text AS id, username, email, \
                   EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
        pg_quote(trimmed),
        uid
    ))
}

pub fn build_change_user_password_sql(
    user_id: &str,
    new_password_hash: &str,
    key_version: u16,
) -> Result<String, String> {
    let uid = parse_pg_user_id(user_id)?;
    let hash_trimmed = new_password_hash.trim();
    if hash_trimmed.is_empty() {
        return Err("INVALID_INPUT: new_password_hash cannot be empty".to_string());
    }
    if key_version == 0 {
        return Err("INVALID_INPUT: key_version must be >= 1".to_string());
    }
    let ver_label = format!("v{}", key_version);
    Ok(format!(
        "UPDATE identity.users \
         SET password_hash = {}, password_key_version = {}, updated_at = now() \
         WHERE id = {} \
         RETURNING id::text AS id",
        pg_quote(hash_trimmed),
        pg_quote(&ver_label),
        uid
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_register_role_guard_always_enforces_user() {
        assert_eq!(PUBLIC_REGISTER_ROLE, Role::User);
        assert_eq!(enforce_public_register_role(), Role::User);
        assert_eq!(sanitize_public_register_role(Some("admin")), Role::User);
        assert_eq!(sanitize_public_register_role(Some("ADMIN")), Role::User);
        assert_eq!(sanitize_public_register_role(None), Role::User);
    }

    #[test]
    fn hashes_refresh_token_and_formats_bytea() {
        let hex = hash_refresh_token("rt_secret_sample_token");
        assert_eq!(hex.len(), 64);
        let bytea = token_hash_to_bytea_sql(&hex).unwrap();
        assert_eq!(bytea, format!("'\\x{}'::bytea", hex));

        // Non-hex input is deterministically hashed into a 32-byte bytea literal.
        let fallback = token_hash_to_bytea_sql("raw-opaque-token").unwrap();
        assert!(fallback.starts_with("'\\x"));
        assert!(fallback.ends_with("'::bytea"));
        assert!(token_hash_to_bytea_sql("   ").is_err());
    }

    #[test]
    fn builds_create_session_sql_with_escaping_and_ua_truncation() {
        let long_ua = "A".repeat(600);
        let h = hash_refresh_token("rt0");
        let sql = build_create_session_sql(
            "1001",
            &h,
            604_800,
            Some(&long_ua),
            Some("203.0.113.10"),
        )
        .unwrap();

        assert!(sql.contains("INSERT INTO identity.sessions"));
        assert!(sql.contains("INSERT INTO identity.refresh_tokens"));
        assert!(sql.contains("VALUES (1001, '203.0.113.10'::inet,"));
        assert!(sql.contains("interval '604800 seconds'"));
        assert!(sql.contains(&format!("'\\x{}'::bytea", h)));
        // UA truncated to 512 chars
        assert!(!sql.contains(&"A".repeat(513)));
        assert!(sql.contains(&"A".repeat(512)));

        // Invalid IP safely degrades to NULL instead of SQL injection
        let sql_bad_ip = build_create_session_sql(
            "1001",
            &h,
            3600,
            None,
            Some("1.2.3.4'; DROP TABLE identity.users;--"),
        )
        .unwrap();
        assert!(sql_bad_ip.contains("VALUES (1001, NULL, NULL,"));

        // Invalid user_id or zero ttl rejected
        assert!(build_create_session_sql("not-a-num", &h, 3600, None, None).is_err());
        assert!(build_create_session_sql("1001", &h, 0, None, None).is_err());
    }

    #[test]
    fn detects_refresh_token_reuse_and_builds_atomic_rotation_sql() {
        assert_eq!(evaluate_rotation_state(false, false, false), Ok(()));
        assert_eq!(
            evaluate_rotation_state(true, false, false),
            Err("REFRESH_REUSED".to_string())
        );
        assert_eq!(
            evaluate_rotation_state(false, true, false),
            Err("REFRESH_REUSED".to_string())
        );
        assert_eq!(
            evaluate_rotation_state(false, false, true),
            Err("SESSION_REVOKED".to_string())
        );

        let h1 = hash_refresh_token("rt1");
        let h2 = hash_refresh_token("rt2");
        assert!(validate_rotation_inputs(&h1, &h1, 3600).is_err());
        assert!(validate_rotation_inputs(&h1, &h2, 3600).is_ok());

        let sql = build_rotate_refresh_token_sql(
            "550e8400-e29b-41d4-a716-446655440000",
            &h1,
            &h2,
        )
        .unwrap();
        assert!(sql.contains("FOR UPDATE"));
        assert!(sql.contains("SET used_at = now()"));
        assert!(sql.contains("AND used_at IS NULL"));
        assert!(sql.contains("INSERT INTO identity.refresh_tokens"));
        assert!(sql.contains("SET last_seen_at = now()"));
    }

    #[test]
    fn builds_revoke_profile_and_password_sql() {
        let rev_one = build_revoke_session_sql("550e8400-e29b-41d4-a716-446655440000").unwrap();
        assert!(rev_one.contains("UPDATE identity.sessions"));
        assert!(rev_one.contains("COALESCE(revoked_at, now())"));

        let rev_all = build_revoke_all_user_sessions_sql("42").unwrap();
        assert!(rev_all.contains("WHERE user_id = 42 AND revoked_at IS NULL"));

        let prof = build_update_user_profile_sql("42", "alice's_new_name").unwrap();
        assert!(prof.contains("UPDATE identity.users"));
        assert!(prof.contains("SET username = 'alice''s_new_name'"));
        assert!(prof.contains("WHERE id = 42"));
        assert!(build_update_user_profile_sql("42", "a").is_err());

        let pwd = build_change_user_password_sql("42", "sec01:v2:abc:def:ghi", 2).unwrap();
        assert!(pwd.contains("password_hash = 'sec01:v2:abc:def:ghi'"));
        assert!(pwd.contains("password_key_version = 'v2'"));
        assert!(build_change_user_password_sql("42", "", 1).is_err());
        assert!(build_change_user_password_sql("42", "sec01:v1:x", 0).is_err());
    }
}
