//! Real PostgreSQL-backed repositories for `identity.users`, `conversation.threads/messages`,
//! and `model_catalog.{platforms,models,role_bindings}`, plus an in-memory `ModelCatalogStore`
//! fallback for offline unit tests. Zero hardcoded fake models.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::auth::{AuthError, Role, UserRecord, UserStore};
use crate::conversations::{
    ComplianceStatus, Conversation, ConversationError, ConversationStore, HitlDecision, HitlRecord,
    MessageRecord, ToolCallRecord,
};
use crate::crypto::{unix_now_secs, CipherEngine};
use crate::llm::UpstreamChatTarget;
use crate::pg::{pg_decode_bytea, pg_opt_quote, pg_quote, pg_quote_bytea, PgClient};

// ============================================================================
// 1. User-owned Model Catalog (Platforms + Encrypted API Keys + Models + Roles)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPlatform {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub provider: String, // ollama | dashscope | openai | deepseek | custom
    pub base_url: Option<String>,
    pub has_api_key: bool,
    /// Encrypted with SEC-01 `CipherEngine` at rest (never raw plaintext).
    pub api_key_encrypted: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UserModel {
    pub id: String,
    pub user_id: String,
    pub display_name: String,
    pub upstream_name: String,
    pub platform_id: String,
    pub kind: String, // chat | embedding | rerank | asr | tts | vision
    pub enabled: bool,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub disable_thinking: bool,
    pub dimensions: Option<u32>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleBinding {
    pub role: String,
    pub model_id: String,
}

pub const ALLOWED_PROVIDERS: &[&str] = &["ollama", "dashscope", "openai", "deepseek", "custom"];
pub const ALLOWED_MODEL_KINDS: &[&str] = &["chat", "embedding", "rerank", "asr", "tts", "vision"];
pub const ALLOWED_ROLES: &[(&str, &str, &str, &str)] = &[
    ("router", "意图", "chat", "graph"),
    ("chitchat", "闲聊", "chat", "graph"),
    ("normal", "正常", "chat", "graph"),
    ("reviewer", "审核", "chat", "graph"),
    ("query_expansion", "检索查询扩展", "chat", "knowledge"),
    ("embedding", "检索向量", "embedding", "knowledge"),
    ("rerank", "检索重排", "rerank", "knowledge"),
    ("document_repair", "解析修复优化", "chat", "knowledge"),
    ("chunking_advisor", "分块策略建议", "chat", "knowledge"),
];

pub trait ModelCatalogStore: Send + Sync {
    fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String>;
    fn create_platform(
        &self,
        user_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_encrypted: Option<&str>,
    ) -> Result<ModelPlatform, String>;
    fn update_platform(
        &self,
        user_id: &str,
        platform_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_update: Option<Option<&str>>, // None = keep existing, Some(None) = clear, Some(Some(enc)) = replace
    ) -> Result<ModelPlatform, String>;
    fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String>;

    fn list_models(&self, user_id: &str, include_disabled: bool) -> Result<Vec<UserModel>, String>;
    fn create_model(&self, model: UserModel) -> Result<UserModel, String>;
    fn update_model(&self, model: UserModel) -> Result<UserModel, String>;
    fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String>;
    fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String>;

    fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String>;
    fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), String>;
}

/// High-level service managing user-configured platforms (with encrypted API keys), models,
/// role bindings, and resolving real upstream LLM targets.
pub struct UserModelCatalogService {
    store: Arc<dyn ModelCatalogStore>,
    cipher: Arc<dyn CipherEngine>,
}

impl UserModelCatalogService {
    pub fn new(store: Arc<dyn ModelCatalogStore>, cipher: Arc<dyn CipherEngine>) -> Self {
        Self { store, cipher }
    }

    pub fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        self.store.list_platforms(user_id)
    }

    pub fn decrypt_platform_key(&self, platform: &ModelPlatform) -> Result<Option<String>, String> {
        match platform.api_key_encrypted.as_deref() {
            Some(enc) if !enc.is_empty() => {
                let (_, bytes) = self
                    .cipher
                    .decrypt_reversible(enc)
                    .map_err(|e| format!("decrypt platform api_key failed: {}", e))?;
                let plain = String::from_utf8(bytes)
                    .map_err(|_| "platform api_key is not valid utf-8".to_string())?;
                Ok(Some(plain))
            }
            _ => Ok(None),
        }
    }

    pub fn create_platform(
        &self,
        user_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        raw_api_key: Option<&str>,
    ) -> Result<ModelPlatform, String> {
        let name = name.trim();
        let provider = provider.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err("平台名称不能为空".to_string());
        }
        if !ALLOWED_PROVIDERS.contains(&provider.as_str()) {
            return Err(format!("不支持的平台类型: {}", provider));
        }
        let encrypted = match raw_api_key.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some(k) => {
                let ver = self.cipher.active_key_version();
                let enc = self
                    .cipher
                    .encrypt_reversible(ver, k.as_bytes())
                    .map_err(|e| format!("加密 API Key 失败: {}", e))?;
                Some(enc)
            }
            None => None,
        };
        let clean_url = base_url.map(|s| s.trim()).filter(|s| !s.is_empty());
        self.store
            .create_platform(user_id, name, &provider, clean_url, encrypted.as_deref())
    }

    pub fn update_platform(
        &self,
        user_id: &str,
        platform_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        raw_api_key_update: Option<Option<&str>>,
    ) -> Result<ModelPlatform, String> {
        let name = name.trim();
        let provider = provider.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err("平台名称不能为空".to_string());
        }
        if !ALLOWED_PROVIDERS.contains(&provider.as_str()) {
            return Err(format!("不支持的平台类型: {}", provider));
        }
        let enc_storage: Option<String>;
        let key_update = match raw_api_key_update {
            None => None,
            Some(None) => Some(None),
            Some(Some(raw)) => {
                let k = raw.trim();
                if k.is_empty() {
                    None
                } else {
                    let ver = self.cipher.active_key_version();
                    enc_storage = Some(
                        self.cipher
                            .encrypt_reversible(ver, k.as_bytes())
                            .map_err(|e| format!("加密 API Key 失败: {}", e))?,
                    );
                    Some(enc_storage.as_deref())
                }
            }
        };
        let clean_url = base_url.map(|s| s.trim()).filter(|s| !s.is_empty());
        self.store
            .update_platform(user_id, platform_id, name, &provider, clean_url, key_update)
    }

    pub fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
        self.store.delete_platform(user_id, platform_id)
    }

    pub fn list_models(
        &self,
        user_id: &str,
        include_disabled: bool,
    ) -> Result<Vec<UserModel>, String> {
        self.store.list_models(user_id, include_disabled)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_model(
        &self,
        user_id: &str,
        display_name: &str,
        upstream_name: &str,
        platform_id: &str,
        kind: &str,
        enabled: bool,
        temperature: Option<f64>,
        max_tokens: Option<u32>,
        disable_thinking: bool,
        dimensions: Option<u32>,
    ) -> Result<UserModel, String> {
        let display_name = display_name.trim();
        let upstream_name = upstream_name.trim();
        let kind = kind.trim().to_ascii_lowercase();
        if display_name.is_empty() || upstream_name.is_empty() || platform_id.trim().is_empty() {
            return Err("模型显示名称、上游模型 ID 与所属平台均不能为空".to_string());
        }
        if !ALLOWED_MODEL_KINDS.contains(&kind.as_str()) {
            return Err(format!("不支持的模型类型: {}", kind));
        }
        let dims = if kind == "embedding" {
            Some(dimensions.unwrap_or(1024))
        } else {
            None
        };
        let now = unix_now_secs();
        let model = UserModel {
            id: String::new(),
            user_id: user_id.to_string(),
            display_name: display_name.to_string(),
            upstream_name: upstream_name.to_string(),
            platform_id: platform_id.trim().to_string(),
            kind: kind.clone(),
            enabled,
            temperature: if kind == "chat" { temperature } else { None },
            max_tokens: if kind == "chat" { max_tokens } else { None },
            disable_thinking: if kind == "chat" {
                disable_thinking
            } else {
                false
            },
            dimensions: dims,
            created_at: now,
            updated_at: now,
        };
        self.store.create_model(model)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_model(
        &self,
        user_id: &str,
        model_id: &str,
        display_name: &str,
        upstream_name: &str,
        platform_id: &str,
        kind: &str,
        enabled: bool,
        temperature: Option<f64>,
        max_tokens: Option<u32>,
        disable_thinking: bool,
        dimensions: Option<u32>,
    ) -> Result<UserModel, String> {
        let kind = kind.trim().to_ascii_lowercase();
        if !ALLOWED_MODEL_KINDS.contains(&kind.as_str()) {
            return Err(format!("不支持的模型类型: {}", kind));
        }
        let dims = if kind == "embedding" {
            Some(dimensions.unwrap_or(1024))
        } else {
            None
        };
        let now = unix_now_secs();
        let model = UserModel {
            id: model_id.trim().to_string(),
            user_id: user_id.to_string(),
            display_name: display_name.trim().to_string(),
            upstream_name: upstream_name.trim().to_string(),
            platform_id: platform_id.trim().to_string(),
            kind: kind.clone(),
            enabled,
            temperature: if kind == "chat" { temperature } else { None },
            max_tokens: if kind == "chat" { max_tokens } else { None },
            disable_thinking: if kind == "chat" {
                disable_thinking
            } else {
                false
            },
            dimensions: dims,
            created_at: now,
            updated_at: now,
        };
        self.store.update_model(model)
    }

    pub fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String> {
        self.store.set_model_enabled(user_id, model_id, enabled)
    }

    pub fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
        self.store.delete_model(user_id, model_id)
    }

    pub fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
        self.store.list_role_bindings(user_id)
    }

    pub fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), String> {
        if !ALLOWED_ROLES.iter().any(|(r, _, _, _)| *r == role) {
            return Err(format!("不支持的职责类型: {}", role));
        }
        self.store.set_role_binding(user_id, role, model_id)
    }

    /// Resolve a user's selected (or default) chat model + platform + decrypted API key
    /// for real upstream LLM streaming. Fails explicitly if user has not configured a model.
    pub fn resolve_chat_target(
        &self,
        user_id: &str,
        requested_model_id: Option<&str>,
    ) -> Result<(UserModel, UpstreamChatTarget), String> {
        let models = self.store.list_models(user_id, false)?;
        let chat_models: Vec<UserModel> = models.into_iter().filter(|m| m.kind == "chat").collect();
        if chat_models.is_empty() {
            return Err(
                "尚未配置可用对话模型，请先在「模型控制台」添加你的模型平台（填写你自己的 API Key）并新增对话模型".to_string(),
            );
        }

        let chosen = if let Some(req_id) = requested_model_id.filter(|s| !s.trim().is_empty()) {
            chat_models
                .iter()
                .find(|m| m.id == req_id || m.upstream_name == req_id)
                .cloned()
                .ok_or_else(|| format!("未找到已启用的模型 `{}`，请先在模型控制台确认", req_id))?
        } else {
            let bindings = self.store.list_role_bindings(user_id).unwrap_or_default();
            let bound_id = bindings
                .iter()
                .find(|b| b.role == "normal")
                .or_else(|| bindings.iter().find(|b| b.role == "chitchat"))
                .map(|b| b.model_id.as_str());
            bound_id
                .and_then(|id| chat_models.iter().find(|m| m.id == id).cloned())
                .unwrap_or_else(|| chat_models[0].clone())
        };

        let platforms = self.store.list_platforms(user_id)?;
        let platform = platforms
            .into_iter()
            .find(|p| p.id == chosen.platform_id)
            .ok_or_else(|| "所选模型关联的平台不存在，请重新配置平台".to_string())?;

        let api_key = self.decrypt_platform_key(&platform)?;
        if platform.provider != "ollama" && api_key.as_deref().unwrap_or("").trim().is_empty() {
            return Err(format!(
                "平台「{}」未配置 API Key，请先在模型控制台填写你自己的 API Key",
                platform.name
            ));
        }

        let target = UpstreamChatTarget {
            provider: platform.provider.clone(),
            base_url: platform.base_url.clone().unwrap_or_default(),
            api_key,
            upstream_name: chosen.upstream_name.clone(),
            temperature: chosen.temperature,
            max_tokens: chosen.max_tokens,
        };
        Ok((chosen, target))
    }
}

/// In-memory `ModelCatalogStore` for offline unit tests (starts completely empty — ZERO fake models).
pub struct InMemoryModelCatalogStore {
    platforms: RwLock<BTreeMap<String, ModelPlatform>>,
    models: RwLock<BTreeMap<String, UserModel>>,
    roles: RwLock<BTreeMap<(String, String), String>>,
    seq: AtomicU64,
}

impl InMemoryModelCatalogStore {
    pub fn new() -> Self {
        Self {
            platforms: RwLock::new(BTreeMap::new()),
            models: RwLock::new(BTreeMap::new()),
            roles: RwLock::new(BTreeMap::new()),
            seq: AtomicU64::new(1),
        }
    }
}

impl Default for InMemoryModelCatalogStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelCatalogStore for InMemoryModelCatalogStore {
    fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        Ok(self
            .platforms
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|p| p.user_id == user_id)
            .cloned()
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
        let now = unix_now_secs();
        let id = format!("plat_{:06}", self.seq.fetch_add(1, Ordering::Relaxed));
        let p = ModelPlatform {
            id: id.clone(),
            user_id: user_id.to_string(),
            name: name.to_string(),
            provider: provider.to_string(),
            base_url: base_url.map(|s| s.to_string()),
            has_api_key: api_key_encrypted.is_some(),
            api_key_encrypted: api_key_encrypted.map(|s| s.to_string()),
            created_at: now,
            updated_at: now,
        };
        self.platforms
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, p.clone());
        Ok(p)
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
        let mut guard = self.platforms.write().unwrap_or_else(|e| e.into_inner());
        let p = guard
            .get_mut(platform_id)
            .filter(|p| p.user_id == user_id)
            .ok_or_else(|| "平台不存在".to_string())?;
        p.name = name.to_string();
        p.provider = provider.to_string();
        p.base_url = base_url.map(|s| s.to_string());
        if let Some(upd) = api_key_update {
            p.api_key_encrypted = upd.map(|s| s.to_string());
            p.has_api_key = p.api_key_encrypted.is_some();
        }
        p.updated_at = unix_now_secs();
        Ok(p.clone())
    }

    fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
        let mut guard = self.platforms.write().unwrap_or_else(|e| e.into_inner());
        if guard
            .get(platform_id)
            .map(|p| p.user_id == user_id)
            .unwrap_or(false)
        {
            guard.remove(platform_id);
            self.models
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|_, m| !(m.user_id == user_id && m.platform_id == platform_id));
            Ok(())
        } else {
            Err("平台不存在".to_string())
        }
    }

    fn list_models(&self, user_id: &str, include_disabled: bool) -> Result<Vec<UserModel>, String> {
        Ok(self
            .models
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|m| m.user_id == user_id && (include_disabled || m.enabled))
            .cloned()
            .collect())
    }

    fn create_model(&self, mut model: UserModel) -> Result<UserModel, String> {
        if model.id.is_empty() {
            model.id = format!("mdl_{:06}", self.seq.fetch_add(1, Ordering::Relaxed));
        }
        self.models
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(model.id.clone(), model.clone());
        Ok(model)
    }

    fn update_model(&self, model: UserModel) -> Result<UserModel, String> {
        let mut guard = self.models.write().unwrap_or_else(|e| e.into_inner());
        if !guard
            .get(&model.id)
            .map(|m| m.user_id == model.user_id)
            .unwrap_or(false)
        {
            return Err("模型不存在".to_string());
        }
        guard.insert(model.id.clone(), model.clone());
        Ok(model)
    }

    fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String> {
        let mut guard = self.models.write().unwrap_or_else(|e| e.into_inner());
        let m = guard
            .get_mut(model_id)
            .filter(|m| m.user_id == user_id)
            .ok_or_else(|| "模型不存在".to_string())?;
        m.enabled = enabled;
        m.updated_at = unix_now_secs();
        Ok(m.clone())
    }

    fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
        let mut guard = self.models.write().unwrap_or_else(|e| e.into_inner());
        if guard
            .get(model_id)
            .map(|m| m.user_id == user_id)
            .unwrap_or(false)
        {
            guard.remove(model_id);
            Ok(())
        } else {
            Err("模型不存在".to_string())
        }
    }

    fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
        Ok(self
            .roles
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|((uid, _), _)| uid == user_id)
            .map(|((_, role), model_id)| RoleBinding {
                role: role.clone(),
                model_id: model_id.clone(),
            })
            .collect())
    }

    fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), String> {
        let mut guard = self.roles.write().unwrap_or_else(|e| e.into_inner());
        if model_id.trim().is_empty() {
            guard.remove(&(user_id.to_string(), role.to_string()));
        } else {
            guard.insert(
                (user_id.to_string(), role.to_string()),
                model_id.trim().to_string(),
            );
        }
        Ok(())
    }
}

// ============================================================================
// 2. Real PostgreSQL Implementations (`PgUserStore`, `PgConversationStore`, `PgModelCatalogStore`)
// ============================================================================

fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("invalid bigint user_id: {}", user_id))
}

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

    fn row_to_user(row: &crate::pg::PgRow) -> UserRecord {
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

/// Real PostgreSQL `conversation.threads` + `conversation.messages` store.
pub struct PgConversationStore {
    pg: PgClient,
}

impl PgConversationStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    fn row_to_conv(row: &crate::pg::PgRow) -> Conversation {
        Conversation {
            id: row.get_str("id"),
            user_id: row.get_str("user_id"),
            title: row.get_str("title"),
            model_id: row.get_str("model_id"),
            pinned_at: row.get_u64("pinned_epoch"),
            compliance_status: ComplianceStatus::Pending,
            compliance_version: 1,
            compliance_reason: None,
            created_at: row.get_u64("created_epoch").unwrap_or(0),
            updated_at: row.get_u64("updated_epoch").unwrap_or(0),
        }
    }
}

impl ConversationStore for PgConversationStore {
    fn create(&self, conv: Conversation) -> Conversation {
        let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
        let title = if conv.title.trim().is_empty() {
            "新会话"
        } else {
            conv.title.trim()
        };
        let sql = format!(
            "INSERT INTO conversation.threads (user_id, title, title_source) \
             VALUES ({}, {}, 'user') \
             RETURNING id::text AS id, user_id::text AS user_id, title, ''::text AS model_id, \
             EXTRACT(EPOCH FROM pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
            uid,
            pg_quote(title),
        );
        match self.pg.query(&sql).ok().and_then(|r| r.into_iter().next()) {
            Some(row) => {
                let mut c = Self::row_to_conv(&row);
                c.model_id = conv.model_id;
                c
            }
            None => conv,
        }
    }

    fn get(&self, id: &str) -> Option<Conversation> {
        let sql = format!(
            "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.id::text = {} LIMIT 1",
            pg_quote(id),
        );
        self.pg.query(&sql).ok()?.first().map(Self::row_to_conv)
    }

    fn list_by_user(&self, user_id: &str) -> Vec<Conversation> {
        let uid = match parse_pg_user_id(user_id) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        let sql = format!(
            "SELECT t.id::text AS id, t.user_id::text AS user_id, t.title, \
             COALESCE((SELECT m.model_id FROM conversation.messages m WHERE m.thread_id = t.id AND m.model_id IS NOT NULL ORDER BY m.created_at DESC LIMIT 1), '') AS model_id, \
             EXTRACT(EPOCH FROM t.pinned_at)::bigint AS pinned_epoch, \
             EXTRACT(EPOCH FROM t.created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM t.updated_at)::bigint AS updated_epoch \
             FROM conversation.threads t WHERE t.user_id = {} \
             ORDER BY t.pinned_at DESC NULLS LAST, t.updated_at DESC",
            uid
        );
        self.pg
            .query(&sql)
            .unwrap_or_default()
            .iter()
            .map(Self::row_to_conv)
            .collect()
    }

    fn update_title(&self, id: &str, title: String, _updated_at: u64) -> Option<Conversation> {
        let sql = format!(
            "UPDATE conversation.threads SET title = {}, title_source = 'user', updated_at = now() WHERE id::text = {}",
            pg_quote(title.trim()),
            pg_quote(id),
        );
        let _ = self.pg.execute(&sql);
        self.get(id)
    }

    fn set_pinned(&self, id: &str, pinned_at: Option<u64>, _updated_at: u64) -> Option<Conversation> {
        let pin_expr = if pinned_at.is_some() { "now()" } else { "NULL" };
        let sql = format!(
            "UPDATE conversation.threads SET pinned_at = {}, updated_at = now() WHERE id::text = {}",
            pin_expr,
            pg_quote(id),
        );
        let _ = self.pg.execute(&sql);
        self.get(id)
    }

    fn delete(&self, id: &str) -> bool {
        let sql = format!(
            "DELETE FROM conversation.messages WHERE thread_id::text = {}; \
             DELETE FROM conversation.threads WHERE id::text = {};",
            pg_quote(id),
            pg_quote(id),
        );
        self.pg.execute(&sql).is_ok()
    }

    fn atomic_update_compliance_status(
        &self,
        id: &str,
        _expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<String>,
    ) -> Result<Conversation, ConversationError> {
        let mut c = self
            .get(id)
            .ok_or_else(|| ConversationError::NotFound(id.to_string()))?;
        c.compliance_status = new_status;
        c.compliance_version += 1;
        c.compliance_reason = reason;
        Ok(c)
    }

    fn append_message(&self, msg: MessageRecord) {
        if let Some(conv) = self.get(&msg.conversation_id) {
            let uid = parse_pg_user_id(&conv.user_id).unwrap_or(0);
            let sql = format!(
                "WITH next_seq AS (\
                    SELECT COALESCE(MAX(seq), 0) + 1 AS s FROM conversation.messages WHERE thread_id = {}::uuid\
                ) INSERT INTO conversation.messages (thread_id, user_id, seq, role, content) \
                SELECT {}::uuid, {}, s, {}, {} FROM next_seq; \
                UPDATE conversation.threads SET updated_at = now() WHERE id = {}::uuid;",
                pg_quote(&msg.conversation_id),
                pg_quote(&msg.conversation_id),
                uid,
                pg_quote(&msg.role),
                pg_quote(&msg.content),
                pg_quote(&msg.conversation_id),
            );
            let _ = self.pg.execute(&sql);
        }
    }

    fn list_messages(&self, conversation_id: &str) -> Vec<MessageRecord> {
        let sql = format!(
            "SELECT id::text AS id, thread_id::text AS thread_id, role, content, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
             FROM conversation.messages WHERE thread_id::text = {} \
             ORDER BY seq ASC, created_at ASC",
            pg_quote(conversation_id),
        );
        self.pg
            .query(&sql)
            .unwrap_or_default()
            .iter()
            .map(|r| MessageRecord {
                id: r.get_str("id"),
                conversation_id: r.get_str("thread_id"),
                role: r.get_str("role"),
                content: r.get_str("content"),
                created_at: r.get_u64("created_epoch").unwrap_or(0),
            })
            .collect()
    }

    fn append_tool_call(&self, _call: ToolCallRecord) {}

    fn list_tool_calls(&self, _conversation_id: &str) -> Vec<ToolCallRecord> {
        Vec::new()
    }

    fn append_hitl(&self, _hitl: HitlRecord) {}

    fn decide_hitl(
        &self,
        _conversation_id: &str,
        _hitl_id: &str,
        _decision: HitlDecision,
        _decided_by: String,
        _decided_at: u64,
    ) -> Option<HitlRecord> {
        None
    }

    fn list_hitl(&self, _conversation_id: &str) -> Vec<HitlRecord> {
        Vec::new()
    }
}

/// Real PostgreSQL `model_catalog.{platforms,models,role_bindings}` store.
pub struct PgModelCatalogStore {
    pg: PgClient,
}

impl PgModelCatalogStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    fn row_to_platform(r: &crate::pg::PgRow) -> ModelPlatform {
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

    fn row_to_model(r: &crate::pg::PgRow) -> UserModel {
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
