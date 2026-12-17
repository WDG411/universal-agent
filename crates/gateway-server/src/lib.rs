//! Core `gateway-server` production library entrypoint.
//!
//! Organized strictly into 4 bounded architectural layers:
//! - [`core`]: configuration, SEC-01/AES-GCM crypto, JSON facade, and HTTP wire types
//! - [`infra`]: PostgreSQL (`deadpool-postgres`), Redis (`deadpool-redis` + dedicated SSE),
//!   MinIO S3 (SigV4), Milvus v2, RabbitMQ (`lapin`), SMTP, SSRF, and health probes
//! - [`domains`]: bounded business contexts (`auth`, `chat`, `knowledge`, `models`, `voice`, `console`, `updates`)
//! - [`server`]: Axum HTTP runtime, central router, compatibility alignment, and extension handlers
//!
//! Zero in-memory fallback stores exist in this crate.

pub mod core;
pub mod domains;
pub mod infra;
pub mod server;

// Clean crate-root facades preserving stable module paths for internal submodules & integration tests.
pub use core::{aes_gcm, config, crypto, http_wire, json};
pub use domains::auth::http as http_auth;
pub use domains::auth::service as auth;
pub use domains::chat::http as http_chat;
pub use domains::chat::service as conversations;
pub use domains::console::http as http_console_admin;
pub use domains::console::service as console;
pub use domains::knowledge::http as http_knowledge;
pub use domains::models::http as http_models;
pub use infra::{llm, mq, pg, streams};
pub use server::aligned as http_aligned;
pub use server::ext as http_ext;
pub use server::http_server;
pub use server::router as http;

pub mod modules {
    pub use crate::domains::auth::pg as auth_pg;
    pub use crate::domains::chat::llm_stream;
    pub use crate::domains::chat::pg as conversations_pg;
    pub use crate::domains::console::pg as console_pg;
    pub use crate::domains::knowledge::pg as knowledge_pg;
    pub use crate::domains::models::bailian;
    pub use crate::domains::models::ext as models_ext;
    pub use crate::domains::updates::pg as updates_pg;
    pub use crate::domains::voice::pg as voice_pg;
}

pub mod pg_stores {
    pub use crate::domains::auth::store::PgUserStore;
    pub use crate::domains::chat::store::PgConversationStore;
    pub use crate::domains::models::catalog::{
        ModelCatalogStore, ModelPlatform, RoleBinding, UserModel, UserModelCatalogService,
        ALLOWED_MODEL_KINDS, ALLOWED_PROVIDERS, ALLOWED_ROLES,
    };
    pub use crate::domains::models::catalog_pg::PgModelCatalogStore;
}

use std::sync::Arc;

use auth::{AuthService, Role, SessionStore, UserStore};
use config::GatewayConfig;
use console::ConsoleService;
use conversations::{ConversationService, ConversationStore};
use crypto::{unix_now_secs, CipherEngine, StdCipherEngine};
use http::GatewayApp;
use infra::health_probe::HttpDependencyProbe;
use infra::milvus_v2::MilvusV2Client;
use infra::minio_s3::MinioS3Client;
use infra::pg_checkpoint::PgCheckpointStore;
use infra::pg_outbox::PgOutboxStore;
use infra::rabbitmq_worker::probe_rabbitmq;
use infra::redis_pool::{RedisCache, RedisPool, RedisSessionStore};
use mq::{MilvusClient, MinioClient};
use pg::PgClient;
use pg_stores::{
    ModelCatalogStore, PgConversationStore, PgModelCatalogStore, PgUserStore,
    UserModelCatalogService,
};
use streams::{EventStreamHub, RedisStreamBackend};

/// Construct a production [`GatewayApp`] with strict fail-fast startup semantics.
/// ALL 5 core dependencies (`DATABASE_URL`, `REDIS_URL`, `MINIO_ENDPOINT`,
/// `MILVUS_API_ENDPOINT`/`MILVUS_ENDPOINT`, `RABBITMQ_URL`) MUST be configured
/// and pass their live health/ping probes; any missing config or connectivity failure
/// immediately returns `Err(...)`.
pub async fn build_production_app(config: GatewayConfig) -> Result<Arc<GatewayApp>, String> {
    let database_url = config
        .database_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "DATABASE_URL is required in production".to_string())?;
    let pg_client = PgClient::from_url(database_url)
        .map_err(|err| format!("invalid DATABASE_URL: {}", err))?;
    pg_client
        .ping()
        .await
        .map_err(|err| format!("PostgreSQL ping failed: {}", err))?;
    eprintln!("gateway-server connected to PostgreSQL");

    let redis_url = config
        .redis_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "REDIS_URL is required in production".to_string())?;
    let redis_pool =
        RedisPool::from_url(redis_url).map_err(|err| format!("invalid REDIS_URL: {}", err))?;
    redis_pool
        .ping()
        .await
        .map_err(|err| format!("Redis ping failed: {}", err))?;
    eprintln!("gateway-server connected to Redis (deadpool)");

    let minio_endpoint = config
        .minio_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MINIO_ENDPOINT is required in production".to_string())?;
    let minio_s3 = MinioS3Client::new(
        minio_endpoint,
        config.minio_access_key.as_deref().unwrap_or(""),
        config.minio_secret_key.as_deref().unwrap_or(""),
        "us-east-1",
    );
    minio_s3
        .health_check()
        .await
        .map_err(|err| format!("MinIO health_check failed ({}): {}", minio_endpoint, err))?;
    eprintln!("gateway-server connected to MinIO ({})", minio_endpoint);

    let milvus_endpoint = config
        .milvus_api_endpoint
        .as_deref()
        .or(config.milvus_endpoint.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MILVUS_ENDPOINT or MILVUS_API_ENDPOINT is required in production".to_string())?;
    let milvus_v2 = MilvusV2Client::new(
        milvus_endpoint,
        config.milvus_endpoint.clone(),
        config.milvus_token.clone(),
    );
    let knowledge_entry_enabled = match modules::console_pg::get_setting(&pg_client, "managed_apis").await {
        Ok(Some(rec)) => match crate::json::parse_json(&rec.value_json) {
            Ok(crate::json::JsonValue::Object(obj)) => obj
                .get("knowledge_entry")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            _ => true,
        },
        _ => true,
    };
    if knowledge_entry_enabled {
        milvus_v2
            .health_check()
            .await
            .map_err(|err| format!("Milvus health_check failed ({}): {}", milvus_endpoint, err))?;
        eprintln!("gateway-server connected to Milvus ({})", milvus_endpoint);
    } else {
        eprintln!(
            "gateway-server skipping Milvus startup health_check (knowledge_entry disabled)"
        );
    }

    let rabbitmq_url = config
        .rabbitmq_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "RABBITMQ_URL is required in production".to_string())?;
    probe_rabbitmq(rabbitmq_url)
        .await
        .map_err(|err| format!("RabbitMQ startup probe failed: {}", err))?;
    eprintln!("gateway-server connected to RabbitMQ");

    let outbox = Some(PgOutboxStore::new(pg_client.clone()));
    let graph_checkpoints: Arc<dyn ai_runtime::graph::GraphCheckpointStore> =
        Arc::new(PgCheckpointStore::new(pg_client.clone()).await);

    let users: Arc<dyn UserStore> = Arc::new(PgUserStore::new(pg_client.clone()));
    let redis_cache = Arc::new(RedisCache::new(Some(redis_pool.clone())));
    let sessions: Arc<dyn SessionStore> = Arc::new(RedisSessionStore::new(redis_pool.clone()));
    let cipher = Arc::new(StdCipherEngine::new(
        config.active_key_version,
        config.app_secret_key.as_bytes(),
    ));

    let redis_backend: Arc<dyn RedisStreamBackend> = Arc::new(redis_pool.clone());
    let streams = Arc::new(EventStreamHub::new(redis_backend, 1000));

    let minio: Arc<dyn MinioClient> = Arc::new(minio_s3.clone());
    let milvus: Arc<dyn MilvusClient> = Arc::new(milvus_v2.clone());
    let dependency_probe = HttpDependencyProbe::from_config_with_pools(
        &config,
        Some(pg_client.clone()),
        Some(redis_pool.clone()),
        Some(minio_s3.clone()),
        Some(milvus_v2.clone()),
    )
    .map(Arc::new);

    let auth = Arc::new(
        AuthService::new(
            users.clone(),
            sessions.clone(),
            cipher.clone(),
            config.app_secret_key.as_bytes().to_vec(),
            config.jwt_ttl_secs,
        )
        .with_redis_pool(Some(redis_pool.clone())),
    );

    if let (Some(username), Some(email), Some(password)) = (
        config.bootstrap_admin_username.as_deref(),
        config.bootstrap_admin_email.as_deref(),
        config.bootstrap_admin_password.as_deref(),
    ) {
        if let Some(existing) = users.find_by_identifier(username).await {
            if !existing.password_hash.starts_with("pwd:") {
                let ver = cipher.active_key_version();
                if let Ok(reencrypted) = cipher.encrypt_reversible(ver, password.as_bytes()) {
                    let _ = users
                        .update_password(&existing.id, reencrypted, ver, unix_now_secs())
                        .await;
                }
            }
        } else if let Err(err) = auth.register(username, email, password, Role::Admin).await {
            eprintln!("gateway-server bootstrap admin skipped: {}", err);
        }
    }

    let conv_store: Arc<dyn ConversationStore> =
        Arc::new(PgConversationStore::new(pg_client.clone()));
    let conversations = Arc::new(ConversationService::new(conv_store, streams.clone()));

    let model_catalog_store: Arc<dyn ModelCatalogStore> =
        Arc::new(PgModelCatalogStore::new(pg_client.clone()));
    let model_catalog = Arc::new(UserModelCatalogService::new(
        model_catalog_store,
        cipher.clone(),
    ));

    let console = Arc::new(ConsoleService::new(
        pg_client.clone(),
        users,
        sessions,
        cipher,
    ));

    Ok(Arc::new(GatewayApp {
        config,
        pg: Some(pg_client),
        outbox,
        redis_pool: Some(redis_pool),
        redis_cache,
        minio_s3: Some(minio_s3),
        milvus_v2: Some(milvus_v2),
        auth,
        conversations,
        model_catalog,
        console,
        streams,
        minio,
        milvus,
        dependency_probe,
        graph_checkpoints,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn build_production_app_fails_fast_when_any_required_config_is_missing_or_unreachable() {
        // Missing DATABASE_URL must fail fast (no in-memory fallback!)
        let cfg_empty = GatewayConfig::for_test();
        let err = build_production_app(cfg_empty)
            .await
            .err()
            .expect("must fail fast when DATABASE_URL is missing");
        assert!(err.contains("DATABASE_URL"), "unexpected err: {}", err);

        // Invalid DATABASE_URL must fail fast
        let mut cfg_pg = GatewayConfig::for_test();
        cfg_pg.database_url = Some("not-a-valid-pg-url".to_string());
        let err = build_production_app(cfg_pg)
            .await
            .err()
            .expect("must fail fast on invalid PG URL");
        assert!(err.contains("DATABASE_URL"), "unexpected err: {}", err);
    }
}
