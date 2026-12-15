use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gateway_server::build_default_app;
use gateway_server::config::GatewayConfig;
use gateway_server::conversations::ComplianceStatus;
use gateway_server::crypto::{make_test_spki_pubkey_b64, parse_client_pubkey_header, StdCipherEngine};
use gateway_server::http::HttpRequest;
use gateway_server::json::parse_json;
use gateway_server::models::ModelCatalogEntry;
use gateway_server::mq::{
    BrokerError, InMemoryOutboxStore, MessageBroker, OutboxRelay, OutboxStatus, OutboxStore,
    QUEUE_RESOURCE_CLEANUP,
};

struct RejectOnceBroker {
    calls: AtomicU64,
}

#[async_trait::async_trait]
impl MessageBroker for RejectOnceBroker {
    async fn publish(&self, _routing_key: &str, _payload: &[u8]) -> Result<(), BrokerError> {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        if idx == 0 {
            Err(BrokerError::Reject("malformed routing key".to_string()))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn integration_full_control_plane_flow_and_rbac_boundaries() {
    let app = build_default_app(GatewayConfig::for_test()).await;
    app.models.register_model(ModelCatalogEntry {
        id: "deepseek-v3".to_string(),
        provider: "deepseek".to_string(),
        display_name: "DeepSeek V3".to_string(),
        context_window: 128_000,
        enabled: true,
        daily_token_quota: 50_000,
        rpm_limit: 60,
    });

    // 1. Register regular user & admin
    let reg_u = app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"bob","email":"bob@corp.io","password":"BobPassword1","role":"User"}"#),
        )
        .await;
    assert_eq!(reg_u.status, 201);
    let bob_id = parse_json(&reg_u.body)
        .unwrap()
        .get_str("id")
        .unwrap()
        .to_string();

    app.auth
        .register("ops", "ops@corp.io", "OpsPassword1", gateway_server::auth::Role::Admin)
        .await
        .expect("bootstrap ops admin");

    let bob_token = parse_json(
        &app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"bob@corp.io","password":"BobPassword1"}"#),
        )
        .await
        .body,
    )
    .unwrap()
    .get_str("access_token")
    .unwrap()
    .to_string();
    let bob_bearer = format!("Bearer {}", bob_token);

    let ops_token = parse_json(
        &app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"ops","password":"OpsPassword1"}"#),
        )
        .await
        .body,
    )
    .unwrap()
    .get_str("access_token")
    .unwrap()
    .to_string();
    let ops_bearer = format!("Bearer {}", ops_token);

    // 2. User cannot access admin routes (403)
    assert_eq!(
        app.handle_request(
            &HttpRequest::new("GET", "/api/admin/users").with_header("Authorization", &bob_bearer)
        )
        .await
        .status,
        403
    );

    // 3. Admin inspects Bob's password via SEC-02 (Fail-Closed without pubkey, enc:v1 with pubkey, 400 on bad key)
    let admin_bad_pk = app
        .handle_request(
            &HttpRequest::new("GET", "/api/admin/users")
                .with_header("Authorization", &ops_bearer)
                .with_header("X-Client-Pubkey", "!!!not-a-key!!!"),
        )
        .await;
    assert_eq!(admin_bad_pk.status, 400);
    assert!(admin_bad_pk.body.contains("INVALID_CLIENT_PUBKEY"));

    let pk_b64 = make_test_spki_pubkey_b64(b"admin-console");
    let pk = parse_client_pubkey_header(Some(&pk_b64)).unwrap().unwrap();
    let admin_users = app
        .handle_request(
            &HttpRequest::new("GET", "/api/admin/users")
                .with_header("Authorization", &ops_bearer)
                .with_header("X-Client-Pubkey", &pk_b64),
        )
        .await;
    assert_eq!(admin_users.status, 200);
    let users_json = parse_json(&admin_users.body).unwrap();
    let bob_entry = users_json
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u.get_str("id") == Some(bob_id.as_str()))
        .unwrap();
    let enc_pwd = bob_entry.get_str("password_encrypted").unwrap();
    assert!(enc_pwd.starts_with("enc:v1:"));
    assert_eq!(
        StdCipherEngine::unwrap_std_envelope_for_test(enc_pwd, &pk).unwrap(),
        b"BobPassword1"
    );

    // 4. Create conversations, pin, update compliance lock-free, verify SSE violation
    let c1 = parse_json(
        &app.handle_request(
            &HttpRequest::new("POST", "/api/conversations")
                .with_header("Authorization", &bob_bearer)
                .with_body(r#"{"title":"First","model_id":"deepseek-v3"}"#),
        )
        .await
        .body,
    )
    .unwrap()
    .get_str("id")
    .unwrap()
    .to_string();

    let comp = app
        .handle_request(
            &HttpRequest::new("PATCH", &format!("/api/conversations/{}/compliance", c1))
                .with_header("Authorization", &ops_bearer)
                .with_body(r#"{"expected":"pending","compliance_status":"flagged","reason":"policy check"}"#),
        )
        .await;
    assert_eq!(comp.status, 200);
    let sse = app
        .handle_request(
            &HttpRequest::new("GET", &format!("/api/streams/{}", c1))
                .with_header("Authorization", &bob_bearer),
        )
        .await;
    assert_eq!(sse.status, 200);
    assert!(sse.body.contains("event: compliance_violation"));

    // 5. Admin resets Bob's password => Bob's old token is immediately revoked (401)
    let reset = app
        .handle_request(
            &HttpRequest::new("POST", &format!("/api/admin/users/{}/reset-password", bob_id))
                .with_header("Authorization", &ops_bearer)
                .with_body(r#"{"new_password":"BobNewPassword2"}"#),
        )
        .await;
    assert_eq!(reset.status, 200);
    assert_eq!(
        app.handle_request(
            &HttpRequest::new("GET", "/api/conversations")
                .with_header("Authorization", &bob_bearer)
        )
        .await
        .status,
        401
    );
}

#[tokio::test]
async fn integration_concurrent_lock_free_compliance_updates() {
    let app = build_default_app(GatewayConfig::for_test()).await;
    let conv = app
        .conversations
        .create_conversation("usr_1", "Concurrency", "deepseek-v3", Some(100))
        .await;

    let mut handles = Vec::new();
    for i in 0..8 {
        let convs = app.conversations.clone();
        let cid = conv.id.clone();
        handles.push(tokio::spawn(async move {
            let st = if i % 2 == 0 {
                ComplianceStatus::Clean
            } else {
                ComplianceStatus::Flagged
            };
            convs
                .update_compliance_status(&cid, None, st, Some(format!("worker-{}", i)))
                .await
                .unwrap();
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    let final_conv = app
        .conversations
        .get_conversation_for_user(&conv.id, "usr_1", false)
        .await
        .unwrap();
    // Initial version = 1 + 8 atomic updates = 9
    assert_eq!(final_conv.compliance_version, 9);
}

#[tokio::test]
async fn integration_outbox_reject_continues_and_expired_lease_reclaims() {
    let store = Arc::new(InMemoryOutboxStore::new());
    let e1 = store
        .enqueue("conv", "c1", QUEUE_RESOURCE_CLEANUP, r#"{"n":1}"#.into(), 1, 100)
        .await;
    let e2 = store
        .enqueue("conv", "c2", QUEUE_RESOURCE_CLEANUP, r#"{"n":2}"#.into(), 2, 100)
        .await;

    // Per-message Reject on e1 must NOT short-circuit e2
    let broker = Arc::new(RejectOnceBroker {
        calls: AtomicU64::new(0),
    });
    let relay = OutboxRelay::new(store.clone(), broker);
    let stats = relay.run_once("w1", 10, 30, 101).await;
    assert_eq!(stats.claimed, 2);
    assert_eq!(stats.rejected, 1);
    assert_eq!(stats.published, 1);
    assert!(!stats.short_circuited);
    assert_eq!(store.get(e1.id).await.unwrap().status, OutboxStatus::Failed);
    assert_eq!(store.get(e2.id).await.unwrap().status, OutboxStatus::Published);

    // Expired lease reclaim check
    let e3 = store
        .enqueue("conv", "c3", QUEUE_RESOURCE_CLEANUP, r#"{"n":3}"#.into(), 3, 200)
        .await;
    let claimed = store.claim_lease("crashed-worker", 10, 15, 200).await;
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, e3.id);
    // Before expiry (t=210): cannot be reclaimed
    assert!(store.claim_lease("w2", 10, 15, 210).await.is_empty());
    // At expiry (t=215): reclaimed cleanly
    let reclaimed = store.claim_lease("w2", 10, 15, 215).await;
    assert_eq!(reclaimed.len(), 1);
    assert_eq!(reclaimed[0].lease_owner.as_deref(), Some("w2"));
}

#[tokio::test]
async fn integration_user_owned_models_zero_fakes_and_email_code() {
    let app = build_default_app(GatewayConfig::for_test()).await;

    // Email verification code flow
    let send = app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/send-code")
                .with_body(r#"{"email":"alice@example.com"}"#),
        )
        .await;
    assert_eq!(send.status, 200);
    let send_again = app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/send-code")
                .with_body(r#"{"email":"alice@example.com"}"#),
        )
        .await;
    assert_eq!(send_again.status, 429);

    let bad_reg = app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/register").with_body(
                r#"{"username":"alice","email":"alice@example.com","password":"AlicePassword1","verification_code":"000000"}"#,
            ),
        )
        .await;
    assert_eq!(bad_reg.status, 400);

    // Register user without SMTP configured
    let reg = app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"alice","email":"alice2@example.com","password":"AlicePassword1","role":"Admin"}"#),
        )
        .await;
    assert_eq!(reg.status, 201);
    let token = parse_json(&reg.body)
        .unwrap()
        .get_str("access_token")
        .unwrap()
        .to_string();
    let bearer = format!("Bearer {}", token);

    // 1. ZERO fake models before user configures their own platform & API key!
    let empty_models = app
        .handle_request(
            &HttpRequest::new("GET", "/api/models").with_header("Authorization", &bearer),
        )
        .await;
    assert_eq!(empty_models.status, 200);
    assert!(parse_json(&empty_models.body)
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());

    // 2. Streaming chat without configured model fails explicitly (NO fake canned reply!)
    let convs = app
        .handle_request(
            &HttpRequest::new("GET", "/api/conversations").with_header("Authorization", &bearer),
        )
        .await;
    assert_eq!(convs.status, 200);
    assert!(parse_json(&convs.body).unwrap().as_array().is_some());

    let created = app
        .handle_request(
            &HttpRequest::new("POST", "/api/conversations")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"title":"Hello"}"#),
        )
        .await;
    assert_eq!(created.status, 201);
    let cid = parse_json(&created.body)
        .unwrap()
        .get_str("id")
        .unwrap()
        .to_string();

    let no_model_stream = app
        .handle_request(
            &HttpRequest::new("POST", &format!("/api/conversations/{}/messages:stream", cid))
                .with_header("Authorization", &bearer)
                .with_body(r#"{"content":"你好"}"#),
        )
        .await;
    assert_eq!(no_model_stream.status, 400);
    assert!(no_model_stream.body.contains("NO_MODEL_CONFIGURED"));

    // 3. User adds their own platform + API key + model + role binding
    let plat = app
        .handle_request(
            &HttpRequest::new("POST", "/api/models/platforms/create")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"name":"My DeepSeek","provider":"deepseek","base_url":"https://api.deepseek.com/v1","api_key":"sk-user-own-key"}"#),
        )
        .await;
    assert_eq!(plat.status, 201);
    let plat_id = parse_json(&plat.body)
        .unwrap()
        .get_str("id")
        .unwrap()
        .to_string();

    let mdl = app
        .handle_request(
            &HttpRequest::new("POST", "/api/models/create")
                .with_header("Authorization", &bearer)
                .with_body(&format!(
                    r#"{{"display_name":"DeepSeek Chat","upstream_name":"deepseek-chat","platform_id":"{}","kind":"chat","enabled":true}}"#,
                    plat_id
                )),
        )
        .await;
    assert_eq!(mdl.status, 201);
    let mdl_id = parse_json(&mdl.body)
        .unwrap()
        .get_str("id")
        .unwrap()
        .to_string();

    let bind = app
        .handle_request(
            &HttpRequest::new("POST", "/api/models/set-role")
                .with_header("Authorization", &bearer)
                .with_body(&format!(r#"{{"role":"normal","model_id":"{}"}}"#, mdl_id)),
        )
        .await;
    assert_eq!(bind.status, 200);

    // 4. Both Web /api/models and Android /api/models/list now return the user's real model
    let web_models = app
        .handle_request(
            &HttpRequest::new("GET", "/api/models").with_header("Authorization", &bearer),
        )
        .await;
    assert_eq!(web_models.status, 200);
    assert_eq!(
        parse_json(&web_models.body)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let android_models = app
        .handle_request(
            &HttpRequest::new("GET", "/api/models/list?include_secrets=false")
                .with_header("Authorization", &bearer),
        )
        .await;
    assert_eq!(android_models.status, 200);
    let amj = parse_json(&android_models.body).unwrap();
    assert_eq!(amj.get_bool("can_manage"), Some(true));
    assert_eq!(amj.get("platforms").unwrap().as_array().unwrap().len(), 1);
    assert_eq!(amj.get("models").unwrap().as_array().unwrap().len(), 1);
}
