//! B2 + B3 接缝：模型平台/SEC-02 加密回显/角色绑定，以及会话 CRUD、置顶不污染 updated_at、
//! `/api/chat-thread/state` 完整响应体字段断言、HITL `/api/chat/resume` 校验与错误回滚真实 HTTP 集成测试。

mod common;

use common::{
    decrypt_sec02, generate_test_rsa_keypair, parse_body, req_auth, req_auth_json, unique_suffix,
    TestEnv,
};
use gateway_server::auth::Role;

#[tokio::test]
async fn model_platform_crud_sec02_secret_roundtrip_and_role_binding() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (token, _, _) = env
        .create_user_and_login(
            &format!("u_mod_{sfx}"),
            &format!("u_mod_{sfx}@local.test"),
            "ModPass#2026",
            Role::User,
        )
        .await;

    // 1. Create platform with secret API key
    let create_plat = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/models/platforms/create",
            &token,
            r#"{"name":"TestDeepSeek","provider":"deepseek","base_url":"https://api.deepseek.com/v1","api_key":"sk-test-secret-abc123"}"#,
        ))
        .await;
    assert!(
        create_plat.status == 200 || create_plat.status == 201,
        "create platform failed: {} {}",
        create_plat.status,
        create_plat.body
    );

    // 2. Fetch with include_secrets=true + X-Client-Pubkey -> must return enc:v1:... and decrypt back to original key
    let (priv_key, pubkey_b64) = generate_test_rsa_keypair();
    let list_req = req_auth("GET", "/api/models/list?include_secrets=true", &token)
        .with_header("X-Client-Pubkey", &pubkey_b64);
    let list_resp = env.app.handle_request(&list_req).await;
    assert_eq!(list_resp.status, 200, "list models failed: {}", list_resp.body);
    let list_json = parse_body(&list_resp);
    let platforms = list_json["platforms"].as_array().expect("platforms array");
    let plat = platforms
        .iter()
        .find(|p| p["name"] == "TestDeepSeek")
        .expect("created platform must be listed");
    let plat_id = plat["id"].as_str().expect("platform id").to_string();
    let sealed_key = plat["api_key"].as_str().expect("sealed api_key");
    assert!(
        sealed_key.starts_with("enc:v1:"),
        "api_key must be SEC-02 sealed, got: {sealed_key}"
    );
    assert_eq!(decrypt_sec02(&priv_key, sealed_key), "sk-test-secret-abc123");

    // 3. Create model under platform & bind default role "normal"
    let create_model = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/models/create",
            &token,
            &format!(
                r#"{{"display_name":"DS-V3-Test","upstream_name":"deepseek-chat","platform_id":"{plat_id}","kind":"chat"}}"#
            ),
        ))
        .await;
    assert!(
        create_model.status == 200 || create_model.status == 201,
        "create model failed: {} {}",
        create_model.status,
        create_model.body
    );

    let list_resp2 = env
        .app
        .handle_request(&req_auth("GET", "/api/models/list?include_secrets=false", &token))
        .await;
    let list_json2 = parse_body(&list_resp2);
    let model = list_json2["models"]
        .as_array()
        .expect("models array")
        .iter()
        .find(|m| m["display_name"] == "DS-V3-Test")
        .expect("created model must exist");
    let model_id = model["id"].as_str().expect("model id").to_string();

    let set_role = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/models/set-role",
            &token,
            &format!(r#"{{"role":"normal","model_id":"{model_id}"}}"#),
        ))
        .await;
    assert_eq!(set_role.status, 200, "set-role failed: {}", set_role.body);

    let meta_resp = env
        .app
        .handle_request(&req_auth("GET", "/api/meta/models", &token))
        .await;
    assert_eq!(meta_resp.status, 200);
    let meta_json = parse_body(&meta_resp);
    assert_eq!(meta_json["roles"]["normal"], model_id);
}

#[tokio::test]
async fn conversation_crud_pin_preserves_updated_at_and_android_aliases_work() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (token, _, _) = env
        .create_user_and_login(
            &format!("u_conv_{sfx}"),
            &format!("u_conv_{sfx}@local.test"),
            "ConvPass#2026",
            Role::User,
        )
        .await;

    // 1. Create thread with no title -> default title assigned
    let create_resp = env
        .app
        .handle_request(&req_auth_json("POST", "/api/conversations", &token, "{}"))
        .await;
    assert!(
        create_resp.status == 200 || create_resp.status == 201,
        "create conv failed: {} {}",
        create_resp.status,
        create_resp.body
    );
    let created = parse_body(&create_resp);
    let tid = created["id"].as_str().expect("conversation id").to_string();
    let orig_updated_at = created["updated_at"].as_str().unwrap_or("").to_string();

    // Wait 1s so any unintended updated_at mutation would be observable
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;

    // 2. Pin thread -> pinned=true, updated_at MUST NOT change
    let pin_resp = env
        .app
        .handle_request(&req_auth_json(
            "PATCH",
            &format!("/api/conversations/{tid}"),
            &token,
            r#"{"pinned":true}"#,
        ))
        .await;
    assert_eq!(pin_resp.status, 200, "pin failed: {}", pin_resp.body);
    let pinned = parse_body(&pin_resp);
    assert_eq!(pinned["pinned"], true);
    assert_eq!(
        pinned["updated_at"].as_str().unwrap_or(""),
        orig_updated_at,
        "pinning a conversation must NOT mutate updated_at"
    );

    // 3. Rename via Android compat endpoint /api/chat-thread/rename
    let rename_resp = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/chat-thread/rename",
            &token,
            &format!(r#"{{"thread_id":"{tid}","title":"重命名会话"}}"#),
        ))
        .await;
    assert_eq!(rename_resp.status, 200, "rename failed: {}", rename_resp.body);
    assert_eq!(parse_body(&rename_resp)["title"], "重命名会话");

    // 4. Inspect state via Android compat endpoint /api/chat-thread/state and assert full response contract
    let state_resp = env
        .app
        .handle_request(&req_auth(
            "GET",
            &format!("/api/chat-thread/state?thread_id={tid}"),
            &token,
        ))
        .await;
    assert_eq!(state_resp.status, 200, "thread state failed: {}", state_resp.body);
    let state_json = parse_body(&state_resp);
    assert_eq!(state_json["thread_id"], tid);
    assert!(state_json["next_nodes"].is_array());
    assert_eq!(state_json["values"]["status"], "idle");
    assert_eq!(state_json["values"]["message_count"], 0);
    assert_eq!(state_json["values"]["last_role"], "none");
    assert!(state_json["values"]["visited_nodes"].is_array());

    // 5. HITL resume validation negative cases (missing interrupt_id / invalid decision / non-existent interrupt)
    let missing_id = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/chat/resume",
            &token,
            r#"{"decision":{"action":"approve"}}"#,
        ))
        .await;
    assert_eq!(missing_id.status, 400);

    let bad_decision = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/chat/resume",
            &token,
            r#"{"interrupt_id":"00000000-0000-0000-0000-000000000000","decision":{"action":"bogus"}}"#,
        ))
        .await;
    assert_eq!(bad_decision.status, 400);

    let missing_hitl = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/chat/resume",
            &token,
            r#"{"interrupt_id":"00000000-0000-0000-0000-000000000000","decision":{"action":"approve"}}"#,
        ))
        .await;
    assert!(
        missing_hitl.status == 404 || missing_hitl.status == 400,
        "non-existent interrupt must fail cleanly, got {} {}",
        missing_hitl.status,
        missing_hitl.body
    );

    // 6. Delete conversation -> list no longer contains it
    let del_resp = env
        .app
        .handle_request(&req_auth("DELETE", &format!("/api/conversations/{tid}"), &token))
        .await;
    assert!(
        del_resp.status == 200 || del_resp.status == 204,
        "delete conv failed: {} {}",
        del_resp.status,
        del_resp.body
    );

    let list_resp = env
        .app
        .handle_request(&req_auth("GET", "/api/conversations", &token))
        .await;
    assert_eq!(list_resp.status, 200);
    let items = parse_body(&list_resp);
    assert!(
        !items.as_array().unwrap().iter().any(|c| c["id"] == tid),
        "deleted conversation must not appear in list"
    );
}
