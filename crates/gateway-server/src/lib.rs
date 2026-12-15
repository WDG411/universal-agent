//! `gateway-server`: agent-react Rust control-plane gateway crate.
//! Backed by pooled async PostgreSQL (`deadpool-postgres`), pooled async Redis (`deadpool-redis` + `redis`),
//! RabbitMQ AMQP (`lapin` + `tokio`), MinIO S3 (AWS SigV4), Milvus v2 REST API,
//! and user-configured upstream LLM streaming adapters.

pub mod aes_gcm;
pub mod auth;
pub mod config;
pub mod console;
pub mod conversations;
pub mod crypto;
pub mod http;
pub mod http_auth;
pub mod http_chat;
pub mod http_models;
pub mod http_server;
pub mod http_wire;
pub mod http_aligned;
pub mod http_console_admin;
pub mod http_knowledge;
pub mod http_ext;
pub mod infra;
pub mod json;
pub mod llm;
pub mod models;
pub mod modules;
pub mod mq;
pub mod pg;
pub mod pg_stores;
pub mod prod_adapters;
pub mod streams;
pub mod updates;

use std::sync::Arc;

use auth::{AuthService, InMemorySessionStore, InMemoryUserStore, Role, SessionStore, UserStore};
use config::GatewayConfig;
use console::{ConsoleService, InMemoryConsoleStore};
use conversations::{ConversationService, ConversationStore, InMemoryConversationStore};
use crypto::{unix_now_secs, CipherEngine, StdCipherEngine};
use http::GatewayApp;
use infra::milvus_v2::MilvusV2Client;
use infra::minio_s3::MinioS3Client;
use infra::pg_checkpoint::PgCheckpointStore;
use infra::pg_outbox::PgOutboxStore;
use infra::redis_pool::{RedisCache, RedisPool, RedisSessionStore};
use models::{InMemoryModelStore, ModelService};
use mq::{InMemoryMilvusClient, InMemoryMinioClient, MilvusClient, MinioClient};
use pg::PgClient;
use pg_stores::{
    InMemoryModelCatalogStore, ModelCatalogStore, PgConversationStore, PgModelCatalogStore,
    PgUserStore, UserModelCatalogService,
};
use prod_adapters::HttpDependencyProbe;
use streams::{EventStreamHub, InMemoryRedisStreamBackend, RedisStreamBackend};
use updates::{InMemoryReleaseStore, UpdateService};

/// Construct a production [`GatewayApp`] with strict fail-fast startup semantics.
/// Every configured production component (`database_url`, `redis_url`, `minio_endpoint`,
/// `milvus_api_endpoint`/`milvus_endpoint`) MUST initialize and pass its health/ping check;
/// any failure immediately returns `Err(...)` instead of silently falling back to in-memory stores.
pub async fn build_production_app(config: GatewayConfig) -> Result<Arc<GatewayApp>, String> {
    let pg_client = match config
        .database_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(url) => {
            let client = PgClient::from_url(url)
                .map_err(|err| format!("invalid DATABASE_URL: {}", err))?;
            client
                .ping()
                .await
                .map_err(|err| format!("PostgreSQL ping failed: {}", err))?;
            eprintln!("gateway-server connected to PostgreSQL");
            Some(client)
        }
        None => None,
    };

    let redis_pool = match config
        .redis_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(url) => {
            let pool = RedisPool::from_url(url)
                .map_err(|err| format!("invalid REDIS_URL: {}", err))?;
            pool.ping()
                .await
                .map_err(|err| format!("Redis ping failed: {}", err))?;
            eprintln!("gateway-server connected to Redis (deadpool)");
            Some(pool)
        }
        None => None,
    };

    let minio_s3 = match config
        .minio_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(endpoint) => {
            let client = MinioS3Client::new(
                endpoint,
                config.minio_access_key.as_deref().unwrap_or(""),
                config.minio_secret_key.as_deref().unwrap_or(""),
                "us-east-1",
            );
            client
                .health_check()
                .await
                .map_err(|err| format!("MinIO health_check failed ({}): {}", endpoint, err))?;
            eprintln!("gateway-server connected to MinIO ({})", endpoint);
            Some(client)
        }
        None => None,
    };

    let milvus_v2 = match config
        .milvus_api_endpoint
        .as_deref()
        .or(config.milvus_endpoint.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(endpoint) => {
            let client = MilvusV2Client::new(
                endpoint,
                config.milvus_endpoint.clone(),
                config.milvus_token.clone(),
            );
            client
                .health_check()
                .await
                .map_err(|err| format!("Milvus health_check failed ({}): {}", endpoint, err))?;
            eprintln!("gateway-server connected to Milvus ({})", endpoint);
            Some(client)
        }
        None => None,
    };

    Ok(build_app_with_infra(
        config,
        pg_client,
        redis_pool,
        minio_s3,
        milvus_v2,
    )
    .await)
}

/// Construct a [`GatewayApp`] wired from [`GatewayConfig`] for offline unit tests.
/// Connects to real PostgreSQL (`DATABASE_URL`), Redis, MinIO, and Milvus when reachable,
/// and falls back to empty in-memory stores for offline unit tests (ZERO fake models/data).
pub async fn build_default_app(config: GatewayConfig) -> Arc<GatewayApp> {
    let pg_client = match config.database_url.as_deref() {
        Some(url) => match PgClient::from_url(url) {
            Ok(client) => match client.ping().await {
                Ok(()) => {
                    eprintln!("gateway-server connected to PostgreSQL");
                    Some(client)
                }
                Err(err) => {
                    eprintln!("gateway-server PostgreSQL ping failed (falling back): {}", err);
                    None
                }
            },
            Err(err) => {
                eprintln!("gateway-server invalid DATABASE_URL: {}", err);
                None
            }
        },
        None => None,
    };

    let redis_pool = match config.redis_url.as_deref() {
        Some(url) => match RedisPool::from_url(url) {
            Ok(pool) => match pool.ping().await {
                Ok(()) => {
                    eprintln!("gateway-server connected to Redis (deadpool)");
                    Some(pool)
                }
                Err(err) => {
                    eprintln!("gateway-server Redis ping failed (falling back): {}", err);
                    None
                }
            },
            Err(err) => {
                eprintln!("gateway-server invalid REDIS_URL: {}", err);
                None
            }
        },
        None => None,
    };

    let minio_s3 = config.minio_endpoint.as_deref().map(|endpoint| {
        MinioS3Client::new(
            endpoint,
            config.minio_access_key.as_deref().unwrap_or(""),
            config.minio_secret_key.as_deref().unwrap_or(""),
            "us-east-1",
        )
    });

    let milvus_v2 = config
        .milvus_api_endpoint
        .as_deref()
        .or(config.milvus_endpoint.as_deref())
        .map(|endpoint| {
            MilvusV2Client::new(
                endpoint,
                config.milvus_endpoint.clone(),
                config.milvus_token.clone(),
            )
        });

    build_app_with_infra(config, pg_client, redis_pool, minio_s3, milvus_v2).await
}

async fn build_app_with_infra(
    config: GatewayConfig,
    pg_client: Option<PgClient>,
    redis_pool: Option<RedisPool>,
    minio_s3: Option<MinioS3Client>,
    milvus_v2: Option<MilvusV2Client>,
) -> Arc<GatewayApp> {
    let outbox = pg_client.clone().map(PgOutboxStore::new);
    let graph_checkpoints: Arc<dyn ai_runtime::graph::GraphCheckpointStore> =
        match pg_client.clone() {
            Some(pg) => Arc::new(PgCheckpointStore::new(pg).await),
            None => Arc::new(ai_runtime::graph::InMemoryCheckpointStore::default()),
        };

    let users: Arc<dyn UserStore> = match pg_client.clone() {
        Some(pg) => Arc::new(PgUserStore::new(pg)),
        None => Arc::new(InMemoryUserStore::new()),
    };

    let redis_cache = Arc::new(RedisCache::new(redis_pool.clone()));

    let sessions: Arc<dyn SessionStore> = match redis_pool.clone() {
        Some(pool) => Arc::new(RedisSessionStore::new(pool)),
        None => Arc::new(InMemorySessionStore::new()),
    };
    let cipher = Arc::new(StdCipherEngine::new(
        config.active_key_version,
        config.app_secret_key.as_bytes(),
    ));

    let redis_backend: Arc<dyn RedisStreamBackend> = match redis_pool.clone() {
        Some(pool) => Arc::new(pool),
        None => Arc::new(InMemoryRedisStreamBackend::new()),
    };
    let streams = Arc::new(EventStreamHub::new(redis_backend, 1000));

    let minio: Arc<dyn MinioClient> = match minio_s3.clone() {
        Some(client) => Arc::new(client),
        None => Arc::new(InMemoryMinioClient::new()),
    };

    let milvus: Arc<dyn MilvusClient> = match milvus_v2.clone() {
        Some(client) => Arc::new(client),
        None => Arc::new(InMemoryMilvusClient::new()),
    };
    let dependency_probe = HttpDependencyProbe::from_config_with_pools(
        &config,
        pg_client.clone(),
        redis_pool.clone(),
        minio_s3.clone(),
        milvus_v2.clone(),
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
        .with_redis_pool(redis_pool.clone()),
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

    let conv_store: Arc<dyn ConversationStore> = match pg_client.clone() {
        Some(pg) => Arc::new(PgConversationStore::new(pg)),
        None => Arc::new(InMemoryConversationStore::new()),
    };
    let conversations = Arc::new(ConversationService::new(conv_store, streams.clone()));

    let model_catalog_store: Arc<dyn ModelCatalogStore> = match pg_client.clone() {
        Some(pg) => Arc::new(PgModelCatalogStore::new(pg)),
        None => Arc::new(InMemoryModelCatalogStore::new()),
    };
    let model_catalog = Arc::new(UserModelCatalogService::new(
        model_catalog_store,
        cipher.clone(),
    ));

    // Legacy in-memory service stubs retained solely for backward compatibility with
    // offline/legacy unit tests when `pg` is `None`. Production traffic bypasses these
    // stores and persists directly to PostgreSQL:
    // - `models`  -> production routes use `self.model_catalog` (`PgModelCatalogStore`)
    //                and `crate::modules::models_ext`.
    // - `console` -> production admin routes use `crate::modules::console_pg` directly
    //                via `self.pg` (and `admin_list_users` delegates to `PgUserStore` /
    //                `RedisSessionStore`).
    // - `updates` -> production webhook & release checks use `crate::modules::updates_pg`
    //                directly via `self.pg`.
    let models = Arc::new(ModelService::new(Arc::new(InMemoryModelStore::new())));
    let console = Arc::new(ConsoleService::new(
        Arc::new(InMemoryConsoleStore::new()),
        users,
        sessions,
        cipher,
        streams.clone(),
    ));
    let updates = Arc::new(UpdateService::new(
        Arc::new(InMemoryReleaseStore::new()),
        streams.clone(),
        config.android_webhook_secret.clone(),
    ));

    Arc::new(GatewayApp {
        config,
        pg: pg_client,
        outbox,
        redis_pool,
        redis_cache,
        minio_s3,
        milvus_v2,
        auth,
        conversations,
        models,
        model_catalog,
        console,
        updates,
        streams,
        minio,
        milvus,
        dependency_probe,
        graph_checkpoints,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bootstraps_admin_user_from_config_when_provided() {
        let mut cfg = GatewayConfig::for_test();
        cfg.bootstrap_admin_username = Some("admin".to_string());
        cfg.bootstrap_admin_email = Some("admin@example.com".to_string());
        cfg.bootstrap_admin_password = Some("Str0ngPass!2026".to_string());

        let app = build_default_app(cfg).await;
        let login = app
            .auth
            .login("admin", "Str0ngPass!2026")
            .await
            .expect("bootstrap admin login");
        assert_eq!(login.role, Role::Admin);
        assert_eq!(login.username, "admin");
        // Zero hardcoded fake models!
        assert!(app
            .model_catalog
            .list_models(&login.user_id, true)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn build_production_app_fails_fast_on_invalid_or_unreachable_dependencies() {
        let mut cfg_pg = GatewayConfig::for_test();
        cfg_pg.database_url = Some("not-a-valid-pg-url".to_string());
        let err = build_production_app(cfg_pg)
            .await
            .err()
            .expect("must fail fast on invalid PG URL");
        assert!(err.contains("DATABASE_URL"), "unexpected err: {}", err);

        let mut cfg_redis = GatewayConfig::for_test();
        cfg_redis.redis_url = Some("redis://127.0.0.1:1/0".to_string());
        let err = build_production_app(cfg_redis)
            .await
            .err()
            .expect("must fail fast on unreachable Redis");
        assert!(
            err.contains("Redis") || err.contains("REDIS_URL"),
            "unexpected err: {}",
            err
        );

        let mut cfg_minio = GatewayConfig::for_test();
        cfg_minio.minio_endpoint = Some("http://127.0.0.1:1".to_string());
        let err = build_production_app(cfg_minio)
            .await
            .err()
            .expect("must fail fast on unreachable MinIO");
        assert!(err.contains("MinIO"), "unexpected err: {}", err);

        let mut cfg_milvus = GatewayConfig::for_test();
        cfg_milvus.milvus_endpoint = Some("http://127.0.0.1:1".to_string());
        let err = build_production_app(cfg_milvus)
            .await
            .err()
            .expect("must fail fast on unreachable Milvus");
        assert!(err.contains("Milvus"), "unexpected err: {}", err);
    }
}
