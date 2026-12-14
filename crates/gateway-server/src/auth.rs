//! Authentication, revocable sessions, SEC-01 password storage, and RBAC (`User` / `Admin`).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::crypto::{
    sign_jwt_hs256, unix_now_secs, verify_jwt_hs256, CipherEngine, CryptoError, JwtClaims,
};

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
pub trait UserStore: Send + Sync {
    fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError>;
    fn find_by_id(&self, user_id: &str) -> Option<UserRecord>;
    fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord>;
    fn list_users(&self) -> Vec<UserRecord>;
    fn update_password(
        &self,
        user_id: &str,
        new_password_hash: String,
        key_version: u16,
        updated_at: u64,
    ) -> Result<UserRecord, AuthError>;
    fn update_role(&self, user_id: &str, role: Role, updated_at: u64)
        -> Result<UserRecord, AuthError>;
    fn ping(&self) -> Result<(), String>;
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
}

impl Default for InMemoryUserStore {
    fn default() -> Self {
        Self::new()
    }
}

impl UserStore for InMemoryUserStore {
    fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError> {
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

    fn find_by_id(&self, user_id: &str) -> Option<UserRecord> {
        self.users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(user_id)
            .cloned()
    }

    fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord> {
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

    fn list_users(&self) -> Vec<UserRecord> {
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

    fn update_password(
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

    fn update_role(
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

    fn ping(&self) -> Result<(), String> {
        self.healthy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Revocable session store abstraction (backed by Redis/PostgreSQL in production).
pub trait SessionStore: Send + Sync {
    fn save_session(&self, session: SessionRecord);
    fn get_session(&self, session_id: &str) -> Option<SessionRecord>;
    fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool;
    fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize;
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

impl SessionStore for InMemorySessionStore {
    fn save_session(&self, session: SessionRecord) {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(session.session_id.clone(), session);
    }

    fn get_session(&self, session_id: &str) -> Option<SessionRecord> {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()
    }

    fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool {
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

    fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct EmailCodeEntry {
    code: String,
    issued_at: u64,
    expires_at: u64,
}

/// Core authentication & RBAC service.
pub struct AuthService {
    users: Arc<dyn UserStore>,
    sessions: Arc<dyn SessionStore>,
    cipher: Arc<dyn CipherEngine>,
    jwt_secret: Vec<u8>,
    jwt_ttl_secs: u64,
    id_seq: AtomicU64,
    email_codes: RwLock<BTreeMap<String, EmailCodeEntry>>,
    mem_refresh_tokens: RwLock<BTreeMap<String, (String, String, u64, bool)>>,
}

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
            email_codes: RwLock::new(BTreeMap::new()),
            mem_refresh_tokens: RwLock::new(BTreeMap::new()),
        }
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


    /// Issue a 6-digit email verification code (60s cooldown, 10min TTL).
    pub fn issue_email_code(&self, email: &str) -> Result<String, AuthError> {
        let email_norm = email.trim().to_ascii_lowercase();
        if !email_norm.contains('@') || !email_norm.contains('.') || email_norm.len() < 5 {
            return Err(AuthError::InvalidInput("invalid email address".to_string()));
        }
        let now = unix_now_secs();
        let mut guard = self
            .email_codes
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&email_norm) {
            let elapsed = now.saturating_sub(existing.issued_at);
            if elapsed < 60 {
                return Err(AuthError::RateLimited(60 - elapsed));
            }
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let entropy = now
            .wrapping_mul(6364136223846793005)
            .wrapping_add(seq.wrapping_mul(1442695040888963407))
            ^ (email_norm.len() as u64).wrapping_mul(0x9e3779b97f4a7c15);
        let code = format!("{:06}", (entropy % 900_000) + 100_000);
        guard.insert(
            email_norm,
            EmailCodeEntry {
                code: code.clone(),
                issued_at: now,
                expires_at: now + 600,
            },
        );
        Ok(code)
    }

    /// Verify and consume a 6-digit email verification code.
    pub fn verify_email_code(&self, email: &str, code: &str) -> Result<(), AuthError> {
        let email_norm = email.trim().to_ascii_lowercase();
        let code_norm = code.trim();
        if code_norm.is_empty() {
            return Err(AuthError::InvalidVerificationCode(
                "verification code is required".to_string(),
            ));
        }
        let now = unix_now_secs();
        let mut guard = self
            .email_codes
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(&email_norm).cloned().ok_or_else(|| {
            AuthError::InvalidVerificationCode("code not found or expired".to_string())
        })?;
        if now > entry.expires_at {
            guard.remove(&email_norm);
            return Err(AuthError::InvalidVerificationCode(
                "code has expired".to_string(),
            ));
        }
        if !crate::crypto::constant_time_eq(entry.code.as_bytes(), code_norm.as_bytes()) {
            return Err(AuthError::InvalidVerificationCode(
                "incorrect verification code".to_string(),
            ));
        }
        guard.remove(&email_norm);
        Ok(())
    }

    /// Register a new user with SEC-01 reversible encrypted password storage.
    pub fn register(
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
        self.users.insert_user(record)
    }

    /// Authenticate by username or email, issuing an HS256 JWT backed by a revocable session.
    pub fn login(
        &self,
        username_or_email: &str,
        password: &str,
    ) -> Result<LoginResponse, AuthError> {
        let user = self
            .users
            .find_by_identifier(username_or_email)
            .ok_or(AuthError::InvalidCredentials)?;
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }

        let (_, stored_plain) = self.cipher.decrypt_reversible(&user.password_hash)?;
        if !crate::crypto::constant_time_eq(&stored_plain, password.as_bytes()) {
            return Err(AuthError::InvalidCredentials);
        }

        let now = unix_now_secs();
        let exp = now + self.jwt_ttl_secs;
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("sess_{:06}_{}", seq, now);

        self.sessions.save_session(SessionRecord {
            session_id: session_id.clone(),
            user_id: user.id.clone(),
            role: user.role,
            issued_at: now,
            expires_at: exp,
            revoked_at: None,
        });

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

    /// Verify JWT and ensure its backing session has not been revoked.
    pub fn verify_token(&self, token: &str) -> Result<AuthPrincipal, AuthError> {
        let now = unix_now_secs();
        let claims = verify_jwt_hs256(token, &self.jwt_secret, now)
            .map_err(|e| AuthError::InvalidToken(e.to_string()))?;
        let sess = self
            .sessions
            .get_session(&claims.jti)
            .ok_or(AuthError::SessionRevoked)?;
        if sess.revoked_at.is_some() || now >= sess.expires_at {
            return Err(AuthError::SessionRevoked);
        }
        let role = Role::parse(&claims.role)
            .ok_or_else(|| AuthError::InvalidToken("unknown role".to_string()))?;
        Ok(AuthPrincipal {
            user_id: claims.sub,
            session_id: claims.jti,
            role,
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
    pub fn issue_access_token_for_user(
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
        self.sessions.save_session(SessionRecord {
            session_id: session_id.clone(),
            user_id: user.id.clone(),
            role: user.role,
            issued_at: now,
            expires_at: exp,
            revoked_at: None,
        });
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

    pub fn create_mem_refresh_session(
        &self,
        user_id: &str,
        session_id: &str,
        token_hash: &str,
        ttl_secs: u64,
    ) {
        let exp = unix_now_secs() + ttl_secs;
        let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
        map.insert(
            token_hash.to_string(),
            (session_id.to_string(), user_id.to_string(), exp, false),
        );
    }

    pub fn rotate_mem_refresh_token(
        &self,
        old_hash: &str,
        new_hash: &str,
        ttl_secs: u64,
    ) -> Result<(String, String), String> {
        let now = unix_now_secs();
        let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
        let (sid, uid, exp, used) = match map.get(old_hash).cloned() {
            Some(v) => v,
            None => return Err("INVALID_REFRESH_TOKEN".to_string()),
        };
        if used {
            map.retain(|_, (s, _, _, _)| s != &sid);
            self.sessions.revoke_session(&sid, now);
            return Err("REFRESH_REUSED".to_string());
        }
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
        Ok((sid, uid))
    }

    pub fn revoke_mem_refresh_token(&self, token_hash: &str) {
        let mut map = self.mem_refresh_tokens.write().unwrap_or_else(|e| e.into_inner());
        if let Some((sid, _, _, _)) = map.remove(token_hash) {
            map.retain(|_, (s, _, _, _)| s != &sid);
            self.sessions.revoke_session(&sid, unix_now_secs());
        }
    }

    pub fn logout(&self, session_id: &str) -> bool {
        self.sessions.revoke_session(session_id, unix_now_secs())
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

    #[test]
    fn register_login_username_and_email_and_revoke_session() {
        let auth = setup_auth();
        let u = auth
            .register("alice", "alice@example.com", "Secret123!", Role::User)
            .expect("register");
        assert!(u.password_hash.starts_with("sec01:v1:"));

        // Login with username
        let l1 = auth.login("alice", "Secret123!").expect("login username");
        let p1 = auth.verify_token(&l1.access_token).expect("verify");
        assert_eq!(p1.user_id, u.id);
        assert_eq!(p1.role, Role::User);

        // Login with email
        let l2 = auth
            .login("ALICE@example.com", "Secret123!")
            .expect("login email");
        assert!(auth.verify_token(&l2.access_token).is_ok());

        // Wrong password fails
        assert_eq!(
            auth.login("alice", "WrongPass"),
            Err(AuthError::InvalidCredentials)
        );

        // Revoke session 1 => token 1 immediately rejected while token 2 remains valid
        assert!(auth.logout(&l1.session_id));
        assert_eq!(
            auth.verify_token(&l1.access_token),
            Err(AuthError::SessionRevoked)
        );
        assert!(auth.verify_token(&l2.access_token).is_ok());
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
}
