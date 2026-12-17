//! PostgreSQL repository for `model_catalog.{platforms,models,role_bindings}`.

use crate::pg::{parse_pg_user_id, pg_decode_bytea, PgClient, PgRow};

use super::catalog::{ModelCatalogStore, ModelPlatform, RoleBinding, UserModel};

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

#[async_trait::async_trait]
impl ModelCatalogStore for PgModelCatalogStore {
    async fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = "SELECT id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM model_catalog.platforms WHERE user_id = $1 ORDER BY created_at ASC, id ASC";
        Ok(self
            .pg
            .query_params(sql, &[&uid])
            .await?
            .iter()
            .map(Self::row_to_platform)
            .collect())
    }

    async fn create_platform(
        &self,
        user_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_encrypted: Option<&str>,
    ) -> Result<ModelPlatform, String> {
        let uid = parse_pg_user_id(user_id)?;
        let base_url_opt = base_url.map(str::trim).filter(|s| !s.is_empty());
        let api_key_bytes: Option<&[u8]> = api_key_encrypted.map(str::as_bytes);
        let sql = "INSERT INTO model_catalog.platforms (user_id, name, provider, base_url, api_key_ciphertext) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        let rows = self
            .pg
            .query_params(sql, &[&uid, &name, &provider, &base_url_opt, &api_key_bytes])
            .await?;
        rows.first()
            .map(Self::row_to_platform)
            .ok_or_else(|| "创建平台失败".to_string())
    }

    async fn update_platform(
        &self,
        user_id: &str,
        platform_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_update: Option<Option<&str>>,
    ) -> Result<ModelPlatform, String> {
        let uid = parse_pg_user_id(user_id)?;
        let base_url_opt = base_url.map(str::trim).filter(|s| !s.is_empty());
        let rows = match api_key_update {
            None => {
                let sql = "UPDATE model_catalog.platforms SET name = $1, provider = $2, base_url = $3 \
                     WHERE id::text = $4 AND user_id = $5 \
                     RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
                     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
                self.pg
                    .query_params(sql, &[&name, &provider, &base_url_opt, &platform_id, &uid])
                    .await?
            }
            Some(None) => {
                let sql = "UPDATE model_catalog.platforms SET name = $1, provider = $2, base_url = $3, api_key_ciphertext = NULL \
                     WHERE id::text = $4 AND user_id = $5 \
                     RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
                     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
                self.pg
                    .query_params(sql, &[&name, &provider, &base_url_opt, &platform_id, &uid])
                    .await?
            }
            Some(Some(s)) => {
                let key_bytes = s.as_bytes();
                let sql = "UPDATE model_catalog.platforms SET name = $1, provider = $2, base_url = $3, api_key_ciphertext = $4 \
                     WHERE id::text = $5 AND user_id = $6 \
                     RETURNING id::text AS id, user_id::text AS user_id, name, provider, base_url, api_key_ciphertext, \
                     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
                self.pg
                    .query_params(
                        sql,
                        &[
                            &name,
                            &provider,
                            &base_url_opt,
                            &key_bytes,
                            &platform_id,
                            &uid,
                        ],
                    )
                    .await?
            }
        };
        rows.first()
            .map(Self::row_to_platform)
            .ok_or_else(|| "平台不存在".to_string())
    }

    async fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let mut conn = self.pg.acquire().await?;
        let tx = conn.begin().await?;
        tx.execute_params(
            "DELETE FROM model_catalog.role_bindings WHERE user_id = $1 AND model_id IN (\
                SELECT id FROM model_catalog.models WHERE user_id = $1 AND platform_id::text = $2\
            )",
            &[&uid, &platform_id],
        )
        .await?;
        tx.execute_params(
            "DELETE FROM model_catalog.models WHERE user_id = $1 AND platform_id::text = $2",
            &[&uid, &platform_id],
        )
        .await?;
        tx.execute_params(
            "DELETE FROM model_catalog.platforms WHERE user_id = $1 AND id::text = $2",
            &[&uid, &platform_id],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn list_models(&self, user_id: &str, include_disabled: bool) -> Result<Vec<UserModel>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = if include_disabled {
            "SELECT id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM model_catalog.models WHERE user_id = $1 ORDER BY created_at ASC, id ASC"
        } else {
            "SELECT id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM model_catalog.models WHERE user_id = $1 AND enabled = true ORDER BY created_at ASC, id ASC"
        };
        Ok(self
            .pg
            .query_params(sql, &[&uid])
            .await?
            .iter()
            .map(Self::row_to_model)
            .collect())
    }

    async fn create_model(&self, model: UserModel) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(&model.user_id)?;
        let max_tokens = model.max_tokens.map(|v| v as i32);
        let dimensions = model.dimensions.map(|v| v as i32);
        let sql = "INSERT INTO model_catalog.models \
             (user_id, display_name, upstream_name, platform_id, kind, enabled, temperature, max_tokens, disable_thinking, dimensions) \
             VALUES ($1, $2, $3, $4::uuid, $5, $6, $7, $8, $9, $10) \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        let rows = self
            .pg
            .query_params(
                sql,
                &[
                    &uid,
                    &model.display_name,
                    &model.upstream_name,
                    &model.platform_id,
                    &model.kind,
                    &model.enabled,
                    &model.temperature,
                    &max_tokens,
                    &model.disable_thinking,
                    &dimensions,
                ],
            )
            .await?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "创建模型失败".to_string())
    }

    async fn update_model(&self, model: UserModel) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(&model.user_id)?;
        let max_tokens = model.max_tokens.map(|v| v as i32);
        let dimensions = model.dimensions.map(|v| v as i32);
        let sql = "UPDATE model_catalog.models SET display_name = $1, upstream_name = $2, platform_id = $3::uuid, \
             kind = $4, enabled = $5, temperature = $6, max_tokens = $7, disable_thinking = $8, dimensions = $9 \
             WHERE id = $10 AND user_id = $11 \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        let rows = self
            .pg
            .query_params(
                sql,
                &[
                    &model.display_name,
                    &model.upstream_name,
                    &model.platform_id,
                    &model.kind,
                    &model.enabled,
                    &model.temperature,
                    &max_tokens,
                    &model.disable_thinking,
                    &dimensions,
                    &model.id,
                    &uid,
                ],
            )
            .await?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "模型不存在".to_string())
    }

    async fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = "UPDATE model_catalog.models SET enabled = $1 WHERE id = $2 AND user_id = $3 \
             RETURNING id, user_id::text AS user_id, display_name, upstream_name, platform_id::text AS platform_id, \
             kind, enabled, temperature, max_tokens, disable_thinking, dimensions, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
        let rows = self
            .pg
            .query_params(sql, &[&enabled, &model_id, &uid])
            .await?;
        rows.first()
            .map(Self::row_to_model)
            .ok_or_else(|| "模型不存在".to_string())
    }

    async fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let mut conn = self.pg.acquire().await?;
        let tx = conn.begin().await?;
        tx.execute_params(
            "DELETE FROM model_catalog.role_bindings WHERE user_id = $1 AND model_id = $2",
            &[&uid, &model_id],
        )
        .await?;
        tx.execute_params(
            "DELETE FROM model_catalog.models WHERE user_id = $1 AND id = $2",
            &[&uid, &model_id],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
        let uid = parse_pg_user_id(user_id)?;
        let sql = "SELECT role, model_id FROM model_catalog.role_bindings WHERE user_id = $1";
        Ok(self
            .pg
            .query_params(sql, &[&uid])
            .await?
            .iter()
            .map(|r| RoleBinding {
                role: r.get_str("role"),
                model_id: r.get_str("model_id"),
            })
            .collect())
    }

    async fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let trimmed_model_id = model_id.trim();
        if trimmed_model_id.is_empty() {
            self.pg
                .execute_params(
                    "DELETE FROM model_catalog.role_bindings WHERE user_id = $1 AND role = $2",
                    &[&uid, &role],
                )
                .await?;
            return Ok(());
        }
        self.pg
            .execute_params(
                "INSERT INTO model_catalog.role_bindings (user_id, role, model_id) \
                 VALUES ($1, $2, $3) \
                 ON CONFLICT (user_id, role) DO UPDATE SET model_id = EXCLUDED.model_id, updated_at = now()",
                &[&uid, &role, &trimmed_model_id],
            )
            .await?;
        Ok(())
    }
}
