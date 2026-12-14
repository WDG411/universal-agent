//! Real PostgreSQL-backed repositories for `identity.users`, `conversation.threads/messages`,
//! and `model_catalog.{platforms,models,role_bindings}`, plus an in-memory `ModelCatalogStore`
//! fallback for offline unit tests. Zero hardcoded fake models.

pub mod conversations;
pub mod model_catalog;
pub mod model_catalog_pg;
pub mod users;

pub use conversations::PgConversationStore;
pub use model_catalog::{
    InMemoryModelCatalogStore, ModelCatalogStore, ModelPlatform, RoleBinding, UserModel,
    UserModelCatalogService, ALLOWED_MODEL_KINDS, ALLOWED_PROVIDERS, ALLOWED_ROLES,
};
pub use model_catalog_pg::PgModelCatalogStore;
pub use users::PgUserStore;

fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("invalid bigint user_id: {}", user_id))
}
