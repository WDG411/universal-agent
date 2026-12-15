//! Identity domain types, error enum, and async repository traits (`UserStore`, `SessionStore`).

use std::fmt;

use crate::crypto::CryptoError;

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

