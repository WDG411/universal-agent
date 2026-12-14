//! Authentication, revocable sessions, SEC-01 password storage, and RBAC (`User` / `Admin`).

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::crypto::{
    sign_jwt_hs256, unix_now_secs, verify_jwt_hs256, CipherEngine, CryptoError, JwtClaims,
};
use crate::infra::redis_pool::RedisPool;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Admin,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::User => "User",
            Role::Admin => "Admin",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" => Some(Role::User),
            "admin" => Some(Role::Admin),
            _ => None,
        }
    }
}

/// Representation of `identity.users` row.
/// SEC-01: `password_hash` stores reversible authenticated ciphertext with `password_key_version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRecord {
    pub id: String,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub password_key_version: u16,
    pub role: Role,
    pub is_active: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub session_id: String,
    pub user_id: String,
    pub role: Role,
    pub issued_at: u64,
    pub expires_at: u64,
    pub revoked_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthPrincipal {
    pub user_id: String,
    pub session_id: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginResponse {
    pub access_token: String,
    pub session_id: String,
    pub user_id: String,
    pub username: String,
    pub role: Role,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    InvalidInput(String),
    UserAlreadyExists(String),
    InvalidCredentials,
    UserDisabled,
    SessionRevoked,
    InvalidToken(String),
    Forbidden,
    UserNotFound(String),
    RateLimited(u64),
    InvalidVerificationCode(String),
    Crypto(CryptoError),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::InvalidInput(m) => write!(f, "invalid input: {}", m),
            AuthError::UserAlreadyExists(m) => write!(f, "user already exists: {}", m),
            AuthError::InvalidCredentials => write!(f, "invalid username/email or password"),
            AuthError::UserDisabled => write!(f, "user account is disabled"),
            AuthError::SessionRevoked => write!(f, "session has been revoked"),
            AuthError::InvalidToken(m) => write!(f, "invalid token: {}", m),
            AuthError::Forbidden => write!(f, "forbidden: insufficient permissions"),
            AuthError::UserNotFound(id) => write!(f, "user not found: {}", id),
            AuthError::RateLimited(secs) => write!(f, "please wait {}s before requesting another code", secs),
            AuthError::InvalidVerificationCode(m) => write!(f, "invalid verification code: {}", m),
            AuthError::Crypto(e) => write!(f, "crypto error: {}", e),
        }
    }
}

impl std::error::Error for AuthError {}

impl From<CryptoError> for AuthError {
    fn from(e: CryptoError) -> Self {
        AuthError::Crypto(e)
    }
}

/// PostgreSQL repository abstraction for `identity.users`.
#[async_trait::async_trait]
pub trait UserStore: Send + Sync {
    async fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError>;
    async fn find_by_id(&self, user_id: &str) -> Option<UserRecord>;
    async fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord>;
    async fn list_users(&self) -> Vec<UserRecord>;
    async fn update_password(
        &self,
        user_id: &str,
        new_password_hash: String,
        key_version: u16,
        updated_at: u64,
    ) -> Result<UserRecord, AuthError>;
    async fn update_role(
        &self,
        user_id: &str,
        role: Role,
        updated_at: u64,
    ) -> Result<UserRecord, AuthError>;
    async fn ping(&self) -> Result<(), String>;
}

/// Revocable session store abstraction (backed by Redis/PostgreSQL in production).
#[async_trait::async_trait]
pub trait SessionStore: Send + Sync {
    async fn save_session(&self, session: SessionRecord);
    async fn get_session(&self, session_id: &str) -> Option<SessionRecord>;
    async fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool;
    async fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize;
}

const MAX_EMAIL_CODE_ATTEMPTS: u8 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRefreshToken {
    session_id: String,
    user_id: String,
    expires_at: u64,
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

    fn redis_refresh_key(token_hash: &str) -> String {
        format!("auth:refresh:{token_hash}")
    }

    fn redis_user_refresh_key(user_id: &str) -> String {
        format!("auth:user_refresh:{user_id}")
    }

    fn redis_session_refresh_key(session_id: &str) -> String {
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
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("sess_{:06}_{}", seq, now);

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

    /// Verify JWT, ensure its backing session has not been revoked, and confirm
    /// the user still exists and is active (reflecting their current role).
    pub async fn verify_token(&self, token: &str) -> Result<AuthPrincipal, AuthError> {
        let now = unix_now_secs();
        let claims = verify_jwt_hs256(token, &self.jwt_secret, now)
            .map_err(|e| AuthError::InvalidToken(e.to_string()))?;
        let sess = self
            .sessions
            .get_session(&claims.jti)
            .await
            .ok_or(AuthError::SessionRevoked)?;
        if sess.revoked_at.is_some() || now >= sess.expires_at {
            return Err(AuthError::SessionRevoked);
        }
        let user = self
            .users
            .find_by_id(&claims.sub)
            .await
            .ok_or_else(|| AuthError::InvalidToken("user no longer exists".to_string()))?;
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }
        Ok(AuthPrincipal {
            user_id: claims.sub,
            session_id: claims.jti,
            role: user.role,
        })
    }

    pub fn generate_refresh_token(&self) -> String {
        use std::io::Read;
        let mut buf = [0u8; 32];
        let mut ok = false;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                ok = true;
            }
        }
        if !ok {
            let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
            let now = unix_now_secs();
            let seed = format!("rt-{}-{}-{:p}", seq, now, &buf as *const _);
            buf = crate::crypto::sha256(seed.as_bytes());
        }
        crate::crypto::base64url_encode(&buf)
    }

    /// Issue a fresh HS256 access token + backing session record for an already-verified user.
    pub async fn issue_access_token_for_user(
        &self,
        user: &UserRecord,
        explicit_session_id: Option<&str>,
    ) -> LoginResponse {
        let now = unix_now_secs();
        let exp = now + self.jwt_ttl_secs;
        let session_id = match explicit_session_id {
            Some(sid) if !sid.trim().is_empty() => sid.trim().to_string(),
            _ => {
                let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
                format!("sess_{:06}_{}", seq, now)
            }
        };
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
        LoginResponse {
            access_token,
            session_id,
            user_id: user.id.clone(),
            username: user.username.clone(),
            role: user.role,
            expires_at: exp,
        }
    }

    pub async fn create_mem_refresh_session(
        &self,
        user_id: &str,
        session_id: &str,
        token_hash: &str,
        ttl_secs: u64,
    ) {
        let exp = unix_now_secs() + ttl_secs;
        if let Some(ref pool) = self.redis_pool {
            let record = StoredRefreshToken {
                session_id: session_id.to_string(),
                user_id: user_id.to_string(),
                expires_at: exp,
                used: false,
            };
            match serde_json::to_string(&record) {
                Ok(payload) => {
                    let ttl = ttl_secs.max(60);
                    if let Err(err) = pool
                        .set_ex(&Self::redis_refresh_key(token_hash), &payload, ttl)
                        .await
                    {
                        eprintln!(
                            "[auth] redis create refresh session failed for user={}: {}",
                            user_id, err
                        );
                    }
                    let _ = pool
                        .sadd(&Self::redis_user_refresh_key(user_id), token_hash, Some(ttl))
                        .await;
                    let _ = pool
                        .sadd(
                            &Self::redis_session_refresh_key(session_id),
                            token_hash,
                            Some(ttl),
                        )
                        .await;
                }
                Err(err) => {
                    eprintln!("[auth] serialize refresh token failed: {}", err);
                }
            }
            return;
        }
        eprintln!("[auth] create_mem_refresh_session skipped: redis_pool not configured");
    }

    pub async fn rotate_mem_refresh_token(
        &self,
        old_hash: &str,
        new_hash: &str,
        ttl_secs: u64,
    ) -> Result<(String, String), String> {
        let now = unix_now_secs();
        if let Some(ref pool) = self.redis_pool {
            let old_key = Self::redis_refresh_key(old_hash);
            let raw = match pool.get(&old_key).await {
                Ok(Some(v)) => v,
                Ok(None) => return Err("INVALID_REFRESH_TOKEN".to_string()),
                Err(err) => {
                    eprintln!("[auth] redis rotate refresh token get failed: {}", err);
                    return Err("REFRESH_STORE_UNAVAILABLE".to_string());
                }
            };
            let mut record: StoredRefreshToken = serde_json::from_str(&raw)
                .map_err(|_| "INVALID_REFRESH_TOKEN".to_string())?;
            if record.used {
                let sess_key = Self::redis_session_refresh_key(&record.session_id);
                if let Ok(hashes) = pool.smembers(&sess_key).await {
                    for h in &hashes {
                        let _ = pool.del(&Self::redis_refresh_key(h)).await;
                    }
                }
                let _ = pool.del(&sess_key).await;
                self.sessions.revoke_session(&record.session_id, now).await;
                return Err("REFRESH_REUSED".to_string());
            }
            if now >= record.expires_at {
                let _ = pool.del(&old_key).await;
                return Err("SESSION_EXPIRED".to_string());
            }
            let sid = record.session_id.clone();
            let uid = record.user_id.clone();
            let remaining_ttl = record.expires_at.saturating_sub(now).max(60);
            record.used = true;
            if let Ok(used_payload) = serde_json::to_string(&record) {
                if let Err(err) = pool.set_ex(&old_key, &used_payload, remaining_ttl).await {
                    eprintln!("[auth] redis mark refresh token used failed: {}", err);
                }
            }
            let new_record = StoredRefreshToken {
                session_id: sid.clone(),
                user_id: uid.clone(),
                expires_at: now + ttl_secs,
                used: false,
            };
            let new_payload = serde_json::to_string(&new_record)
                .map_err(|e| format!("REFRESH_SERIALIZE_ERROR: {}", e))?;
            let ttl = ttl_secs.max(60);
            pool.set_ex(&Self::redis_refresh_key(new_hash), &new_payload, ttl)
                .await
                .map_err(|err| {
                    eprintln!("[auth] redis save rotated refresh token failed: {}", err);
                    "REFRESH_STORE_UNAVAILABLE".to_string()
                })?;
            let _ = pool
                .sadd(&Self::redis_user_refresh_key(&uid), new_hash, Some(ttl))
                .await;
            let _ = pool
                .sadd(&Self::redis_session_refresh_key(&sid), new_hash, Some(ttl))
                .await;
            return Ok((sid, uid));
        }
        Err("REFRESH_STORE_UNAVAILABLE".to_string())
    }

    pub async fn revoke_mem_refresh_token(&self, token_hash: &str) {
        if let Some(ref pool) = self.redis_pool {
            let key = Self::redis_refresh_key(token_hash);
            match pool.get(&key).await {
                Ok(Some(raw)) => {
                    let _ = pool.del(&key).await;
                    if let Ok(record) = serde_json::from_str::<StoredRefreshToken>(&raw) {
                        let sess_key = Self::redis_session_refresh_key(&record.session_id);
                        if let Ok(hashes) = pool.smembers(&sess_key).await {
                            for h in &hashes {
                                let _ = pool.del(&Self::redis_refresh_key(h)).await;
                            }
                        }
                        let _ = pool.del(&sess_key).await;
                        self.sessions
                            .revoke_session(&record.session_id, unix_now_secs())
                            .await;
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!("[auth] redis revoke refresh token failed: {}", err);
                }
            }
            return;
        }
        eprintln!("[auth] revoke_mem_refresh_token skipped: redis_pool not configured");
    }

    pub async fn logout(&self, session_id: &str) -> bool {
        self.sessions
            .revoke_session(session_id, unix_now_secs())
            .await
    }

    /// RBAC guard: `Admin` satisfies both `User` and `Admin`; `User` satisfies only `User`.
    pub fn require_role(principal: &AuthPrincipal, required: Role) -> Result<(), AuthError> {
        match (principal.role, required) {
            (Role::Admin, _) => Ok(()),
            (Role::User, Role::User) => Ok(()),
            (Role::User, Role::Admin) => Err(AuthError::Forbidden),
        }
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
