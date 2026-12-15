//! Personal credentials console (SEC-02 Fail-Closed), Admin user management (SEC-02 password
//! inspection + admin password reset), role definitions, and system announcements.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::auth::{AuthError, AuthPrincipal, AuthService, Role, SessionStore, UserStore};
use crate::crypto::{
    parse_client_pubkey_header, unix_now_secs, wrap_optional_secret, CipherEngine, CryptoError,
};
use crate::json::json_string;
use crate::streams::EventStreamHub;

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
pub struct Announcement {
    pub id: String,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub active: bool,
    pub created_by: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleError {
    Forbidden,
    InvalidClientPubkey(String),
    NotFound(String),
    InvalidInput(String),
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

/// PostgreSQL repository abstraction for credentials, role definitions, and announcements.
pub trait ConsoleStore: Send + Sync {
    fn upsert_credential(&self, cred: StoredCredential);
    fn list_credentials(&self, user_id: &str) -> Vec<StoredCredential>;
    fn delete_credential(&self, user_id: &str, cred_id: &str) -> bool;

    fn upsert_role(&self, role_def: RoleDefinition);
    fn list_roles(&self) -> Vec<RoleDefinition>;

    fn save_announcement(&self, ann: Announcement);
    fn list_announcements(&self, only_active: bool) -> Vec<Announcement>;
}

pub struct InMemoryConsoleStore {
    credentials: RwLock<BTreeMap<String, StoredCredential>>,
    roles: RwLock<BTreeMap<String, RoleDefinition>>,
    announcements: RwLock<BTreeMap<String, Announcement>>,
}

impl InMemoryConsoleStore {
    pub fn new() -> Self {
        let mut roles = BTreeMap::new();
        roles.insert(
            "User".to_string(),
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
        );
        roles.insert(
            "Admin".to_string(),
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
        );
        Self {
            credentials: RwLock::new(BTreeMap::new()),
            roles: RwLock::new(roles),
            announcements: RwLock::new(BTreeMap::new()),
        }
    }
}

impl Default for InMemoryConsoleStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleStore for InMemoryConsoleStore {
    fn upsert_credential(&self, cred: StoredCredential) {
        self.credentials
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cred.id.clone(), cred);
    }

    fn list_credentials(&self, user_id: &str) -> Vec<StoredCredential> {
        self.credentials
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|c| c.user_id == user_id)
            .cloned()
            .collect()
    }

    fn delete_credential(&self, user_id: &str, cred_id: &str) -> bool {
        let mut guard = self.credentials.write().unwrap_or_else(|e| e.into_inner());
        match guard.get(cred_id) {
            Some(c) if c.user_id == user_id => {
                guard.remove(cred_id);
                true
            }
            _ => false,
        }
    }

    fn upsert_role(&self, role_def: RoleDefinition) {
        self.roles
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(role_def.name.clone(), role_def);
    }

    fn list_roles(&self) -> Vec<RoleDefinition> {
        self.roles
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    fn save_announcement(&self, ann: Announcement) {
        self.announcements
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(ann.id.clone(), ann);
    }

    fn list_announcements(&self, only_active: bool) -> Vec<Announcement> {
        let mut list: Vec<Announcement> = self
            .announcements
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|a| !only_active || a.active)
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(b.created_at.cmp(&a.created_at))
                .then(a.id.cmp(&b.id))
        });
        list
    }
}

/// Console & Admin Control-Plane Service.
pub struct ConsoleService {
    store: Arc<dyn ConsoleStore>,
    users: Arc<dyn UserStore>,
    sessions: Arc<dyn SessionStore>,
    cipher: Arc<dyn CipherEngine>,
    streams: Arc<EventStreamHub>,
    id_seq: AtomicU64,
}

impl ConsoleService {
    pub fn new(
        store: Arc<dyn ConsoleStore>,
        users: Arc<dyn UserStore>,
        sessions: Arc<dyn SessionStore>,
        cipher: Arc<dyn CipherEngine>,
        streams: Arc<EventStreamHub>,
    ) -> Self {
        Self {
            store,
            users,
            sessions,
            cipher,
            streams,
            id_seq: AtomicU64::new(1),
        }
    }

    /// Save a personal API credential encrypted at rest using SEC-01.
    pub fn save_personal_credential(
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
        let ver = self.cipher.active_key_version();
        let encrypted_secret = self
            .cipher
            .encrypt_reversible(ver, raw_secret.as_bytes())?;
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let cred = StoredCredential {
            id: format!("cred_{:06}", seq),
            user_id: principal.user_id.clone(),
            provider: provider.trim().to_string(),
            label: label.trim().to_string(),
            encrypted_secret,
            updated_at: unix_now_secs(),
        };
        self.store.upsert_credential(cred.clone());
        Ok(cred)
    }

    /// SEC-02 Fail-Closed GET for personal credentials.
    /// - Missing `X-Client-Pubkey` => `secret_encrypted: None`
    /// - Invalid/weak `X-Client-Pubkey` => `Err(ConsoleError::InvalidClientPubkey)` (HTTP 400)
    /// - Valid `X-Client-Pubkey` => `secret_encrypted: Some("enc:v1:...")`
    pub fn get_personal_credentials(
        &self,
        principal: &AuthPrincipal,
        client_pubkey_header: Option<&str>,
    ) -> Result<Vec<CredentialView>, ConsoleError> {
        let pubkey_opt = parse_client_pubkey_header(client_pubkey_header)?;
        let stored = self.store.list_credentials(&principal.user_id);
        let mut out = Vec::with_capacity(stored.len());
        for cred in stored {
            let secret_encrypted = match pubkey_opt.as_ref() {
                None => None,
                Some(pk) => {
                    let (_, plain_bytes) = self.cipher.decrypt_reversible(&cred.encrypted_secret)?;
                    let plain = String::from_utf8(plain_bytes)
                        .map_err(|_| ConsoleError::Crypto(CryptoError::InvalidUtf8))?;
                    wrap_optional_secret(self.cipher.as_ref(), Some(pk), &plain)?
                }
            };
            out.push(CredentialView {
                id: cred.id,
                provider: cred.provider,
                label: cred.label,
                secret_encrypted,
                updated_at: cred.updated_at,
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

    /// Admin-only toggle announcement active/published state.
    pub fn admin_set_announcement_active(
        &self,
        principal: &AuthPrincipal,
        announcement_id: &str,
        active: bool,
    ) -> Result<Announcement, ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        let mut ann = self
            .store
            .list_announcements(false)
            .into_iter()
            .find(|a| a.id == announcement_id)
            .ok_or_else(|| ConsoleError::NotFound(format!("announcement {}", announcement_id)))?;
        ann.active = active;
        self.store.save_announcement(ann.clone());
        Ok(ann)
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

    pub async fn admin_upsert_role(
        &self,
        principal: &AuthPrincipal,
        name: &str,
        description: &str,
        permissions: Vec<String>,
    ) -> Result<RoleDefinition, ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        if name.trim().is_empty() {
            return Err(ConsoleError::InvalidInput(
                "role name cannot be empty".to_string(),
            ));
        }
        let def = RoleDefinition {
            name: name.trim().to_string(),
            description: description.to_string(),
            permissions,
            updated_at: unix_now_secs(),
        };
        self.store.upsert_role(def.clone());
        let _ = self
            .streams
            .publish_config_refresh(format!(
                r#"{{"kind":"role_updated","role":{}}}"#,
                json_string(&def.name)
            ))
            .await;
        Ok(def)
    }

    pub async fn admin_assign_user_role(
        &self,
        principal: &AuthPrincipal,
        target_user_id: &str,
        new_role: Role,
    ) -> Result<(), ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        self.users
            .update_role(target_user_id, new_role, unix_now_secs())
            .await?;
        Ok(())
    }

    pub fn list_roles(&self) -> Vec<RoleDefinition> {
        self.store.list_roles()
    }

    pub async fn admin_create_announcement(
        &self,
        principal: &AuthPrincipal,
        title: &str,
        body: &str,
        pinned: bool,
    ) -> Result<Announcement, ConsoleError> {
        AuthService::require_role(principal, Role::Admin)?;
        if title.trim().is_empty() {
            return Err(ConsoleError::InvalidInput(
                "announcement title is required".to_string(),
            ));
        }
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let ann = Announcement {
            id: format!("ann_{:06}", seq),
            title: title.trim().to_string(),
            body: body.to_string(),
            pinned,
            active: true,
            created_by: principal.user_id.clone(),
            created_at: unix_now_secs(),
        };
        self.store.save_announcement(ann.clone());
        let _ = self
            .streams
            .publish_config_refresh(format!(
                r#"{{"kind":"announcement_published","announcement_id":{}}}"#,
                json_string(&ann.id)
            ))
            .await;
        Ok(ann)
    }

    pub fn list_announcements(&self, only_active: bool) -> Vec<Announcement> {
        self.store.list_announcements(only_active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{InMemorySessionStore, InMemoryUserStore};
    use crate::crypto::{make_test_spki_pubkey_b64, StdCipherEngine};
    use crate::streams::InMemoryRedisStreamBackend;

    #[tokio::test]
    async fn sec02_credentials_and_admin_password_view_and_reset() {
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(1, b"sec01-master-key-32bytes!!!!!!!!"));
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            100,
        ));

        let auth = AuthService::new(
            users.clone(),
            sessions.clone(),
            cipher.clone(),
            b"jwt-secret-32bytes!!!!!!!!!!!!!!".to_vec(),
            3600,
        );
        let console = ConsoleService::new(
            Arc::new(InMemoryConsoleStore::new()),
            users,
            sessions,
            cipher,
            streams.clone(),
        );

        let alice = auth
            .register("alice", "alice@test.io", "AlicePass#1", Role::User)
            .await
            .unwrap();
        let admin = auth
            .register("root", "root@test.io", "AdminPass#1", Role::Admin)
            .await
            .unwrap();
        let alice_login = auth.login("alice", "AlicePass#1").await.unwrap();
        let admin_login = auth.login("root", "AdminPass#1").await.unwrap();

        let alice_p = auth.verify_token(&alice_login.access_token).await.unwrap();
        let admin_p = auth.verify_token(&admin_login.access_token).await.unwrap();

        // Save personal credential
        console
            .save_personal_credential(&alice_p, "openai", "Work Key", "sk-secret-999")
            .unwrap();

        // Missing pubkey => Fail-Closed None
        let no_pk = console.get_personal_credentials(&alice_p, None).unwrap();
        assert_eq!(no_pk[0].secret_encrypted, None);

        // Invalid pubkey => InvalidClientPubkey (400)
        assert!(matches!(
            console.get_personal_credentials(&alice_p, Some("bad-key")),
            Err(ConsoleError::InvalidClientPubkey(_))
        ));

        // Valid pubkey => enc:v1:...
        let pub_b64 = make_test_spki_pubkey_b64(b"alice-device");
        let pk = parse_client_pubkey_header(Some(&pub_b64))
            .unwrap()
            .unwrap();
        let with_pk = console
            .get_personal_credentials(&alice_p, Some(&pub_b64))
            .unwrap();
        let env = with_pk[0].secret_encrypted.as_ref().unwrap();
        assert!(env.starts_with("enc:v1:"));
        assert_eq!(
            StdCipherEngine::unwrap_std_envelope_for_test(env, &pk).unwrap(),
            b"sk-secret-999"
        );

        // Non-admin blocked from admin_list_users
        assert_eq!(
            console.admin_list_users(&alice_p, None).await,
            Err(ConsoleError::Forbidden)
        );

        // Admin views users with Fail-Closed pubkey & encrypted password
        let admin_no_pk = console.admin_list_users(&admin_p, None).await.unwrap();
        assert_eq!(admin_no_pk.len(), 2);
        assert!(admin_no_pk.iter().all(|u| u.password_encrypted.is_none()));

        let admin_with_pk = console
            .admin_list_users(&admin_p, Some(&pub_b64))
            .await
            .unwrap();
        let alice_view = admin_with_pk.iter().find(|u| u.id == alice.id).unwrap();
        let pwd_env = alice_view.password_encrypted.as_ref().unwrap();
        assert_eq!(
            StdCipherEngine::unwrap_std_envelope_for_test(pwd_env, &pk).unwrap(),
            b"AlicePass#1"
        );

        // Admin resets Alice's password => revokes Alice's active session & new password works
        let revoked = console
            .admin_reset_user_password(&admin_p, &alice.id, "ResetPass#2")
            .await
            .unwrap();
        assert_eq!(revoked, 1);
        assert_eq!(
            auth.verify_token(&alice_login.access_token).await,
            Err(AuthError::SessionRevoked)
        );
        assert!(auth.login("alice", "ResetPass#2").await.is_ok());

        // Role & announcement trigger config_refresh events
        console
            .admin_create_announcement(&admin_p, "Maintenance", "Window at 02:00", true)
            .await
            .unwrap();
        assert_eq!(console.list_announcements(true).len(), 1);
        assert_eq!(admin.role, Role::Admin);
        let cfg_events = streams
            .replay_from(EventStreamHub::STREAM_CONFIG_REFRESH, None, 10)
            .await
            .unwrap();
        assert_eq!(cfg_events.len(), 1);
    }
}
