//! PostgreSQL repository for `identity.users` and `identity.user_roles`.

use crate::auth::{AuthError, Role, UserRecord, UserStore};
use crate::pg::{pg_quote, PgClient, PgRow};

use super::parse_pg_user_id;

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

impl UserStore for PgUserStore {
    fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError> {
        let email_lc = user.email.trim().to_ascii_lowercase();
        let role_code = match user.role {
            Role::Admin => "admin",
            Role::User => "user",
        };
        let key_ver = format!("v{}", user.password_key_version);
        let sql = format!(
            "WITH ins AS (\
                INSERT INTO identity.users (username, email, password_hash, password_key_version, status) \
                VALUES ({}, {}, {}, {}, 'active') \
                RETURNING id, username, email, password_hash, password_key_version, status, \
                EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch\
            ), role_ins AS (\
                INSERT INTO identity.user_roles (user_id, role_code) \
                SELECT id, {} FROM ins ON CONFLICT DO NOTHING\
            ) SELECT id::text AS id, username, email, password_hash, password_key_version, status, \
              created_epoch, updated_epoch, ({} = 'admin') AS is_admin FROM ins",
            pg_quote(user.username.trim()),
            pg_quote(&email_lc),
            pg_quote(&user.password_hash),
            pg_quote(&key_ver),
            pg_quote(role_code),
            pg_quote(role_code),
        );
        let rows = self.pg.query(&sql).map_err(|e| {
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

    fn find_by_id(&self, user_id: &str) -> Option<UserRecord> {
        let uid = parse_pg_user_id(user_id).ok()?;
        let sql = format!(
            "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u WHERE u.id = {} LIMIT 1",
            uid
        );
        self.pg.query(&sql).ok()?.first().map(Self::row_to_user)
    }

    fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord> {
        let needle = username_or_email.trim().to_ascii_lowercase();
        let sql = format!(
            "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u WHERE lower(u.username) = {} OR lower(u.email) = {} LIMIT 1",
            pg_quote(&needle),
            pg_quote(&needle),
        );
        self.pg.query(&sql).ok()?.first().map(Self::row_to_user)
    }

    fn list_users(&self) -> Vec<UserRecord> {
        let sql = "SELECT u.id::text AS id, u.username, u.email, u.password_hash, u.password_key_version, u.status, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM u.updated_at)::bigint AS updated_epoch, \
             EXISTS(SELECT 1 FROM identity.user_roles ur WHERE ur.user_id = u.id AND ur.role_code = 'admin') AS is_admin \
             FROM identity.users u ORDER BY u.id ASC";
        self.pg
            .query(sql)
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_user)
            .collect()
    }

    fn update_password(
        &self,
        user_id: &str,
        new_password_hash: String,
        key_version: u16,
        _updated_at: u64,
    ) -> Result<UserRecord, AuthError> {
        let uid = parse_pg_user_id(user_id)
            .map_err(|_| AuthError::UserNotFound(user_id.to_string()))?;
        let kv = format!("v{}", key_version);
        let sql = format!(
            "UPDATE identity.users SET password_hash = {}, password_key_version = {}, updated_at = now() \
             WHERE id = {}",
            pg_quote(&new_password_hash),
            pg_quote(&kv),
            uid
        );
        self.pg
            .execute(&sql)
            .map_err(AuthError::InvalidInput)?;
        self.find_by_id(user_id)
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))
    }

    fn update_role(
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
        let sql = format!(
            "DELETE FROM identity.user_roles WHERE user_id = {}; \
             INSERT INTO identity.user_roles (user_id, role_code) VALUES ({}, {}) ON CONFLICT DO NOTHING;",
            uid,
            uid,
            pg_quote(role_code)
        );
        self.pg
            .execute(&sql)
            .map_err(AuthError::InvalidInput)?;
        self.find_by_id(user_id)
            .ok_or_else(|| AuthError::UserNotFound(user_id.to_string()))
    }

    fn ping(&self) -> Result<(), String> {
        self.pg.ping()
    }
}
