//! Authentication, revocable sessions, SEC-01 password storage, and RBAC (`User` / `Admin`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::crypto::{sign_jwt_hs256, unix_now_secs, CipherEngine, JwtClaims};
use crate::infra::redis_pool::RedisPool;
mod tokens;
mod types;
pub use types::{
    AuthError, AuthPrincipal, LoginResponse, Role, SessionRecord, SessionStore, UserRecord, UserStore,
};

const MAX_EMAIL_CODE_ATTEMPTS: u8 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct StoredRefreshToken {
    pub(super) session_id: String,
    pub(super) user_id: String,
    pub(super) expires_at: u64,
    used: bool,
}

/// Core authentication & RBAC service.
pub struct AuthService {
    users: Arc<dyn UserStore>,
    sessions: Arc<dyn SessionStore>,
    cipher: Arc<dyn CipherEngine>,
    jwt_secret: Vec<u8>,
    jwt_ttl_secs: u64,
    id_seq: AtomicU64,
    redis_pool: Option<RedisPool>,
}

const LOGIN_MAX_FAILURES: i64 = 8;
const LOGIN_LOCKOUT_SECS: u64 = 300;

impl AuthService {
    pub fn new(
        users: Arc<dyn UserStore>,
        sessions: Arc<dyn SessionStore>,
        cipher: Arc<dyn CipherEngine>,
        jwt_secret: Vec<u8>,
        jwt_ttl_secs: u64,
    ) -> Self {
        Self {
            users,
            sessions,
            cipher,
            jwt_secret,
            jwt_ttl_secs,
            id_seq: AtomicU64::new(1),
            redis_pool: None,
        }
    }

    fn redis_login_fail_key(key: &str) -> String {
        format!("auth:login_fail:{key}")
    }

    fn redis_login_lock_key(key: &str) -> String {
        format!("auth:login_lock:{key}")
    }

    /// Attach a production [`RedisPool`]. When present, email verification codes and
    /// refresh tokens strictly use Redis and never write to in-memory `RwLock<BTreeMap>` maps.
    pub fn with_redis_pool(mut self, redis_pool: Option<RedisPool>) -> Self {
        self.redis_pool = redis_pool;
        self
    }

    pub fn has_redis_pool(&self) -> bool {
        self.redis_pool.is_some()
    }

    fn redis_email_cooldown_key(email_norm: &str) -> String {
        format!("auth:cooldown:{email_norm}")
    }

    fn redis_email_code_key(email_norm: &str) -> String {
        format!("auth:email_code:{email_norm}")
    }

    fn redis_email_attempts_key(email_norm: &str) -> String {
        format!("auth:email_code_attempts:{email_norm}")
    }

    pub(super) fn redis_refresh_key(token_hash: &str) -> String {
        format!("auth:refresh:{token_hash}")
    }

    pub(super) fn redis_user_refresh_key(user_id: &str) -> String {
        format!("auth:user_refresh:{user_id}")
    }

    pub(super) fn redis_session_refresh_key(session_id: &str) -> String {
        format!("auth:sess_refresh:{session_id}")
    }

    pub fn user_store(&self) -> &Arc<dyn UserStore> {
        &self.users
    }

    pub fn session_store(&self) -> &Arc<dyn SessionStore> {
        &self.sessions
    }

    pub fn cipher(&self) -> &Arc<dyn CipherEngine> {
        &self.cipher
    }


    fn generate_random_6digit_code() -> Result<String, AuthError> {
        use std::io::Read;
        let mut f = std::fs::File::open("/dev/urandom").map_err(|_| {
            AuthError::InvalidInput("failed to open /dev/urandom for verification code".to_string())
        })?;
        const RANGE: u32 = 900_000;
        const LIMIT: u32 = u32::MAX - (u32::MAX % RANGE);
        let mut buf = [0u8; 4];
        loop {
            f.read_exact(&mut buf).map_err(|_| {
                AuthError::InvalidInput(
                    "failed to read /dev/urandom for verification code".to_string(),
                )
            })?;
            let val = u32::from_le_bytes(buf);
            if val < LIMIT {
                return Ok(format!("{:06}", (val % RANGE) + 100_000));
            }
        }
    }

    /// Issue a 6-digit email verification code (60s cooldown, 10min TTL).
    /// When Redis is configured (`self.redis_pool.is_some()`), strictly uses Redis
    /// without touching the in-memory `email_codes` map.
    pub async fn issue_email_code(&self, email: &str) -> Result<String, AuthError> {
        let email_norm = email.trim().to_ascii_lowercase();
        if !email_norm.contains('@') || !email_norm.contains('.') || email_norm.len() < 5 {
            return Err(AuthError::InvalidInput("invalid email address".to_string()));
        }
        if let Some(ref pool) = self.redis_pool {
            let cooldown_key = Self::redis_email_cooldown_key(&email_norm);
            let code_key = Self::redis_email_code_key(&email_norm);
            let attempts_key = Self::redis_email_attempts_key(&email_norm);
            let code = Self::generate_random_6digit_code()?;
            match pool.set_nx_ex(&cooldown_key, "1", 60).await {
                Ok(false) => return Err(AuthError::RateLimited(60)),
                Ok(true) => {
                    if let Err(err) = pool.set_ex(&code_key, &code, 600).await {
                        eprintln!(
                            "[auth] redis set_ex email code failed for {}: {}",
                            email_norm, err
                        );
                        return Err(AuthError::InvalidInput(format!(
                            "verification code store unavailable: {}",
                            err
                        )));
                    }
                    let _ = pool.del(&attempts_key).await;
                    return Ok(code);
                }
                Err(err) => {
                    eprintln!(
                        "[auth] redis set_nx_ex cooldown failed for {}: {}",
                        email_norm, err
                    );
                    return Err(AuthError::InvalidInput(format!(
                        "verification code store unavailable: {}",
                        err
                    )));
                }
            }
        }
        Err(AuthError::InvalidInput("redis verification code store unavailable".to_string()))
    }

    /// Verify and consume a 6-digit email verification code.
    /// When Redis is configured (`self.redis_pool.is_some()`), strictly uses Redis
    /// without touching the in-memory `email_codes` map.
    pub async fn verify_email_code(&self, email: &str, code: &str) -> Result<(), AuthError> {
        let email_norm = email.trim().to_ascii_lowercase();
        let code_norm = code.trim();
        if code_norm.is_empty() {
            return Err(AuthError::InvalidVerificationCode(
                "verification code is required".to_string(),
            ));
        }
        if let Some(ref pool) = self.redis_pool {
            let code_key = Self::redis_email_code_key(&email_norm);
            let attempts_key = Self::redis_email_attempts_key(&email_norm);
            let stored = match pool.get(&code_key).await {
                Ok(Some(v)) => v,
                Ok(None) => {
                    return Err(AuthError::InvalidVerificationCode(
                        "code not found or expired".to_string(),
                    ));
                }
                Err(err) => {
                    eprintln!(
                        "[auth] redis get email code failed for {}: {}",
                        email_norm, err
                    );
                    return Err(AuthError::InvalidVerificationCode(
                        "verification service unavailable".to_string(),
                    ));
                }
            };
            if crate::crypto::constant_time_eq(stored.as_bytes(), code_norm.as_bytes()) {
                let _ = pool.del(&code_key).await;
                let _ = pool.del(&attempts_key).await;
                return Ok(());
            }
            let attempts = pool.incr_with_ttl(&attempts_key, 600).await.unwrap_or(1);
            if attempts >= i64::from(MAX_EMAIL_CODE_ATTEMPTS) {
                let _ = pool.del(&code_key).await;
                let _ = pool.del(&attempts_key).await;
                return Err(AuthError::InvalidVerificationCode(
                    "too many failed attempts; verification code invalidated".to_string(),
                ));
            }
            return Err(AuthError::InvalidVerificationCode(
                "incorrect verification code".to_string(),
            ));
        }
        Err(AuthError::InvalidVerificationCode("redis verification service unavailable".to_string()))
    }

    /// Register a new user with SEC-01 reversible encrypted password storage.
    pub async fn register(
        &self,
        username: &str,
        email: &str,
        password: &str,
        role: Role,
    ) -> Result<UserRecord, AuthError> {
        let username = username.trim();
        let email = email.trim();
        if username.len() < 2 {
            return Err(AuthError::InvalidInput(
                "username must be at least 2 characters".to_string(),
            ));
        }
        if !email.contains('@') || email.len() < 5 {
            return Err(AuthError::InvalidInput("invalid email address".to_string()));
        }
        if password.len() < 6 {
            return Err(AuthError::InvalidInput(
                "password must be at least 6 characters".to_string(),
            ));
        }

        let key_ver = self.cipher.active_key_version();
        let password_hash = self
            .cipher
            .encrypt_reversible(key_ver, password.as_bytes())?;
        let now = unix_now_secs();
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);

        let record = UserRecord {
            id: format!("usr_{:06}", seq),
            username: username.to_string(),
            email: email.to_string(),
            password_hash,
            password_key_version: key_ver,
            role,
            is_active: true,
            created_at: now,
            updated_at: now,
        };
        self.users.insert_user(record).await
    }

    /// Check distributed Redis login lockout (`auth:login_lock:{key}`).
    async fn check_login_lockout(&self, key: &str) -> Result<(), AuthError> {
        let Some(ref pool) = self.redis_pool else {
            return Ok(());
        };
        let lock_key = Self::redis_login_lock_key(key);
        match pool.ttl(&lock_key).await {
            Ok(secs) if secs > 0 => Err(AuthError::RateLimited(secs as u64)),
            Ok(_) => Ok(()),
            Err(err) => {
                eprintln!("[auth] redis check_login_lockout failed for {}: {}", key, err);
                Ok(())
            }
        }
    }

    /// Record a failed login attempt in Redis (`auth:login_fail:{key}`) and lock for
    /// `LOGIN_LOCKOUT_SECS` once `LOGIN_MAX_FAILURES` is reached.
    async fn record_login_failure(&self, key: &str) {
        let Some(ref pool) = self.redis_pool else {
            return;
        };
        let fail_key = Self::redis_login_fail_key(key);
        let lock_key = Self::redis_login_lock_key(key);
        match pool.incr_with_ttl(&fail_key, LOGIN_LOCKOUT_SECS).await {
            Ok(count) if count >= LOGIN_MAX_FAILURES => {
                let _ = pool.set_ex(&lock_key, "1", LOGIN_LOCKOUT_SECS).await;
                let _ = pool.del(&fail_key).await;
            }
            Ok(_) => {}
            Err(err) => {
                eprintln!("[auth] redis record_login_failure failed for {}: {}", key, err);
            }
        }
    }

    async fn clear_login_failures(&self, key: &str) {
        let Some(ref pool) = self.redis_pool else {
            return;
        };
        let _ = pool.del(&Self::redis_login_fail_key(key)).await;
        let _ = pool.del(&Self::redis_login_lock_key(key)).await;
    }

    pub(super) fn generate_session_id(&self, now: u64) -> String {
        use rand::RngCore;
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let mut rnd = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut rnd);
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        format!("sess_{:06}_{}_{}", seq, now, hex)
    }

    /// Authenticate by username or email, issuing an HS256 JWT backed by a revocable session.
    pub async fn login(
        &self,
        username_or_email: &str,
        password: &str,
    ) -> Result<LoginResponse, AuthError> {
        let lock_key = username_or_email.trim().to_ascii_lowercase();
        self.check_login_lockout(&lock_key).await?;

        let user = match self.users.find_by_identifier(username_or_email).await {
            Some(u) => u,
            None => {
                self.record_login_failure(&lock_key).await;
                return Err(AuthError::InvalidCredentials);
            }
        };
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }

        let (_, stored_plain) = self.cipher.decrypt_reversible(&user.password_hash)?;
        if !crate::crypto::constant_time_eq(&stored_plain, password.as_bytes()) {
            self.record_login_failure(&lock_key).await;
            return Err(AuthError::InvalidCredentials);
        }
        self.clear_login_failures(&lock_key).await;

        let now = unix_now_secs();
        let exp = now + self.jwt_ttl_secs;
        let session_id = self.generate_session_id(now);

        self.sessions
            .save_session(SessionRecord {
                session_id: session_id.clone(),
                user_id: user.id.clone(),
                role: user.role,
                issued_at: now,
                expires_at: exp,
                revoked_at: None,
            })
            .await;

        let claims = JwtClaims {
            sub: user.id.clone(),
            jti: session_id.clone(),
            role: user.role.as_str().to_string(),
            iat: now,
            exp,
        };
        let access_token = sign_jwt_hs256(&claims, &self.jwt_secret);

        Ok(LoginResponse {
            access_token,
            session_id,
            user_id: user.id,
            username: user.username,
            role: user.role,
            expires_at: exp,
        })
    }

    /// Verify a plaintext password directly against the user's stored SEC-01 ciphertext
    /// without creating a new session.
    pub async fn verify_user_password(&self, user_id: &str, password: &str) -> Result<(), AuthError> {
        let user = self
            .users
            .find_by_id(user_id)
            .await
            .ok_or(AuthError::InvalidCredentials)?;
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }
        let (_, stored_plain) = self.cipher.decrypt_reversible(&user.password_hash)?;
        if !crate::crypto::constant_time_eq(&stored_plain, password.as_bytes()) {
            return Err(AuthError::InvalidCredentials);
        }
        Ok(())
    }

    /// Revoke all access and refresh sessions belonging to `user_id`.
    pub async fn revoke_all_user_sessions(&self, user_id: &str) -> usize {
        if let Some(ref pool) = self.redis_pool {
            let user_key = Self::redis_user_refresh_key(user_id);
            match pool.smembers(&user_key).await {
                Ok(hashes) => {
                    for h in &hashes {
                        let _ = pool.del(&Self::redis_refresh_key(h)).await;
                    }
                    let _ = pool.del(&user_key).await;
                }
                Err(err) => {
                    eprintln!(
                        "[auth] redis revoke_all_user_sessions smembers failed for user={}: {}",
                        user_id, err
                    );
                }
            }
        }
        self.sessions
            .revoke_all_for_user(user_id, unix_now_secs())
            .await
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbac_enforces_admin_vs_user() {
        let user_p = AuthPrincipal {
            user_id: "usr_1".to_string(),
            session_id: "s1".to_string(),
            role: Role::User,
        };
        let admin_p = AuthPrincipal {
            user_id: "usr_2".to_string(),
            session_id: "s2".to_string(),
            role: Role::Admin,
        };

        assert!(AuthService::require_role(&user_p, Role::User).is_ok());
        assert_eq!(
            AuthService::require_role(&user_p, Role::Admin),
            Err(AuthError::Forbidden)
        );
        assert!(AuthService::require_role(&admin_p, Role::User).is_ok());
        assert!(AuthService::require_role(&admin_p, Role::Admin).is_ok());
        assert_eq!(Role::parse("admin"), Some(Role::Admin));
        assert_eq!(Role::parse("user"), Some(Role::User));
        assert_eq!(Role::parse("other"), None);
    }
}
