//! Shared integration test harness for `gateway-server` using isolated PostgreSQL (`agent_react_test`)
//! and isolated Redis DB 15 (`TEST_REDIS_URL`). All assertions go through the public `GatewayApp::handle_request`
//! HTTP seam without touching production data.

#![allow(dead_code)]

use std::sync::Arc;

use gateway_server::auth::{AuthService, Role, SessionStore, UserStore};
use gateway_server::config::GatewayConfig;
use gateway_server::console::ConsoleService;
use gateway_server::conversations::{ConversationService, ConversationStore};
use gateway_server::crypto::StdCipherEngine;
use gateway_server::http::{GatewayApp, HttpRequest, HttpResponse};
use gateway_server::infra::pg_checkpoint::PgCheckpointStore;
use gateway_server::infra::pg_outbox::PgOutboxStore;
use gateway_server::infra::redis_pool::{RedisCache, RedisPool, RedisSessionStore};
use gateway_server::mq::{MilvusClient, MinioClient};
use gateway_server::pg::PgClient;
use gateway_server::pg_stores::{
    ModelCatalogStore, PgConversationStore, PgModelCatalogStore, PgUserStore,
    UserModelCatalogService,
};
use gateway_server::streams::{EventStreamHub, RedisStreamBackend};
use serde_json::Value;

struct NoopMinio;

#[async_trait::async_trait]
impl MinioClient for NoopMinio {
    async fn delete_objects(&self, _bucket: &str, keys: &[String]) -> Result<usize, String> {
        Ok(keys.len())
    }
    async fn health_check(&self) -> Result<(), String> {
        Ok(())
    }
}

struct NoopMilvus;

#[async_trait::async_trait]
impl MilvusClient for NoopMilvus {
    async fn delete_entities(&self, _collection: &str, ids: &[String]) -> Result<usize, String> {
        Ok(ids.len())
    }
    async fn health_check(&self) -> Result<(), String> {
        Ok(())
    }
}

pub struct TestEnv {
    pub app: Arc<GatewayApp>,
    pub pg: PgClient,
    pub redis_pool: RedisPool,
}

impl TestEnv {
    pub async fn new() -> Self {
        let db_url = std::env::var("TEST_DATABASE_URL")
            .expect("TEST_DATABASE_URL must be set (pointing to isolated agent_react_test DB)");
        assert!(
            db_url.contains("agent_react_test"),
            "Safety guard: TEST_DATABASE_URL must target agent_react_test, got: {db_url}"
        );
        let redis_url = std::env::var("TEST_REDIS_URL")
            .unwrap_or_else(|_| "redis://127.0.0.1:6379/15".to_string());

        let pg = PgClient::from_url(&db_url).expect("connect test PG");
        pg.ping().await.expect("ping test PG");

        let redis_pool = RedisPool::from_url(&redis_url).expect("connect test Redis");
        redis_pool.ping().await.expect("ping test Redis");

        let mut config = GatewayConfig::for_test();
        config.database_url = Some(db_url);
        config.redis_url = Some(redis_url);
        config.app_secret_key = "test-gateway-master-secret-key-32bytes!!".to_string();
        config.android_webhook_secret = Some("test-android-webhook-secret-2026".to_string());

        let outbox = Some(PgOutboxStore::new(pg.clone()));
        let graph_checkpoints: Arc<dyn ai_runtime::graph::GraphCheckpointStore> =
            Arc::new(PgCheckpointStore::new(pg.clone()).await);
        let users: Arc<dyn UserStore> = Arc::new(PgUserStore::new(pg.clone()));
        let redis_cache = Arc::new(RedisCache::new(Some(redis_pool.clone())));
        let sessions: Arc<dyn SessionStore> = Arc::new(RedisSessionStore::new(redis_pool.clone()));
        let cipher = Arc::new(StdCipherEngine::new(
            config.active_key_version,
            config.app_secret_key.as_bytes(),
        ));
        let redis_backend: Arc<dyn RedisStreamBackend> = Arc::new(redis_pool.clone());
        let streams = Arc::new(EventStreamHub::new(redis_backend, 1000));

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
        let conv_store: Arc<dyn ConversationStore> =
            Arc::new(PgConversationStore::new(pg.clone()));
        let conversations = Arc::new(ConversationService::new(conv_store, streams.clone()));
        let model_catalog_store: Arc<dyn ModelCatalogStore> =
            Arc::new(PgModelCatalogStore::new(pg.clone()));
        let model_catalog = Arc::new(UserModelCatalogService::new(
            model_catalog_store,
            cipher.clone(),
        ));
        let console = Arc::new(ConsoleService::new(
            pg.clone(),
            users,
            sessions,
            cipher,
        ));

        let app = Arc::new(GatewayApp {
            config,
            pg: Some(pg.clone()),
            outbox,
            redis_pool: Some(redis_pool.clone()),
            redis_cache,
            minio_s3: None,
            milvus_v2: None,
            auth,
            conversations,
            model_catalog,
            console,
            streams,
            minio: Arc::new(NoopMinio),
            milvus: Arc::new(NoopMilvus),
            dependency_probe: None,
            graph_checkpoints,
        });

        Self {
            app,
            pg,
            redis_pool,
        }
    }

    pub async fn create_user_and_login(
        &self,
        username: &str,
        email: &str,
        password: &str,
        role: Role,
    ) -> (String, String, i64) {
        let _ = self
            .app
            .auth
            .register(username, email, password, role)
            .await
            .expect("register test user");
        let login_req = HttpRequest::new("POST", "/api/auth/login").with_body(&format!(
            r#"{{"username":"{}","password":"{}"}}"#,
            username, password
        ));
        let resp = self.app.handle_request(&login_req).await;
        assert_eq!(
            resp.status, 200,
            "login failed for {username}: {}",
            resp.body
        );
        let json: Value = serde_json::from_str(&resp.body).expect("valid login json");
        let token = json["access_token"]
            .as_str()
            .expect("access_token")
            .to_string();
        let uid = json["user"]["id"].as_i64().expect("user.id");
        let refresh = extract_refresh_cookie(&resp).unwrap_or_default();
        (token, refresh, uid)
    }
}

pub fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let ts = gateway_server::crypto::unix_now_secs();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{ts}_{seq}")
}

pub fn req_auth(method: &str, path: &str, token: &str) -> HttpRequest {
    HttpRequest::new(method, path).with_header("Authorization", &format!("Bearer {token}"))
}

pub fn req_auth_json(method: &str, path: &str, token: &str, body: &str) -> HttpRequest {
    req_auth(method, path, token)
        .with_header("Content-Type", "application/json")
        .with_body(body)
}

pub fn parse_body(resp: &HttpResponse) -> Value {
    serde_json::from_str(&resp.body).unwrap_or_else(|e| {
        panic!(
            "Failed to parse JSON (status={}): {e}\nBody: {}",
            resp.status, resp.body
        )
    })
}

pub fn extract_refresh_cookie(resp: &HttpResponse) -> Option<String> {
    for (k, v) in &resp.extra_headers {
        if k.eq_ignore_ascii_case("set-cookie") && v.contains("agent_refresh=") {
            let after = v.split("agent_refresh=").nth(1)?;
            let token = after.split(';').next()?.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
}

pub fn generate_test_rsa_keypair() -> (rsa::RsaPrivateKey, String) {
    use rsa::pkcs8::EncodePublicKey;
    let mut rng = rand::thread_rng();
    let priv_key = rsa::RsaPrivateKey::new(&mut rng, 2048).expect("gen rsa 2048");
    let pub_key = rsa::RsaPublicKey::from(&priv_key);
    let spki_der = pub_key.to_public_key_der().expect("spki der");
    let b64 = gateway_server::crypto::base64url_encode(spki_der.as_bytes());
    (priv_key, b64)
}

fn b64_std_decode(input: &str) -> Vec<u8> {
    let url_safe = input.trim_end_matches('=').replace('+', "-").replace('/', "_");
    gateway_server::crypto::base64url_decode(&url_safe).expect("decode base64")
}

pub fn decrypt_sec02(priv_key: &rsa::RsaPrivateKey, envelope: &str) -> String {
    let rest = envelope
        .strip_prefix("enc:v1:")
        .expect("envelope must start with enc:v1:");
    let parts: Vec<&str> = rest.split('.').collect();
    assert_eq!(parts.len(), 3, "enc:v1 must have 3 dot-separated parts");

    let ek = b64_std_decode(parts[0]);
    let iv = b64_std_decode(parts[1]);
    let ct = b64_std_decode(parts[2]);
    assert_eq!(iv.len(), 12, "AES-GCM IV must be 12 bytes");
    assert!(ct.len() >= 16, "AES-GCM ct+tag must be at least 16 bytes");

    let aes_key = priv_key
        .decrypt(rsa::Oaep::new::<sha2::Sha256>(), &ek)
        .expect("rsa oaep decrypt");
    let key_arr: [u8; 32] = aes_key.try_into().expect("32-byte AES key");
    let iv_arr: [u8; 12] = iv.try_into().expect("12-byte IV");

    let ct_only = &ct[..ct.len() - 16];
    let zeros = vec![0u8; ct_only.len()];
    let keystream = gateway_server::aes_gcm::aes256_gcm_encrypt(&key_arr, &iv_arr, &zeros);
    let pt: Vec<u8> = ct_only
        .iter()
        .zip(keystream.iter())
        .map(|(c, k)| c ^ k)
        .collect();
    // Verify 16-byte GCM authentication tag matches exactly
    let reencrypted = gateway_server::aes_gcm::aes256_gcm_encrypt(&key_arr, &iv_arr, &pt);
    assert_eq!(reencrypted, ct, "AES-256-GCM auth tag mismatch");
    String::from_utf8(pt).expect("utf8 plaintext")
}

/// Unwind-safe RAII-style guard that disables an admin API switch for the duration of `body`
/// and unconditionally re-enables it even if an assertion panics.
pub async fn with_api_switch_disabled<F, Fut>(
    env: &TestEnv,
    admin_token: &str,
    switch_key: &str,
    body: F,
) where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    use futures_util::FutureExt;

    let off = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/console/apis/toggle",
            admin_token,
            &format!(r#"{{"key":"{switch_key}","enabled":false}}"#),
        ))
        .await;
    assert_eq!(
        off.status, 200,
        "failed to disable switch {switch_key}: {}",
        off.body
    );

    let outcome = std::panic::AssertUnwindSafe(body()).catch_unwind().await;

    let on = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/console/apis/toggle",
            admin_token,
            &format!(r#"{{"key":"{switch_key}","enabled":true}}"#),
        ))
        .await;
    assert_eq!(
        on.status, 200,
        "failed to restore switch {switch_key}: {}",
        on.body
    );

    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
}

/// Remove synthetic Android release rows created during integration tests.
pub async fn cleanup_android_release(env: &TestEnv, version_code: i32) {
    let _ = env
        .pg
        .execute_params(
            "DELETE FROM system.app_releases WHERE platform = 'android' AND version_code = $1",
            &[&version_code],
        )
        .await;
}
