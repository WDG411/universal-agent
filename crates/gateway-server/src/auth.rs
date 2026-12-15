//! Authentication, revocable sessions, SEC-01 password storage, and RBAC (`User` / `Admin`).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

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

/// In-memory PostgreSQL `identity.users` store for unit tests.
pub struct InMemoryUserStore {
    users: RwLock<BTreeMap<String, UserRecord>>,
    healthy: RwLock<Result<(), String>>,
}

impl InMemoryUserStore {
    pub fn new() -> Self {
        Self {
            users: RwLock::new(BTreeMap::new()),
            healthy: RwLock::new(Ok(())),
        }
    }

    pub fn set_health(&self, status: Result<(), String>) {
        let mut guard = self.healthy.write().unwrap_or_else(|e| e.into_inner());
        *guard = status;
    }

    pub fn set_active(&self, user_id: &str, is_active: bool) -> bool {
        let mut guard = self.users.write().unwrap_or_else(|e| e.into_inner());
        if let Some(user) = guard.get_mut(user_id) {
            user.is_active = is_active;
            true
        } else {
            false
        }
    }
}

impl Default for InMemoryUserStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl UserStore for InMemoryUserStore {
    async fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError> {
        let mut guard = self.users.write().unwrap_or_else(|e| e.into_inner());
        let uname_lc = user.username.to_ascii_lowercase();
        let email_lc = user.email.to_ascii_lowercase();
        for existing in guard.values() {
            if existing.username.to_ascii_lowercase() == uname_lc {
                return Err(AuthError::UserAlreadyExists(user.username));
            }
            if existing.email.to_ascii_lowercase() == email_lc {
                return Err(AuthError::UserAlreadyExists(user.email));
            }
        }
        guard.insert(user.id.clone(), user.clone());
        Ok(user)
    }

    async fn find_by_id(&self, user_id: &str) -> Option<UserRecord> {
        self.users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(user_id)
            .cloned()
    }

    async fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord> {
        let needle = username_or_email.trim().to_ascii_lowercase();
        self.users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|u| {
                u.username.to_ascii_lowercase() == needle || u.email.to_ascii_lowercase() == needle
            })
            .cloned()
    }

    async fn list_users(&self) -> Vec<UserRecord> {
        let mut list: Vec<UserRecord> = self
            .users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        list
    }

    async fn update_password(
        &self,
        user_id: &str,
        new_password_hash: String,
        key_version: u16,
        updated_at: u64,
    ) -> Result<UserRecord, AuthError> {
        let mut guard = self.users.write().unwrap_or_else(|e| e.into_inner());
        let user = guard
            .get_mut(user_id)
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))?;
        user.password_hash = new_password_hash;
        user.password_key_version = key_version;
        user.updated_at = updated_at;
        Ok(user.clone())
    }

    async fn update_role(
        &self,
        user_id: &str,
        role: Role,
        updated_at: u64,
    ) -> Result<UserRecord, AuthError> {
        let mut guard = self.users.write().unwrap_or_else(|e| e.into_inner());
        let user = guard
            .get_mut(user_id)
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))?;
        user.role = role;
        user.updated_at = updated_at;
        Ok(user.clone())
    }

    async fn ping(&self) -> Result<(), String> {
        self.healthy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Revocable session store abstraction (backed by Redis/PostgreSQL in production).
#[async_trait::async_trait]
pub trait SessionStore: Send + Sync {
    async fn save_session(&self, session: SessionRecord);
    async fn get_session(&self, session_id: &str) -> Option<SessionRecord>;
    async fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool;
    async fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize;
}

/// Thread-safe in-memory revocable session store.
pub struct InMemorySessionStore {
    sessions: RwLock<BTreeMap<String, SessionRecord>>,
}

impl InMemorySessionStore {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(BTreeMap::new()),
        }
    }
}

impl Default for InMemorySessionStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl SessionStore for InMemorySessionStore {
    async fn save_session(&self, session: SessionRecord) {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(session.session_id.clone(), session);
    }

    async fn get_session(&self, session_id: &str) -> Option<SessionRecord> {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()
    }

    async fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if let Some(sess) = guard.get_mut(session_id) {
            if sess.revoked_at.is_none() {
                sess.revoked_at = Some(revoked_at);
            }
            true
        } else {
            false
        }
    }

    async fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let mut count = 0usize;
        for sess in guard.values_mut() {
            if sess.user_id == user_id && sess.revoked_at.is_none() {
                sess.revoked_at = Some(revoked_at);
                count += 1;
            }
        }
        count
    }
}

const MAX_EMAIL_CODE_ATTEMPTS: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
struct EmailCodeEntry {
    code: String,
    issued_at: u64,
    expires_at: u64,
    failed_attempts: u8,
}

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
    email_codes: RwLock<BTreeMap<String, EmailCodeEntry>>,
    mem_refresh_tokens: RwLock<BTreeMap<String, (String, String, u64, bool)>>,
    login_failures: RwLock<BTreeMap<String, (u32, u64)>>,
}

const LOGIN_MAX_FAILURES: u32 = 8;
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
            email_codes: RwLock::new(BTreeMap::new()),
            mem_refresh_tokens: RwLock::new(BTreeMap::new()),
            login_failures: RwLock::new(BTreeMap::new()),
        }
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
        let now = unix_now_secs();
        let mut guard = self
            .email_codes
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, entry| now <= entry.expires_at);
        if let Some(existing) = guard.get(&email_norm) {
            let elapsed = now.saturating_sub(existing.issued_at);
            if elapsed < 60 {
                return Err(AuthError::RateLimited(60 - elapsed));
            }
        }
        let code = Self::generate_random_6digit_code()?;
        guard.insert(
            email_norm,
            EmailCodeEntry {
                code: code.clone(),
                issued_at: now,
                expires_at: now + 600,
                failed_attempts: 0,
            },
        );
        Ok(code)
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
        let now = unix_now_secs();
        let mut guard = self
            .email_codes
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, entry| now <= entry.expires_at);
        let matched = {
            let entry = guard.get_mut(&email_norm).ok_or_else(|| {
                AuthError::InvalidVerificationCode("code not found or expired".to_string())
            })?;
            if crate::crypto::constant_time_eq(entry.code.as_bytes(), code_norm.as_bytes()) {
                true
            } else {
                entry.failed_attempts = entry.failed_attempts.saturating_add(1);
                false
            }
        };
        if !matched {
            let locked_out = guard
                .get(&email_norm)
                .map(|e| e.failed_attempts >= MAX_EMAIL_CODE_ATTEMPTS)
                .unwrap_or(false);
            if locked_out {
                guard.remove(&email_norm);
                return Err(AuthError::InvalidVerificationCode(
                    "too many failed attempts; verification code invalidated".to_string(),
                ));
            }
            return Err(AuthError::InvalidVerificationCode(
                "incorrect verification code".to_string(),
            ));
        }
        guard.remove(&email_norm);
        Ok(())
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

    /// Authenticate by username or email, issuing an HS256 JWT backed by a revocable session.
    fn check_login_lockout(&self, key: &str, now: u64) -> Result<(), AuthError> {
        let mut guard = self
            .login_failures
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, locked_until)) = guard.get(key) {
            if now < *locked_until {
                return Err(AuthError::RateLimited(*locked_until - now));
            }
            if *locked_until > 0 {
                guard.remove(key);
            }
        }
        Ok(())
    }

    fn record_login_failure(&self, key: &str, now: u64) {
        let mut guard = self
            .login_failures
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() > 4096 {
            guard.retain(|_, (_, locked_until)| *locked_until > now);
        }
        let entry = guard.entry(key.to_string()).or_insert((0, 0));
        if entry.1 > 0 && now >= entry.1 {
            entry.0 = 0;
            entry.1 = 0;
        }
        entry.0 = entry.0.saturating_add(1);
        if entry.0 >= LOGIN_MAX_FAILURES {
            entry.1 = now + LOGIN_LOCKOUT_SECS;
        }
    }

    fn clear_login_failures(&self, key: &str) {
        let mut guard = self
            .login_failures
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(key);
    }

    pub async fn login(
        &self,
        username_or_email: &str,
        password: &str,
    ) -> Result<LoginResponse, AuthError> {
        let now_check = unix_now_secs();
        let lock_key = username_or_email.trim().to_ascii_lowercase();
        self.check_login_lockout(&lock_key, now_check)?;

        let user = match self.users.find_by_identifier(username_or_email).await {
            Some(u) => u,
            None => {
                self.record_login_failure(&lock_key, now_check);
                return Err(AuthError::InvalidCredentials);
            }
        };
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }

        let (_, stored_plain) = self.cipher.decrypt_reversible(&user.password_hash)?;
        if !crate::crypto::constant_time_eq(&stored_plain, password.as_bytes()) {
            self.record_login_failure(&lock_key, now_check);
            return Err(AuthError::InvalidCredentials);
        }
        self.clear_login_failures(&lock_key);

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
        } else {
            let mut map = self
                .mem_refresh_tokens
                .write()
                .unwrap_or_else(|e| e.into_inner());
            map.retain(|_, (_, uid, _, _)| uid != user_id);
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
        let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
        map.insert(
            token_hash.to_string(),
            (session_id.to_string(), user_id.to_string(), exp, false),
        );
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
        let reused_sid = {
            let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
            let (sid, uid, exp, used) = match map.get(old_hash).cloned() {
                Some(v) => v,
                None => return Err("INVALID_REFRESH_TOKEN".to_string()),
            };
            if used {
                map.retain(|_, (s, _, _, _)| s != &sid);
                Some(sid)
            } else {
                if now >= exp {
                    map.remove(old_hash);
                    return Err("SESSION_EXPIRED".to_string());
                }
                if let Some(entry) = map.get_mut(old_hash) {
                    entry.3 = true;
                }
                map.insert(
                    new_hash.to_string(),
                    (sid.clone(), uid.clone(), now + ttl_secs, false),
                );
                return Ok((sid, uid));
            }
        };
        if let Some(sid) = reused_sid {
            self.sessions.revoke_session(&sid, now).await;
        }
        Err("REFRESH_REUSED".to_string())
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
        let sid_to_revoke = {
            let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
            if let Some((sid, _, _, _)) = map.remove(token_hash) {
                map.retain(|_, (s, _, _, _)| s != &sid);
                Some(sid)
            } else {
                None
            }
        };
        if let Some(sid) = sid_to_revoke {
            self.sessions.revoke_session(&sid, unix_now_secs()).await;
        }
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
    use crate::crypto::StdCipherEngine;

    fn setup_auth() -> AuthService {
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(1, b"sec01-test-master-key-32bytes!!!"));
        AuthService::new(users, sessions, cipher, b"jwt-secret-32bytes-test-key!!!!!".to_vec(), 3600)
    }

    #[tokio::test]
    async fn register_login_username_and_email_and_revoke_session() {
        let auth = setup_auth();
        let u = auth
            .register("alice", "alice@example.com", "Secret123!", Role::User)
            .await
            .expect("register");
        assert!(u.password_hash.starts_with("sec01:v1:"));

        // Login with username
        let l1 = auth
            .login("alice", "Secret123!")
            .await
            .expect("login username");
        let p1 = auth.verify_token(&l1.access_token).await.expect("verify");
        assert_eq!(p1.user_id, u.id);
        assert_eq!(p1.role, Role::User);

        // Login with email
        let l2 = auth
            .login("ALICE@example.com", "Secret123!")
            .await
            .expect("login email");
        assert!(auth.verify_token(&l2.access_token).await.is_ok());

        // Wrong password fails
        assert_eq!(
            auth.login("alice", "WrongPass").await,
            Err(AuthError::InvalidCredentials)
        );

        // Revoke session 1 => token 1 immediately rejected while token 2 remains valid
        assert!(auth.logout(&l1.session_id).await);
        assert_eq!(
            auth.verify_token(&l1.access_token).await,
            Err(AuthError::SessionRevoked)
        );
        assert!(auth.verify_token(&l2.access_token).await.is_ok());
    }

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
    }

    #[tokio::test]
    async fn disabled_user_jwt_rejected_and_role_changes_reflected() {
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(1, b"sec01-test-master-key-32bytes!!!"));
        let auth = AuthService::new(
            users.clone(),
            sessions,
            cipher,
            b"jwt-secret-32bytes-test-key!!!!!".to_vec(),
            3600,
        );

        let u = auth
            .register("bob", "bob@example.com", "Secret123!", Role::Admin)
            .await
            .expect("register");
        let login = auth.login("bob", "Secret123!").await.expect("login");
        let p = auth
            .verify_token(&login.access_token)
            .await
            .expect("active admin");
        assert_eq!(p.role, Role::Admin);

        // Role demotion is reflected immediately without trusting stale JWT claims.role
        users
            .update_role(&u.id, Role::User, unix_now_secs())
            .await
            .expect("demote");
        let p2 = auth
            .verify_token(&login.access_token)
            .await
            .expect("demoted");
        assert_eq!(p2.role, Role::User);

        // Disabling the user immediately rejects previously issued JWTs
        assert!(users.set_active(&u.id, false));
        assert_eq!(
            auth.verify_token(&login.access_token).await,
            Err(AuthError::UserDisabled)
        );
    }

    #[tokio::test]
    async fn email_otp_five_attempt_lockout_invalidates_code() {
        let auth = setup_auth();
        let code = auth
            .issue_email_code("otp-user@example.com")
            .await
            .expect("issue code");
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));

        let wrong_code = if code == "000000" { "999999" } else { "000000" };
        for _ in 0..5 {
            assert!(matches!(
                auth.verify_email_code("otp-user@example.com", wrong_code).await,
                Err(AuthError::InvalidVerificationCode(_))
            ));
        }

        // After 5 failed attempts, even the real code must be rejected
        assert!(matches!(
            auth.verify_email_code("otp-user@example.com", &code).await,
            Err(AuthError::InvalidVerificationCode(_))
        ));
    }

    #[tokio::test]
    async fn login_locks_out_after_repeated_failures() {
        let svc = setup_auth();
        svc.register("bob", "bob@example.com", "correct123", Role::User)
            .await
            .unwrap();
        for _ in 0..LOGIN_MAX_FAILURES {
            assert_eq!(
                svc.login("bob", "wrongpass").await.unwrap_err(),
                AuthError::InvalidCredentials
            );
        }
        match svc.login("bob", "correct123").await {
            Err(AuthError::RateLimited(secs)) => assert!(secs > 0 && secs <= LOGIN_LOCKOUT_SECS),
            other => panic!("expected RateLimited, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn redis_enabled_auth_never_writes_in_memory_email_or_refresh_maps() {
        let pool = RedisPool::from_url_lazy("redis://127.0.0.1:1/0").expect("valid redis url");
        let svc = setup_auth().with_redis_pool(Some(pool));
        assert!(svc.has_redis_pool());

        // Email code issue/verify must strictly use Redis and never populate `email_codes`.
        assert!(svc.issue_email_code("prod@example.com").await.is_err());
        assert!(svc.email_codes.read().unwrap().is_empty());
        assert!(svc
            .verify_email_code("prod@example.com", "123456")
            .await
            .is_err());
        assert!(svc.email_codes.read().unwrap().is_empty());

        // Refresh token creation/rotation must strictly use Redis and never populate `mem_refresh_tokens`.
        svc.create_mem_refresh_session("u1", "s1", "hash_old", 3600)
            .await;
        assert!(svc.mem_refresh_tokens.read().unwrap().is_empty());
        assert!(svc
            .rotate_mem_refresh_token("hash_old", "hash_new", 3600)
            .await
            .is_err());
        assert!(svc.mem_refresh_tokens.read().unwrap().is_empty());
    }
}
