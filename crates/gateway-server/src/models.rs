//! Model catalog management and per-user daily token/request quota tracking.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, PartialEq)]
pub struct ModelCatalogEntry {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub context_window: u32,
    pub enabled: bool,
    pub daily_token_quota: u64,
    pub rpm_limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaUsage {
    pub user_id: String,
    pub model_id: String,
    pub day_key: String,
    pub tokens_used: u64,
    pub requests_count: u64,
    pub daily_token_limit: u64,
}

impl QuotaUsage {
    pub fn remaining_tokens(&self) -> u64 {
        self.daily_token_limit.saturating_sub(self.tokens_used)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    ModelNotFound(String),
    ModelDisabled(String),
    QuotaExceeded {
        model_id: String,
        requested: u64,
        remaining: u64,
    },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::ModelNotFound(id) => write!(f, "model not found: {}", id),
            ModelError::ModelDisabled(id) => write!(f, "model is disabled: {}", id),
            ModelError::QuotaExceeded {
                model_id,
                requested,
                remaining,
            } => write!(
                f,
                "quota exceeded for {}: requested {} tokens, remaining {}",
                model_id, requested, remaining
            ),
        }
    }
}

impl std::error::Error for ModelError {}

/// PostgreSQL/Redis repository abstraction for model catalog & quota ledger.
pub trait ModelStore: Send + Sync {
    fn upsert_model(&self, entry: ModelCatalogEntry);
    fn get_model(&self, model_id: &str) -> Option<ModelCatalogEntry>;
    fn list_models(&self, include_disabled: bool) -> Vec<ModelCatalogEntry>;
    fn check_and_consume(
        &self,
        user_id: &str,
        model_id: &str,
        day_key: &str,
        tokens: u64,
        limit: u64,
    ) -> Result<QuotaUsage, ModelError>;
    fn get_usage(&self, user_id: &str, model_id: &str, day_key: &str) -> Option<QuotaUsage>;
}

/// Thread-safe in-memory model catalog & quota tracker.
pub struct InMemoryModelStore {
    catalog: RwLock<BTreeMap<String, ModelCatalogEntry>>,
    usage: RwLock<BTreeMap<(String, String, String), QuotaUsage>>,
}

impl InMemoryModelStore {
    pub fn new() -> Self {
        Self {
            catalog: RwLock::new(BTreeMap::new()),
            usage: RwLock::new(BTreeMap::new()),
        }
    }
}

impl Default for InMemoryModelStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelStore for InMemoryModelStore {
    fn upsert_model(&self, entry: ModelCatalogEntry) {
        self.catalog
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(entry.id.clone(), entry);
    }

    fn get_model(&self, model_id: &str) -> Option<ModelCatalogEntry> {
        self.catalog
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(model_id)
            .cloned()
    }

    fn list_models(&self, include_disabled: bool) -> Vec<ModelCatalogEntry> {
        self.catalog
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|m| include_disabled || m.enabled)
            .cloned()
            .collect()
    }

    fn check_and_consume(
        &self,
        user_id: &str,
        model_id: &str,
        day_key: &str,
        tokens: u64,
        limit: u64,
    ) -> Result<QuotaUsage, ModelError> {
        let mut guard = self.usage.write().unwrap_or_else(|e| e.into_inner());
        let key = (
            user_id.to_string(),
            model_id.to_string(),
            day_key.to_string(),
        );
        let entry = guard.entry(key).or_insert_with(|| QuotaUsage {
            user_id: user_id.to_string(),
            model_id: model_id.to_string(),
            day_key: day_key.to_string(),
            tokens_used: 0,
            requests_count: 0,
            daily_token_limit: limit,
        });
        entry.daily_token_limit = limit;
        let remaining = entry.remaining_tokens();
        if tokens > remaining {
            return Err(ModelError::QuotaExceeded {
                model_id: model_id.to_string(),
                requested: tokens,
                remaining,
            });
        }
        entry.tokens_used += tokens;
        entry.requests_count += 1;
        Ok(entry.clone())
    }

    fn get_usage(&self, user_id: &str, model_id: &str, day_key: &str) -> Option<QuotaUsage> {
        self.usage
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(
                user_id.to_string(),
                model_id.to_string(),
                day_key.to_string(),
            ))
            .cloned()
    }
}

pub struct ModelService {
    store: Arc<dyn ModelStore>,
}

impl ModelService {
    pub fn new(store: Arc<dyn ModelStore>) -> Self {
        Self { store }
    }

    pub fn register_model(&self, entry: ModelCatalogEntry) {
        self.store.upsert_model(entry);
    }

    pub fn set_enabled(&self, model_id: &str, enabled: bool) -> Result<ModelCatalogEntry, ModelError> {
        let mut entry = self
            .store
            .get_model(model_id)
            .ok_or_else(|| ModelError::ModelNotFound(model_id.to_string()))?;
        entry.enabled = enabled;
        self.store.upsert_model(entry.clone());
        Ok(entry)
    }

    pub fn list_models(&self, include_disabled: bool) -> Vec<ModelCatalogEntry> {
        self.store.list_models(include_disabled)
    }

    pub fn consume_quota(
        &self,
        user_id: &str,
        model_id: &str,
        day_key: &str,
        tokens: u64,
    ) -> Result<QuotaUsage, ModelError> {
        let model = self
            .store
            .get_model(model_id)
            .ok_or_else(|| ModelError::ModelNotFound(model_id.to_string()))?;
        if !model.enabled {
            return Err(ModelError::ModelDisabled(model_id.to_string()));
        }
        self.store
            .check_and_consume(user_id, model_id, day_key, tokens, model.daily_token_quota)
    }

    pub fn get_usage(&self, user_id: &str, model_id: &str, day_key: &str) -> Option<QuotaUsage> {
        self.store.get_usage(user_id, model_id, day_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_and_daily_quota_enforcement() {
        let svc = ModelService::new(Arc::new(InMemoryModelStore::new()));
        svc.register_model(ModelCatalogEntry {
            id: "deepseek-v3".to_string(),
            provider: "deepseek".to_string(),
            display_name: "DeepSeek V3".to_string(),
            context_window: 128_000,
            enabled: true,
            daily_token_quota: 1000,
            rpm_limit: 60,
        });
        svc.register_model(ModelCatalogEntry {
            id: "legacy-model".to_string(),
            provider: "legacy".to_string(),
            display_name: "Legacy".to_string(),
            context_window: 4096,
            enabled: false,
            daily_token_quota: 500,
            rpm_limit: 10,
        });

        assert_eq!(svc.list_models(false).len(), 1);
        assert_eq!(svc.list_models(true).len(), 2);

        let u1 = svc
            .consume_quota("usr_1", "deepseek-v3", "2026-12-12", 600)
            .unwrap();
        assert_eq!(u1.remaining_tokens(), 400);
        assert_eq!(u1.requests_count, 1);

        let err = svc
            .consume_quota("usr_1", "deepseek-v3", "2026-12-12", 500)
            .unwrap_err();
        assert_eq!(
            err,
            ModelError::QuotaExceeded {
                model_id: "deepseek-v3".to_string(),
                requested: 500,
                remaining: 400,
            }
        );

        assert_eq!(
            svc.consume_quota("usr_1", "legacy-model", "2026-12-12", 10),
            Err(ModelError::ModelDisabled("legacy-model".to_string()))
        );
    }
}
