//! PostgreSQL-backed revocable session & refresh-token rotation store,
//! user profile/password update helpers, and public registration role guard.
//! Aligns 100% with `deploy/migrations/001_schema.sql` (`identity.users`,
//! `identity.sessions`, `identity.refresh_tokens`). Pure std, rustc 1.63.0 compatible.

use std::net::IpAddr;

use crate::auth::Role;
use crate::crypto::{hex_encode, sha256, sha256_hex, CipherEngine};
use crate::pg::{PgClient, PgConnConfig};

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
    pub async fn create_session(
        &self,
        user_id: &str,
        refresh_token_hash: &str,
        ttl_secs: u64,
        user_agent: Option<&str>,
        ip: Option<&str>,
    ) -> Result<CreatedSession, String> {
        let (uid, ip_addr, ua_clean, ttl_i64, hash_bytes) =
            validate_create_session_inputs(user_id, refresh_token_hash, ttl_secs, user_agent, ip)?;
        let rows = self
            .pg
            .query_params(
                CREATE_SESSION_SQL,
                &[&uid, &ip_addr, &ua_clean, &ttl_i64, &hash_bytes],
            )
            .await?;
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
    pub async fn rotate_refresh_token(
        &self,
        old_token_hash: &str,
        new_token_hash: &str,
        ttl_secs: u64,
    ) -> Result<RotatedSession, String> {
        validate_rotation_inputs(old_token_hash, new_token_hash, ttl_secs)?;

        let old_bytes = token_hash_to_bytes(old_token_hash)?;
        let new_bytes = token_hash_to_bytes(new_token_hash)?;

        let rows = self
            .pg
            .query_params(LOOKUP_REFRESH_TOKEN_SQL, &[&old_bytes])
            .await?;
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
                let _ = self.revoke_session(&session_id).await;
                return Err("REFRESH_REUSED".to_string());
            }
            Err(code) => return Err(code),
        }

        let sid = session_id.trim();
        if sid.is_empty() {
            return Err("INVALID_INPUT: session_id cannot be empty".to_string());
        }
        let updated = self
            .pg
            .query_params(ROTATE_REFRESH_TOKEN_SQL, &[&sid, &old_bytes, &new_bytes])
            .await?;
        if updated.is_empty() {
            // Concurrent rotation consumed the token first -> treat as replay and revoke family.
            let _ = self.revoke_session(&session_id).await;
            return Err("REFRESH_REUSED".to_string());
        }

        Ok(RotatedSession {
            session_id,
            user_id,
            expires_at: expires_epoch,
        })
    }

    /// Revoke a single session (`identity.sessions.revoked_at = COALESCE(revoked_at, now())`).
    pub async fn revoke_session(&self, session_id: &str) -> Result<bool, String> {
        let sid = session_id.trim();
        if sid.is_empty() {
            return Err("INVALID_INPUT: session_id cannot be empty".to_string());
        }
        let rows = self.pg.query_params(REVOKE_SESSION_SQL, &[&sid]).await?;
        Ok(!rows.is_empty())
    }

    /// Revoke all active sessions belonging to `user_id`. Returns the count of revoked sessions.
    pub async fn revoke_all_user_sessions(&self, user_id: &str) -> Result<usize, String> {
        let uid = parse_pg_user_id(user_id)?;
        let rows = self
            .pg
            .query_params(REVOKE_ALL_USER_SESSIONS_SQL, &[&uid])
            .await?;
        Ok(rows.len())
    }

    /// Update a user's display/username in `identity.users` (`username` column in `001_schema.sql`).
    pub async fn update_user_profile(
        &self,
        user_id: &str,
        display_name: &str,
    ) -> Result<UpdatedUserProfile, String> {
        let (uid, trimmed) = validate_update_user_profile_inputs(user_id, display_name)?;
        let rows = self
            .pg
            .query_params(UPDATE_USER_PROFILE_SQL, &[&trimmed, &uid])
            .await
            .map_err(|e| {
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
    pub async fn change_user_password(
        &self,
        user_id: &str,
        new_password_hash: &str,
        key_version: u16,
    ) -> Result<(), String> {
        let (uid, hash_trimmed, ver_label) =
            validate_change_user_password_inputs(user_id, new_password_hash, key_version)?;
        let rows = self
            .pg
            .query_params(CHANGE_USER_PASSWORD_SQL, &[&hash_trimmed, &ver_label, &uid])
            .await?;
        if rows.is_empty() {
            return Err("USER_NOT_FOUND".to_string());
        }
        Ok(())
    }

    /// Encrypt `new_plaintext_password` with `cipher` under its active key version and update `identity.users`.
    pub async fn change_user_password_with_cipher(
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
        self.change_user_password(user_id, &encrypted, ver).await?;
        Ok(ver)
    }
}

// ============================================================================\n// Parameterized SQL templates & state evaluation helpers (testable without live PG)\n// ============================================================================\n
const CREATE_SESSION_SQL: &str =
    "WITH new_sess AS (\
        INSERT INTO identity.sessions (user_id, ip_address, user_agent, last_seen_at, expires_at) \
        VALUES ($1, $2, $3, now(), now() + ($4::bigint * interval '1 second')) \
        RETURNING id, user_id, EXTRACT(EPOCH FROM expires_at)::bigint AS expires_epoch\
    ), tok AS (\
        INSERT INTO identity.refresh_tokens (token_hash, session_id) \
        SELECT $5, id FROM new_sess\
    ) \
    SELECT id::text AS session_id, user_id::text AS user_id, expires_epoch FROM new_sess";

const LOOKUP_REFRESH_TOKEN_SQL: &str =
    "SELECT rt.session_id::text AS session_id, \
            s.user_id::text AS user_id, \
            (rt.used_at IS NOT NULL) AS is_used, \
            (s.revoked_at IS NOT NULL) AS is_revoked, \
            (now() >= s.expires_at) AS is_expired, \
            EXTRACT(EPOCH FROM s.expires_at)::bigint AS expires_epoch \
     FROM identity.refresh_tokens rt \
     JOIN identity.sessions s ON s.id = rt.session_id \
     WHERE rt.token_hash = $1 \
     LIMIT 1";

const ROTATE_REFRESH_TOKEN_SQL: &str =
    "WITH locked_sess AS (\
        SELECT id FROM identity.sessions \
        WHERE id = $1::uuid AND revoked_at IS NULL AND now() < expires_at \
        FOR UPDATE\
    ), mark_used AS (\
        UPDATE identity.refresh_tokens \
        SET used_at = now() \
        WHERE token_hash = $2 AND session_id IN (SELECT id FROM locked_sess) AND used_at IS NULL \
        RETURNING session_id\
    ), ins_new AS (\
        INSERT INTO identity.refresh_tokens (token_hash, session_id) \
        SELECT $3, session_id FROM mark_used \
        RETURNING session_id\
    ), touch_sess AS (\
        UPDATE identity.sessions \
        SET last_seen_at = now() \
        WHERE id IN (SELECT session_id FROM ins_new)\
    ) \
    SELECT session_id::text AS session_id FROM ins_new";

const REVOKE_SESSION_SQL: &str =
    "UPDATE identity.sessions \
     SET revoked_at = COALESCE(revoked_at, now()) \
     WHERE id = $1::uuid \
     RETURNING id::text AS id";

const REVOKE_ALL_USER_SESSIONS_SQL: &str =
    "UPDATE identity.sessions \
     SET revoked_at = now() \
     WHERE user_id = $1 AND revoked_at IS NULL \
     RETURNING id::text AS id";

const UPDATE_USER_PROFILE_SQL: &str =
    "UPDATE identity.users \
     SET username = $1, updated_at = now() \
     WHERE id = $2 \
     RETURNING id::text AS id, username, email, \
               EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

const CHANGE_USER_PASSWORD_SQL: &str =
    "UPDATE identity.users \
     SET password_hash = $1, password_key_version = $2, updated_at = now() \
     WHERE id = $3 \
     RETURNING id::text AS id";

fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("INVALID_INPUT: invalid bigint user_id '{}'", user_id))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Convert a refresh-token hash string into raw 32-byte `bytea` bytes for `$n` binding.
/// If `token_hash` is already a 64-character hex string (32-byte SHA-256 digest),
/// decodes it directly; otherwise hashes it with SHA-256 first.
pub fn token_hash_to_bytes(token_hash: &str) -> Result<Vec<u8>, String> {
    let trimmed = token_hash.trim();
    if trimmed.is_empty() {
        return Err("INVALID_INPUT: refresh token hash cannot be empty".to_string());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes = trimmed.as_bytes();
        let mut out = Vec::with_capacity(32);
        let mut i = 0;
        while i < 64 {
            let hi = hex_nibble(bytes[i]).unwrap_or(0);
            let lo = hex_nibble(bytes[i + 1]).unwrap_or(0);
            out.push((hi << 4) | lo);
            i += 2;
        }
        Ok(out)
    } else {
        Ok(sha256(trimmed.as_bytes()).to_vec())
    }
}

/// Convert a refresh-token hash string into a PostgreSQL hex `bytea` literal.
pub fn token_hash_to_bytea_sql(token_hash: &str) -> Result<String, String> {
    let bytes = token_hash_to_bytes(token_hash)?;
    Ok(format!("'\\x{}'::bytea", hex_encode(&bytes)))
}

fn sanitize_user_agent(user_agent: Option<&str>) -> Option<String> {
    user_agent
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(MAX_USER_AGENT_CHARS).collect())
}

fn parse_optional_ip(ip: Option<&str>) -> Option<IpAddr> {
    ip.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .and_then(|raw| raw.parse::<IpAddr>().ok())
}

pub(crate) fn validate_create_session_inputs(
    user_id: &str,
    refresh_token_hash: &str,
    ttl_secs: u64,
    user_agent: Option<&str>,
    ip: Option<&str>,
) -> Result<(i64, Option<IpAddr>, Option<String>, i64, Vec<u8>), String> {
    let uid = parse_pg_user_id(user_id)?;
    if ttl_secs == 0 {
        return Err("INVALID_INPUT: ttl_secs must be greater than 0".to_string());
    }
    let ttl_i64 = i64::try_from(ttl_secs)
        .map_err(|_| "INVALID_INPUT: ttl_secs overflow".to_string())?;
    let hash_bytes = token_hash_to_bytes(refresh_token_hash)?;
    let ua_clean = sanitize_user_agent(user_agent);
    let ip_addr = parse_optional_ip(ip);
    Ok((uid, ip_addr, ua_clean, ttl_i64, hash_bytes))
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

/// Retained for legacy callers outside this module (`http_auth.rs`) until migrated to `query_params`.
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

pub(crate) fn validate_update_user_profile_inputs(
    user_id: &str,
    display_name: &str,
) -> Result<(i64, String), String> {
    let uid = parse_pg_user_id(user_id)?;
    let trimmed = display_name.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 80 {
        return Err("INVALID_INPUT: display_name must be 2..=80 characters".to_string());
    }
    Ok((uid, trimmed.to_string()))
}

pub(crate) fn validate_change_user_password_inputs(
    user_id: &str,
    new_password_hash: &str,
    key_version: u16,
) -> Result<(i64, String, String), String> {
    let uid = parse_pg_user_id(user_id)?;
    let hash_trimmed = new_password_hash.trim();
    if hash_trimmed.is_empty() {
        return Err("INVALID_INPUT: new_password_hash cannot be empty".to_string());
    }
    if key_version == 0 {
        return Err("INVALID_INPUT: key_version must be >= 1".to_string());
    }
    let ver_label = format!("v{}", key_version);
    Ok((uid, hash_trimmed.to_string(), ver_label))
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
        let (uid, ip_addr, ua, ttl_i64, hash_bytes) = validate_create_session_inputs(
            "1001",
            &h,
            604_800,
            Some(&long_ua),
            Some("203.0.113.10"),
        )
        .unwrap();

        assert!(CREATE_SESSION_SQL.contains("INSERT INTO identity.sessions"));
        assert!(CREATE_SESSION_SQL.contains("INSERT INTO identity.refresh_tokens"));
        assert!(CREATE_SESSION_SQL.contains("VALUES ($1, $2, $3, now(), now() + ($4::bigint * interval '1 second'))"));
        assert_eq!(uid, 1001);
        assert_eq!(ip_addr, Some("203.0.113.10".parse().unwrap()));
        assert_eq!(ttl_i64, 604_800);
        assert_eq!(hash_bytes.len(), 32);
        // UA truncated to 512 chars
        assert_eq!(ua.as_deref(), Some("A".repeat(512).as_str()));

        // Invalid IP safely degrades to None instead of SQL injection
        let (_, bad_ip, bad_ua, _, _) = validate_create_session_inputs(
            "1001",
            &h,
            3600,
            None,
            Some("1.2.3.4'; DROP TABLE identity.users;--"),
        )
        .unwrap();
        assert_eq!(bad_ip, None);
        assert_eq!(bad_ua, None);

        // Invalid user_id or zero ttl rejected
        assert!(validate_create_session_inputs("not-a-num", &h, 3600, None, None).is_err());
        assert!(validate_create_session_inputs("1001", &h, 0, None, None).is_err());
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

        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("FOR UPDATE"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("WHERE id = $1::uuid"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("SET used_at = now()"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("WHERE token_hash = $2"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("AND used_at IS NULL"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("INSERT INTO identity.refresh_tokens"));
        assert!(ROTATE_REFRESH_TOKEN_SQL.contains("SET last_seen_at = now()"));
    }

    #[test]
    fn builds_revoke_profile_and_password_sql() {
        assert!(REVOKE_SESSION_SQL.contains("UPDATE identity.sessions"));
        assert!(REVOKE_SESSION_SQL.contains("COALESCE(revoked_at, now())"));
        assert!(REVOKE_SESSION_SQL.contains("WHERE id = $1::uuid"));

        assert!(REVOKE_ALL_USER_SESSIONS_SQL.contains("WHERE user_id = $1 AND revoked_at IS NULL"));

        let (uid, name) = validate_update_user_profile_inputs("42", "alice's_new_name").unwrap();
        assert_eq!(uid, 42);
        assert_eq!(name, "alice's_new_name");
        assert!(UPDATE_USER_PROFILE_SQL.contains("SET username = $1, updated_at = now()"));
        assert!(UPDATE_USER_PROFILE_SQL.contains("WHERE id = $2"));
        assert!(validate_update_user_profile_inputs("42", "a").is_err());

        let (puid, phash, pver) =
            validate_change_user_password_inputs("42", "sec01:v2:abc:def:ghi", 2).unwrap();
        assert_eq!(puid, 42);
        assert_eq!(phash, "sec01:v2:abc:def:ghi");
        assert_eq!(pver, "v2");
        assert!(CHANGE_USER_PASSWORD_SQL.contains("password_hash = $1, password_key_version = $2"));
        assert!(validate_change_user_password_inputs("42", "", 1).is_err());
        assert!(validate_change_user_password_inputs("42", "sec01:v1:x", 0).is_err());
    }
}
