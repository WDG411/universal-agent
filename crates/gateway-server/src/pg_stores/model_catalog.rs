//! User-owned Model Catalog domain DTOs, repository trait, application service,
//! and in-memory `ModelCatalogStore` fallback for offline unit tests.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::crypto::{unix_now_secs, CipherEngine};
use crate::llm::UpstreamChatTarget;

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

#[async_trait::async_trait]
pub trait ModelCatalogStore: Send + Sync {
    async fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String>;
    async fn create_platform(
        &self,
        user_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_encrypted: Option<&str>,
    ) -> Result<ModelPlatform, String>;
    async fn update_platform(
        &self,
        user_id: &str,
        platform_id: &str,
        name: &str,
        provider: &str,
        base_url: Option<&str>,
        api_key_update: Option<Option<&str>>, // None = keep existing, Some(None) = clear, Some(Some(enc)) = replace
    ) -> Result<ModelPlatform, String>;
    async fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String>;

    async fn list_models(
        &self,
        user_id: &str,
        include_disabled: bool,
    ) -> Result<Vec<UserModel>, String>;
    async fn create_model(&self, model: UserModel) -> Result<UserModel, String>;
    async fn update_model(&self, model: UserModel) -> Result<UserModel, String>;
    async fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String>;
    async fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String>;

    async fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String>;
    async fn set_role_binding(
        &self,
        user_id: &str,
        role: &str,
        model_id: &str,
    ) -> Result<(), String>;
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

    pub async fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        self.store.list_platforms(user_id).await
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

    pub async fn create_platform(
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
            .await
    }

    pub async fn update_platform(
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
            .await
    }

    pub async fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
        self.store.delete_platform(user_id, platform_id).await
    }

    pub async fn list_models(
        &self,
        user_id: &str,
        include_disabled: bool,
    ) -> Result<Vec<UserModel>, String> {
        self.store.list_models(user_id, include_disabled).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_model(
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
        self.store.create_model(model).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_model(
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
        self.store.update_model(model).await
    }

    pub async fn set_model_enabled(
        &self,
        user_id: &str,
        model_id: &str,
        enabled: bool,
    ) -> Result<UserModel, String> {
        self.store.set_model_enabled(user_id, model_id, enabled).await
    }

    pub async fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
        self.store.delete_model(user_id, model_id).await
    }

    pub async fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
        self.store.list_role_bindings(user_id).await
    }

    pub async fn set_role_binding(
        &self,
        user_id: &str,
        role: &str,
        model_id: &str,
    ) -> Result<(), String> {
        if !ALLOWED_ROLES.iter().any(|(r, _, _, _)| *r == role) {
            return Err(format!("不支持的职责类型: {}", role));
        }
        self.store.set_role_binding(user_id, role, model_id).await
    }

    /// Resolve a user's selected (or default) chat model + platform + decrypted API key
    /// for real upstream LLM streaming. Fails explicitly if user has not configured a model.
    pub async fn resolve_chat_target(
        &self,
        user_id: &str,
        requested_model_id: Option<&str>,
    ) -> Result<(UserModel, UpstreamChatTarget), String> {
        let models = self.store.list_models(user_id, false).await?;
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
            let bindings = self
                .store
                .list_role_bindings(user_id)
                .await
                .unwrap_or_default();
            let bound_id = bindings
                .iter()
                .find(|b| b.role == "normal")
                .or_else(|| bindings.iter().find(|b| b.role == "chitchat"))
                .map(|b| b.model_id.as_str());
            bound_id
                .and_then(|id| chat_models.iter().find(|m| m.id == id).cloned())
                .unwrap_or_else(|| chat_models[0].clone())
        };

        let platforms = self.store.list_platforms(user_id).await?;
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

#[async_trait::async_trait]
impl ModelCatalogStore for InMemoryModelCatalogStore {
    async fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, String> {
        Ok(self
            .platforms
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|p| p.user_id == user_id)
            .cloned()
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

    async fn update_platform(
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

    async fn delete_platform(&self, user_id: &str, platform_id: &str) -> Result<(), String> {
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

    async fn list_models(
        &self,
        user_id: &str,
        include_disabled: bool,
    ) -> Result<Vec<UserModel>, String> {
        Ok(self
            .models
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|m| m.user_id == user_id && (include_disabled || m.enabled))
            .cloned()
            .collect())
    }

    async fn create_model(&self, mut model: UserModel) -> Result<UserModel, String> {
        if model.id.is_empty() {
            model.id = format!("mdl_{:06}", self.seq.fetch_add(1, Ordering::Relaxed));
        }
        self.models
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(model.id.clone(), model.clone());
        Ok(model)
    }

    async fn update_model(&self, model: UserModel) -> Result<UserModel, String> {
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

    async fn set_model_enabled(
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

    async fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), String> {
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

    async fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, String> {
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

    async fn set_role_binding(
        &self,
        user_id: &str,
        role: &str,
        model_id: &str,
    ) -> Result<(), String> {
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
