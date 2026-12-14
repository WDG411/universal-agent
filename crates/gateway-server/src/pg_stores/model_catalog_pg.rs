//! PostgreSQL repository for `model_catalog.{platforms,models,role_bindings}`.

use crate::pg::{pg_decode_bytea, pg_opt_quote, pg_quote, pg_quote_bytea, PgClient, PgRow};

use super::model_catalog::{ModelCatalogStore, ModelPlatform, RoleBinding, UserModel};
use super::parse_pg_user_id;

/// Real PostgreSQL `model_catalog.{platforms,models,role_bindings}` store.
pub struct PgModelCatalogStore {
    pg: PgClient,
}

impl PgModelCatalogStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    fn row_to_platform(r: &PgRow) -> ModelPlatform {
        let api_key_enc = r
            .get("api_key_ciphertext")
            .and_then(pg_decode_bytea)
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|s| !s.is_empty());
        ModelPlatform {
            id: r.get_str("id"),
            user_id: r.get_str("user_id"),
            name: r.get_str("name"),
            provider: r.get_str("provider"),
            base_url: r.get("base_url").map(|s| s.to_string()),
            has_api_key: api_key_enc.is_some(),
            api_key_encrypted: api_key_enc,
            created_at: r.get_u64("created_epoch").unwrap_or(0),
            updated_at: r.get_u64("updated_epoch").unwrap_or(0),
        }
    }

    fn row_to_model(r: &PgRow) -> UserModel {
        UserModel {
            id: r.get_str("id"),
            user_id: r.get_str("user_id"),
            display_name: r.get_str("display_name"),
            upstream_name: r.get_str("upstream_name"),
            platform_id: r.get_str("platform_id"),
            kind: r.get_str("kind"),
            enabled: r.get_bool("enabled"),
            temperature: r.get_f64("temperature"),
            max_tokens: r.get_u64("max_tokens").map(|v| v as u32),
            disable_thinking: r.get_bool("disable_thinking"),
            dimensions: r.get_u64("dimensions").map(|v| v as u32),
            created_at: r.get_u64("created_epoch").unwrap_or(0),
            updated_at: r.get_u64("updated_epoch").unwrap_or(0),
        }
    }
}

impl ModelCatalogStore for PgModelCatalogStore {
    fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = format!(
            "SELECT id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM model_catalog.platforms WHERE user_id = {} ORDER BY created_at ASC, id ASC",
            uid
        );
        Ok(self
            .pg
            .query(&sql)?
            .iter()
            .map(Self::row_to_platform)
            .collect())
    }

    fn create_platform(
        &self,
        user_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_encrypted: Option<&str>,
    ) -> Result<ModelPlatform, String> {
        let uid = parse_pg_user_id(user_id)?;
        let key_expr = match api_key_encrypted {
            Some(s) => pg_quote_bytea(s.as_bytes()),
            None => "NULL".to_string(),
        };
        let sql = format!(
            "INSERT INTO model_catalog.platforms (user_id, name, provider, base_url, api_key_ciphertext) \
             VALUES ({}, {}, {}, {}, {}) \
             RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            uid,
            pg_quote(name),
            pg_quote(provider),
            pg_opt_quote(base_url),
            key_expr,
        );
        let rows = self.pg.query(&sql)?;
        rows.first()
            .map(Self::row_to_platform)
            .ok_or_else(|| "创建平台失败".to_string())
    }

    fn update_platform(
        &self,
        user_id: &str,
        platform_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_update: Option<Option<&str>>,
    ) -> Result<ModelPlatform, String> {
        let uid = parse_pg_user_id(user_id)?;
        let key_clause = match api_key_update {
            None => String::new(),
            Some(None) => ", api_key_ciphertext = NULL".to_string(),
            Some(Some(s)) => format!(", api_key_ciphertext = {}", pg_quote_bytea(s.as_bytes())),
        };
        let sql = format!(
            "UPDATE model_catalog.platforms SET name = {}, provider = {}, base_url = {}{} \
             WHERE id::text = {} AND user_id = {} \
             RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            pg_quote(name),
            pg_quote(provider),
            pg_opt_quote(base_url),
            key_clause,
            pg_quote(platform_id),
            uid,
        );
        let rows = self.pg.query(&sql)?;
        rows.first()
            .map(Self::row_to_platform)
            .ok_or_else(|| "平台不存在".to_string())
    }

    fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = format!(
            "DELETE FROM model_catalog.role_bindings WHERE user_id = {} AND model_id IN (\
                SELECT id FROM model_catalog.models WHERE user_id = {} AND platform_id::text = {}\
            ); \
            DELETE FROM model_catalog.models WHERE user_id = {} AND platform_id::text = {}; \
            DELETE FROM model_catalog.platforms WHERE user_id = {} AND id::text = {};",
            uid,
            uid,
            pg_quote(platform_id),
            uid,
            pg_quote(platform_id),
            uid,
            pg_quote(platform_id),
        );
        self.pg.execute(&sql)
    }

    fn list_models(&self, user_id: &str, include_disabled: bool) -> Result<Vec<UserModel>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let enabled_filter = if include_disabled {
            ""
        } else {
            " AND enabled = true"
        };
        let sql = format!(
            "SELECT id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM model_catalog.models WHERE user_id = {}{} ORDER BY created_at ASC, id ASC",
            uid, enabled_filter
        );
        Ok(self.pg.query(&sql)?.iter().map(Self::row_to_model).collect())
    }

    fn create_model(&self, model: UserModel) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(&model.user_id)?;
        let temp_sql = model
            .temperature
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let max_tok_sql = model
            .max_tokens
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let dims_sql = model
            .dimensions
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let sql = format!(
            "INSERT INTO model_catalog.models \
             (user_id, display_name, upstream_name, platform_id, kind, enabled, temperature, max_tokens, disable_thinking, dimensions) \
             VALUES ({}, {}, {}, {}::uuid, {}, {}, {}, {}, {}, {}) \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            uid,
            pg_quote(&model.display_name),
            pg_quote(&model.upstream_name),
            pg_quote(&model.platform_id),
            pg_quote(&model.kind),
            model.enabled,
            temp_sql,
            max_tok_sql,
            model.disable_thinking,
            dims_sql,
        );
        let rows = self.pg.query(&sql)?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "创建模型失败".to_string())
    }

    fn update_model(&self, model: UserModel) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(&model.user_id)?;
        let temp_sql = model
            .temperature
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let max_tok_sql = model
            .max_tokens
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let dims_sql = model
            .dimensions
            .map(|v| format!("{}", v))
            .unwrap_or_else(|| "NULL".to_string());
        let sql = format!(
            "UPDATE model_catalog.models SET display_name = {}, upstream_name = {}, platform_id = {}::uuid, \
             kind = {}, enabled = {}, temperature = {}, max_tokens = {}, disable_thinking = {}, dimensions = {} \
             WHERE id = {} AND user_id = {} \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            pg_quote(&model.display_name),
            pg_quote(&model.upstream_name),
            pg_quote(&model.platform_id),
            pg_quote(&model.kind),
            model.enabled,
            temp_sql,
            max_tok_sql,
            model.disable_thinking,
            dims_sql,
            pg_quote(&model.id),
            uid,
        );
        let rows = self.pg.query(&sql)?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "模型不存在".to_string())
    }

    fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = format!(
            "UPDATE model_catalog.models SET enabled = {} WHERE id = {} AND user_id = {} \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            enabled,
            pg_quote(model_id),
            uid,
        );
        let rows = self.pg.query(&sql)?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "模型不存在".to_string())
    }

    fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = format!(
            "DELETE FROM model_catalog.role_bindings WHERE user_id = {} AND model_id = {}; \
             DELETE FROM model_catalog.models WHERE user_id = {} AND id = {};",
            uid,
            pg_quote(model_id),
            uid,
            pg_quote(model_id),
        );
        self.pg.execute(&sql)
    }

    fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = format!(
            "SELECT role, model_id FROM model_catalog.role_bindings WHERE user_id = {}",
            uid
        );
        Ok(self
            .pg
            .query(&sql)?
            .iter()
            .map(|r| RoleBinding {
                role: r.get_str("role"),
                model_id: r.get_str("model_id"),
            })
            .collect())
    }

    fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        if model_id.trim().is_empty() {
            let sql = format!(
                "DELETE FROM model_catalog.role_bindings WHERE user_id = {} AND role = {}",
                uid,
                pg_quote(role)
            );
            return self.pg.execute(&sql);
        }
        let sql = format!(
            "INSERT INTO model_catalog.role_bindings (user_id, role, model_id) \
             VALUES ({}, {}, {}) \
             ON CONFLICT (user_id, role) DO UPDATE SET model_id = EXCLUDED.model_id, updated_at = now()",
            uid,
            pg_quote(role),
            pg_quote(model_id.trim()),
        );
        self.pg.execute(&sql)
    }
}
