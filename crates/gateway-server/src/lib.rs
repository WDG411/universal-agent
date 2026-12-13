//! `gateway-server`: agent-react Rust control-plane gateway crate.
//! Pure Rust standard library (zero external dependencies) with trait abstractions
//! for PostgreSQL, Redis Streams, RabbitMQ, MinIO, Milvus, and pluggable `CipherEngine`.

pub mod auth;
pub mod config;
pub mod console;
pub mod conversations;
pub mod crypto;
pub mod http;
pub mod json;
pub mod models;
pub mod mq;
pub mod prod_adapters;
pub mod streams;
pub mod updates;

use std::sync::Arc;

use auth::{AuthService, InMemorySessionStore, InMemoryUserStore, Role};
use config::GatewayConfig;
use console::{ConsoleService, InMemoryConsoleStore};
use conversations::{ConversationService, InMemoryConversationStore};
use crypto::StdCipherEngine;
use http::GatewayApp;
use models::{InMemoryModelStore, ModelService};
use mq::{InMemoryMilvusClient, InMemoryMinioClient, MilvusClient, MinioClient};
use prod_adapters::{
    HttpDependencyProbe, HttpMilvusClient, HttpMinioClient, TcpRedisStreamBackend,
};
use streams::{EventStreamHub, InMemoryRedisStreamBackend, RedisStreamBackend};
use updates::{InMemoryReleaseStore, UpdateService};

/// Construct a [`GatewayApp`] wired from [`GatewayConfig`].
/// Uses real TCP/HTTP/RESP2 production adapters when middleware endpoints are configured
/// in environment variables, and falls back to in-memory implementations by default.
pub fn build_default_app(config: GatewayConfig) -> Arc<GatewayApp> {
    let users = Arc::new(InMemoryUserStore::new());
    let sessions = Arc::new(InMemorySessionStore::new());
    let cipher = Arc::new(StdCipherEngine::new(
        config.active_key_version,
        config.app_secret_key.as_bytes(),
    ));

    let redis_backend: Arc<dyn RedisStreamBackend> = match config
        .redis_url
        .as_deref()
        .and_then(|url| TcpRedisStreamBackend::from_url(url).ok())
    {
        Some(backend) => Arc::new(backend),
        None => Arc::new(InMemoryRedisStreamBackend::new()),
    };
    let streams = Arc::new(EventStreamHub::new(redis_backend, 1000));

    let minio: Arc<dyn MinioClient> = match config.minio_endpoint.as_deref() {
        Some(endpoint) => Arc::new(HttpMinioClient::new(endpoint)),
        None => Arc::new(InMemoryMinioClient::new()),
    };
    let milvus: Arc<dyn MilvusClient> = match config.milvus_endpoint.as_deref() {
        Some(endpoint) => Arc::new(HttpMilvusClient::new(endpoint)),
        None => Arc::new(InMemoryMilvusClient::new()),
    };
    let dependency_probe = HttpDependencyProbe::from_config(&config).map(Arc::new);

    let auth = Arc::new(AuthService::new(
        users.clone(),
        sessions.clone(),
        cipher.clone(),
        config.app_secret_key.as_bytes().to_vec(),
        config.jwt_ttl_secs,
    ));

    if let (Some(username), Some(email), Some(password)) = (
        config.bootstrap_admin_username.as_deref(),
        config.bootstrap_admin_email.as_deref(),
        config.bootstrap_admin_password.as_deref(),
    ) {
        if let Err(err) = auth.register(username, email, password, Role::Admin) {
            eprintln!("gateway-server bootstrap admin skipped: {}", err);
        }
    }

    let conversations = Arc::new(ConversationService::new(
        Arc::new(InMemoryConversationStore::new()),
        streams.clone(),
    ));
    let models = Arc::new(ModelService::new(Arc::new(InMemoryModelStore::new())));
    for entry in [
        models::ModelCatalogEntry {
            id: "deepseek-v3-chat".to_string(),
            provider: "DeepSeek".to_string(),
            display_name: "DeepSeek V3".to_string(),
            context_window: 65_536,
            enabled: true,
            daily_token_quota: 200_000,
            rpm_limit: 60,
        },
        models::ModelCatalogEntry {
            id: "qwen-2.5-72b-instruct".to_string(),
            provider: "Qwen".to_string(),
            display_name: "Qwen 2.5 72B".to_string(),
            context_window: 131_072,
            enabled: true,
            daily_token_quota: 200_000,
            rpm_limit: 60,
        },
        models::ModelCatalogEntry {
            id: "gemini-2.5-pro".to_string(),
            provider: "Google".to_string(),
            display_name: "Gemini 2.5 Pro".to_string(),
            context_window: 1_000_000,
            enabled: true,
            daily_token_quota: 200_000,
            rpm_limit: 60,
        },
    ] {
        models.register_model(entry);
    }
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
        auth,
        conversations,
        models,
        console,
        updates,
        streams,
        minio,
        milvus,
        dependency_probe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstraps_admin_user_from_config_when_provided() {
        let mut cfg = GatewayConfig::for_test();
        cfg.bootstrap_admin_username = Some("admin".to_string());
        cfg.bootstrap_admin_email = Some("admin@example.com".to_string());
        cfg.bootstrap_admin_password = Some("Str0ngPass!2026".to_string());

        let app = build_default_app(cfg);
        let login = app
            .auth
            .login("admin", "Str0ngPass!2026")
            .expect("bootstrap admin login");
        assert_eq!(login.role, Role::Admin);
        assert_eq!(login.username, "admin");
    }
}
