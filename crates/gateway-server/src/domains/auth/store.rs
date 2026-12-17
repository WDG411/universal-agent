//! PostgreSQL repository for `identity.users` and `identity.user_roles`.

use crate::auth::{AuthError, Role, UserRecord, UserStore};
use crate::pg::{parse_pg_user_id, PgClient, PgRow};

fn parse_key_version_u16(s: &str) -> u16 {
    s.trim()
        .trim_start_matches('v')
        .parse::<u16>()
        .unwrap_or(1)
}

/// Real PostgreSQL `identity.users` + `identity.user_roles` store.
pub struct PgUserStore {
    pg: PgClient,
}

impl PgUserStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    fn row_to_user(row: &PgRow) -> UserRecord {
        let role = if row.get_bool("is_admin") {
            Role::Admin
        } else {
            Role::User
        };
        UserRecord {
            id: row.get_str("id"),
            username: row.get_str("username"),
            email: row.get_str("email"),
            password_hash: row.get_str("password_hash"),
            password_key_version: parse_key_version_u16(&row.get_str("password_key_version")),
            role,
            is_active: row.get_str("status") == "active",
            created_at: row.get_u64("created_epoch").unwrap_or(0),
            updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        }
    }
}

#[async_trait::async_trait]
impl UserStore for PgUserStore {
    async fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError> {
        let username = user.username.trim();
        let email_lc = user.email.trim().to_ascii_lowercase();
        let role_code = match user.role {
            Role::Admin => "admin",
            Role::User => "user",
        };
        let key_ver = format!("v{}", user.password_key_version);
        let sql = "WITH ins AS (\
                INSERT INTO identity.users (username, email, password_hash, password_key_version, status) \
                VALUES ($1, $2, $3, $4, 'active') \
                RETURNING id, username, email, password_hash, password_key_version, status, \
                EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch\
            ), role_ins AS (\
                INSERT INTO identity.user_roles (user_id, role_code) \
                SELECT id, $5 FROM ins ON CONFLICT DO NOTHING\
            ) SELECT id::text AS id, username, email, password_hash, password_key_version, status, \
              created_epoch, updated_epoch, ($5 = 'admin') AS is_admin FROM ins";
        let rows = self
            .pg
            .query_params(
                sql,
                &[&username, &email_lc, &user.password_hash, &key_ver, &role_code],
            )
            .await
            .map_err(|e| {
                if e.contains("duplicate key") || e.contains("unique constraint") {
                    AuthError::UserAlreadyExists(user.username.clone())
                } else {
                    AuthError::InvalidInput(e)
                }
            })?;
        rows.first()
            .map(Self::row_to_user)
            .ok_or_else(|| AuthError::InvalidInput("insert user returned no row".to_string()))
    }

    async fn find_by_id(&self, user_id: &str) -> Option<UserRecord> {
        let uid = parse_pg_user_id(user_id).ok()?;
        let sql = "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u WHERE u.id = $1 LIMIT 1";
        self.pg
            .query_params(sql, &[&uid])
            .await
            .ok()?
            .first()
            .map(Self::row_to_user)
    }

    async fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord> {
        let needle = username_or_email.trim().to_ascii_lowercase();
        let sql = "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u WHERE lower(u.username) = $1 OR lower(u.email) = $1 LIMIT 1";
        self.pg
            .query_params(sql, &[&needle])
            .await
            .ok()?
            .first()
            .map(Self::row_to_user)
    }

    async fn list_users(&self) -> Vec<UserRecord> {
        let sql = "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u ORDER BY u.id ASC";
        self.pg
            .query_params(sql, &[])
            .await
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_user)
            .collect()
    }

    async fn update_password(
        &self,
        user_id: &str,
        new_password_hash: String,
        key_version: u16,
        _updated_at: u64,
    ) -> Result<UserRecord, AuthError> {
        let uid = parse_pg_user_id(user_id)
            .map_err(|_| AuthError::UserNotFound(user_id.to_string()))?;
        let kv = format!("v{}", key_version);
        let sql = "UPDATE identity.users SET password_hash = $1, password_key_version = $2, updated_at = now() \
             WHERE id = $3";
        self.pg
            .execute_params(sql, &[&new_password_hash, &kv, &uid])
            .await
            .map_err(AuthError::InvalidInput)?;
        self.find_by_id(user_id)
            .await
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))
    }

    async fn update_role(
        &self,
        user_id: &str,
        role: Role,
        _updated_at: u64,
    ) -> Result<UserRecord, AuthError> {
        let uid = parse_pg_user_id(user_id)
            .map_err(|_| AuthError::UserNotFound(user_id.to_string()))?;
        let role_code = match role {
            Role::Admin => "admin",
            Role::User => "user",
        };
        let mut conn = self.pg.acquire().await.map_err(AuthError::InvalidInput)?;
        let tx = conn.begin().await.map_err(AuthError::InvalidInput)?;
        tx.execute_params(
            "DELETE FROM identity.user_roles WHERE user_id = $1",
            &[&uid],
        )
        .await
        .map_err(AuthError::InvalidInput)?;
        tx.execute_params(
            "INSERT INTO identity.user_roles (user_id, role_code) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            &[&uid, &role_code],
        )
        .await
        .map_err(AuthError::InvalidInput)?;
        tx.commit().await.map_err(AuthError::InvalidInput)?;
        self.find_by_id(user_id)
            .await
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))
    }

    async fn ping(&self) -> Result<(), String> {
        self.pg.ping().await
    }
}
