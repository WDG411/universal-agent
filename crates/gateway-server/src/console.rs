//! Personal credentials console (SEC-02 Fail-Closed, PostgreSQL-backed), Admin user management
//! (SEC-02 password inspection + admin password reset), and canonical RBAC role definitions.

use std::fmt;
use std::sync::Arc;

use crate::auth::{AuthError, AuthPrincipal, AuthService, Role, SessionStore, UserStore};
use crate::crypto::{
    parse_client_pubkey_header, unix_now_secs, wrap_optional_secret, CipherEngine, CryptoError,
};
use crate::pg::PgClient;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCredential {
    pub id: String,
    pub user_id: String,
    pub provider: String,
    pub label: String,
    /// Stored encrypted at rest via SEC-01 reversible cipher.
    pub encrypted_secret: String,
    pub updated_at: u64,
}

/// SEC-02 response DTO for personal credential GET endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialView {
    pub id: String,
    pub provider: String,
    pub label: String,
    /// `Some("enc:v1:...")` when valid `X-Client-Pubkey` provided; `None` when absent (Fail-Closed).
    pub secret_encrypted: Option<String>,
    pub updated_at: u64,
}

/// SEC-02 response DTO for admin user listing with optional client-encrypted password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUserView {
    pub id: String,
    pub username: String,
    pub email: String,
    pub role: Role,
    pub is_active: bool,
    pub password_key_version: u16,
    /// `Some("enc:v1:...")` when valid `X-Client-Pubkey` provided; `None` when absent (Fail-Closed).
    pub password_encrypted: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleDefinition {
    pub name: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleError {
    Forbidden,
    InvalidClientPubkey(String),
    NotFound(String),
    InvalidInput(String),
    Storage(String),
    Auth(AuthError),
    Crypto(CryptoError),
}

impl fmt::Display for ConsoleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConsoleError::Forbidden => write!(f, "forbidden: admin role required"),
            ConsoleError::InvalidClientPubkey(m) => write!(f, "INVALID_CLIENT_PUBKEY: {}", m),
            ConsoleError::NotFound(m) => write!(f, "not found: {}", m),
            ConsoleError::InvalidInput(m) => write!(f, "invalid input: {}", m),
            ConsoleError::Storage(m) => write!(f, "storage error: {}", m),
            ConsoleError::Auth(e) => write!(f, "{}", e),
            ConsoleError::Crypto(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for ConsoleError {}

impl From<AuthError> for ConsoleError {
    fn from(e: AuthError) -> Self {
        match e {
            AuthError::Forbidden => ConsoleError::Forbidden,
            other => ConsoleError::Auth(other),
        }
    }
}

impl From<CryptoError> for ConsoleError {
    fn from(e: CryptoError) -> Self {
        match e {
            CryptoError::InvalidClientPubkey(m) => ConsoleError::InvalidClientPubkey(m),
            other => ConsoleError::Crypto(other),
        }
    }
}

/// Console & Admin Control-Plane Service backed exclusively by PostgreSQL and Redis sessions.
pub struct ConsoleService {
    pg: PgClient,
    users: Arc<dyn UserStore>,
    sessions: Arc<dyn SessionStore>,
    cipher: Arc<dyn CipherEngine>,
}

impl ConsoleService {
    pub fn new(
        pg: PgClient,
        users: Arc<dyn UserStore>,
        sessions: Arc<dyn SessionStore>,
        cipher: Arc<dyn CipherEngine>,
    ) -> Self {
        Self {
            pg,
            users,
            sessions,
            cipher,
        }
    }

    async fn ensure_credentials_table(&self) -> Result<(), ConsoleError> {
        self.pg
            .execute_params(
                "CREATE TABLE IF NOT EXISTS identity.user_credentials (\
                 id BIGSERIAL PRIMARY KEY, \
                 user_id BIGINT NOT NULL, \
                 provider TEXT NOT NULL, \
                 label TEXT NOT NULL DEFAULT '', \
                 encrypted_secret TEXT NOT NULL, \
                 updated_at BIGINT NOT NULL)",
                &[],
            )
            .await
            .map(|_| ())
            .map_err(ConsoleError::Storage)
    }

    /// Save a personal API credential encrypted at rest using SEC-01 in PostgreSQL.
    pub async fn save_personal_credential(
        &self,
        principal: &AuthPrincipal,
        provider: &str,
        label: &str,
        raw_secret: &str,
    ) -> Result<StoredCredential, ConsoleError> {
        if provider.trim().is_empty() || raw_secret.is_empty() {
            return Err(ConsoleError::InvalidInput(
                "provider and secret are required".to_string(),
            ));
        }
        let uid: i64 = principal
            .user_id
            .trim()
            .parse()
            .map_err(|_| ConsoleError::InvalidInput("invalid user_id".to_string()))?;
        self.ensure_credentials_table().await?;
        let ver = self.cipher.active_key_version();
        let encrypted_secret = self
            .cipher
            .encrypt_reversible(ver, raw_secret.as_bytes())?;
        let now = unix_now_secs();
        let prov = provider.trim().to_string();
        let lbl = label.trim().to_string();
        let now_i64 = now as i64;
        let rows = self
            .pg
            .query_params(
                "INSERT INTO identity.user_credentials (user_id, provider, label, encrypted_secret, updated_at) \
                 VALUES ($1, $2, $3, $4, $5) RETURNING id::text AS id",
                &[&uid, &prov, &lbl, &encrypted_secret, &now_i64],
            )
            .await
            .map_err(ConsoleError::Storage)?;
        let id = rows
            .first()
            .map(|r| r.get_str("id"))
            .unwrap_or_default();
        Ok(StoredCredential {
            id,
            user_id: principal.user_id.clone(),
            provider: prov,
            label: lbl,
            encrypted_secret,
            updated_at: now,
        })
    }

    /// SEC-02 Fail-Closed GET for personal credentials from PostgreSQL.
    pub async fn get_personal_credentials(
        &self,
        principal: &AuthPrincipal,
        client_pubkey_header: Option<&str>,
    ) -> Result<Vec<CredentialView>, ConsoleError> {
        let pubkey_opt = parse_client_pubkey_header(client_pubkey_header)?;
        let uid: i64 = principal
            .user_id
            .trim()
            .parse()
            .map_err(|_| ConsoleError::InvalidInput("invalid user_id".to_string()))?;
        self.ensure_credentials_table().await?;
        let rows = self
            .pg
            .query_params(
                "SELECT id::text AS id, provider, label, encrypted_secret, updated_at \
                 FROM identity.user_credentials WHERE user_id = $1 ORDER BY updated_at DESC, id DESC",
                &[&uid],
            )
            .await
            .map_err(ConsoleError::Storage)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let encrypted_secret = row.get_str("encrypted_secret");
            let secret_encrypted = match pubkey_opt.as_ref() {
                None => None,
                Some(pk) => {
                    let (_, plain_bytes) = self.cipher.decrypt_reversible(&encrypted_secret)?;
                    let plain = String::from_utf8(plain_bytes)
                        .map_err(|_| ConsoleError::Crypto(CryptoError::InvalidUtf8))?;
                    wrap_optional_secret(self.cipher.as_ref(), Some(pk), &plain)?
                }
            };
            out.push(CredentialView {
                id: row.get_str("id"),
                provider: row.get_str("provider"),
                label: row.get_str("label"),
                secret_encrypted,
                updated_at: row.get_i64("updated_at").unwrap_or(0).max(0) as u64,
            });
        }
        Ok(out)
    }

    /// Admin-only user list with SEC-02 Fail-Closed encrypted password inspection.
    pub async fn admin_list_users(
        &self,
        principal: &AuthPrincipal,
        client_pubkey_header: Option<&str>,
    ) -> Result<Vec<AdminUserView>, ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        let pubkey_opt = parse_client_pubkey_header(client_pubkey_header)?;

        let users = self.users.list_users().await;
        let mut out = Vec::with_capacity(users.len());
        for u in users {
            let password_encrypted = match pubkey_opt.as_ref() {
                None => None,
                Some(pk) => {
                    let (_, plain_bytes) = self.cipher.decrypt_reversible(&u.password_hash)?;
                    let plain = String::from_utf8(plain_bytes)
                        .map_err(|_| ConsoleError::Crypto(CryptoError::InvalidUtf8))?;
                    wrap_optional_secret(self.cipher.as_ref(), Some(pk), &plain)?
                }
            };
            out.push(AdminUserView {
                id: u.id,
                username: u.username,
                email: u.email,
                role: u.role,
                is_active: u.is_active,
                password_key_version: u.password_key_version,
                password_encrypted,
                created_at: u.created_at,
                updated_at: u.updated_at,
            });
        }
        Ok(out)
    }

    /// Admin-only SEC-02 single-user password reveal.
    pub async fn admin_reveal_user_password(
        &self,
        principal: &AuthPrincipal,
        target_user_id: &str,
        client_pubkey_header: Option<&str>,
    ) -> Result<(String, Option<String>, u16), ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        let pubkey_opt = parse_client_pubkey_header(client_pubkey_header)?;
        let user = self
            .users
            .find_by_id(target_user_id)
            .await
            .ok_or_else(|| ConsoleError::NotFound(format!("user {}", target_user_id)))?;
        let envelope = match pubkey_opt.as_ref() {
            None => None,
            Some(pk) => {
                let (_, plain_bytes) = self.cipher.decrypt_reversible(&user.password_hash)?;
                let plain = String::from_utf8(plain_bytes)
                    .map_err(|_| ConsoleError::Crypto(CryptoError::InvalidUtf8))?;
                wrap_optional_secret(self.cipher.as_ref(), Some(pk), &plain)?
            }
        };
        Ok((user.id, envelope, user.password_key_version))
    }

    /// Admin-assisted password reset: re-encrypts under active SEC-01 key version and revokes
    /// all active sessions for the target user.
    pub async fn admin_reset_user_password(
        &self,
        principal: &AuthPrincipal,
        target_user_id: &str,
        new_password: &str,
    ) -> Result<usize, ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        if new_password.len() < 6 {
            return Err(ConsoleError::InvalidInput(
                "new password must be at least 6 characters".to_string(),
            ));
        }
        let ver = self.cipher.active_key_version();
        let new_hash = self
            .cipher
            .encrypt_reversible(ver, new_password.as_bytes())?;
        let now = unix_now_secs();
        self.users
            .update_password(target_user_id, new_hash, ver, now)
            .await?;
        let revoked = self.sessions.revoke_all_for_user(target_user_id, now).await;
        Ok(revoked)
    }

    /// Canonical built-in RBAC role definitions.
    pub fn list_roles(&self) -> Vec<RoleDefinition> {
        vec![
            RoleDefinition {
                name: "User".to_string(),
                description: "Standard workspace user".to_string(),
                permissions: vec![
                    "conversations:rw".to_string(),
                    "credentials:self".to_string(),
                    "models:read".to_string(),
                ],
                updated_at: 0,
            },
            RoleDefinition {
                name: "Admin".to_string(),
                description: "Control-plane administrator".to_string(),
                permissions: vec![
                    "*".to_string(),
                    "users:admin".to_string(),
                    "announcements:write".to_string(),
                ],
                updated_at: 0,
            },
        ]
    }
}
