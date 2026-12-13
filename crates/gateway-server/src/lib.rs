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

use auth::{AuthService, InMemorySessionStore, InMemoryUserStore};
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
    let conversations = Arc::new(ConversationService::new(
        Arc::new(InMemoryConversationStore::new()),
        streams.clone(),
    ));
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
