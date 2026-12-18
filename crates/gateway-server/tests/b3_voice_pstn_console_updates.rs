//! B4 + B5 + B6 接缝：
//! - B4 语音配置、多租户音色隔离、受控接口 `voice_sessions` 开关阻断
//! - B5 代打电话（PSTN）分身 / 模板 / 通讯录 CRUD 与未命中通话 404
//! - B6 系统管理控制台 RBAC 拦截、用户与邮箱池 SEC-02 密钥解密、角色/提示词/公告/大屏指标、以及 Android 更新 Webhook 验签与查询

mod common;

use common::{
    decrypt_sec02, generate_test_rsa_keypair, parse_body, req_auth, req_auth_json, unique_suffix,
    TestEnv,
};
use gateway_server::auth::Role;
use gateway_server::http::HttpRequest;

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL (isolated PG + Redis)"]
async fn b4_voice_config_and_voice_sessions_switch_guard() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (admin_tok, _, _) = env
        .create_user_and_login(
            &format!("adm_vc_{sfx}"),
            &format!("adm_vc_{sfx}@local.test"),
            "AdminPass#2026",
            Role::Admin,
        )
        .await;
    let (user_tok, _, _) = env
        .create_user_and_login(
            &format!("usr_vc_{sfx}"),
            &format!("usr_vc_{sfx}@local.test"),
            "UserPass#2026",
            Role::User,
        )
        .await;

    // 1. GET /api/voice/config returns real ASR / TTS / system_voices structure
    let cfg_resp = env
        .app
        .handle_request(&req_auth("GET", "/api/voice/config", &user_tok))
        .await;
    assert_eq!(cfg_resp.status, 200, "voice config failed: {}", cfg_resp.body);
    let cfg_json = parse_body(&cfg_resp);
    assert!(cfg_json["asr_models"].is_array());
    assert!(cfg_json["system_voices"].is_array());
    assert!(cfg_json["voices"].is_array());

    // 2. Disabling voice_sessions switch blocks POST /api/voice/sessions with 403
    let off = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/console/apis/toggle",
            &admin_tok,
            r#"{"key":"voice_sessions","enabled":false}"#,
        ))
        .await;
    assert_eq!(off.status, 200, "toggle voice_sessions off failed: {}", off.body);

    let blocked = env
        .app
        .handle_request(&req_auth_json("POST", "/api/voice/sessions", &user_tok, "{}"))
        .await;
    assert_eq!(
        blocked.status, 403,
        "voice_sessions disabled must return 403, got {} {}",
        blocked.status, blocked.body
    );

    // Restore switch
    let on = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/console/apis/toggle",
            &admin_tok,
            r#"{"key":"voice_sessions","enabled":true}"#,
        ))
        .await;
    assert_eq!(on.status, 200);
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL (isolated PG + Redis)"]
async fn b5_pstn_personas_templates_contacts_crud_and_isolation() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (tok_a, _, _) = env
        .create_user_and_login(
            &format!("pstn_a_{sfx}"),
            &format!("pstn_a_{sfx}@local.test"),
            "PstnPass#2026",
            Role::User,
        )
        .await;
    let (tok_b, _, _) = env
        .create_user_and_login(
            &format!("pstn_b_{sfx}"),
            &format!("pstn_b_{sfx}@local.test"),
            "PstnPass#2026",
            Role::User,
        )
        .await;

    // 1. Create persona, template, contact as user A
    let p_resp = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/pstn/personas",
            &tok_a,
            r#"{"name":"私人助理","self_name":"小陈","speaking_style":"礼貌简洁","background":"代处理快递与预约","is_default":true}"#,
        ))
        .await;
    assert!(p_resp.status == 200 || p_resp.status == 201, "save persona: {} {}", p_resp.status, p_resp.body);
    let pid = parse_body(&p_resp)["id"].as_str().expect("persona id").to_string();

    let t_resp = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/pstn/templates",
            &tok_a,
            &format!(r#"{{"title":"快递改派","objective_template":"改派到前台","opening_line_template":"您好","persona_id":"{pid}"}}"#),
        ))
        .await;
    assert!(t_resp.status == 200 || t_resp.status == 201, "save template: {} {}", t_resp.status, t_resp.body);
    let tid = parse_body(&t_resp)["id"].as_str().expect("template id").to_string();

    let c_resp = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/pstn/contacts",
            &tok_a,
            r#"{"display_name":"顺丰小哥","phone_number":"13800138000","relationship":"快递员"}"#,
        ))
        .await;
    assert!(c_resp.status == 200 || c_resp.status == 201, "save contact: {} {}", c_resp.status, c_resp.body);
    let cid = parse_body(&c_resp)["id"].as_str().expect("contact id").to_string();

    // 2. Multi-tenant isolation: user B must NOT see user A's assets
    let b_personas = parse_body(&env.app.handle_request(&req_auth("GET", "/api/pstn/personas", &tok_b)).await);
    assert!(b_personas.as_array().unwrap().is_empty(), "user B must not see user A personas");
    let b_contacts = parse_body(&env.app.handle_request(&req_auth("GET", "/api/pstn/contacts", &tok_b)).await);
    assert!(b_contacts.as_array().unwrap().is_empty(), "user B must not see user A contacts");

    // 3. Delete all created assets as user A
    let del_t = env
        .app
        .handle_request(&req_auth_json("POST", "/api/pstn/templates/delete", &tok_a, &format!(r#"{{"id":"{tid}"}}"#)))
        .await;
    assert!(del_t.status == 200 || del_t.status == 204);
    let del_c = env
        .app
        .handle_request(&req_auth_json("POST", "/api/pstn/contacts/delete", &tok_a, &format!(r#"{{"id":"{cid}"}}"#)))
        .await;
    assert!(del_c.status == 200 || del_c.status == 204);
    let del_p = env
        .app
        .handle_request(&req_auth_json("POST", "/api/pstn/personas/delete", &tok_a, &format!(r#"{{"id":"{pid}"}}"#)))
        .await;
    assert!(del_p.status == 200 || del_p.status == 204);

    // 4. Non-existent call by thread returns 404
    let missing = env
        .app
        .handle_request(&req_auth("GET", "/api/pstn/calls/by-thread/00000000-0000-0000-0000-000000000000", &tok_a))
        .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL (isolated PG + Redis)"]
async fn b6_console_rbac_sec02_mail_announcements_analytics_and_app_updates() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (admin_tok, _, _) = env
        .create_user_and_login(
            &format!("adm_con_{sfx}"),
            &format!("adm_con_{sfx}@local.test"),
            "AdminCon#2026",
            Role::Admin,
        )
        .await;
    let (member_tok, _, _) = env
        .create_user_and_login(
            &format!("mem_con_{sfx}"),
            &format!("mem_con_{sfx}@local.test"),
            "MemCon#2026",
            Role::User,
        )
        .await;

    // 1. Non-admin blocked with 403 on admin endpoints
    for path in ["/api/admin/users", "/api/admin/roles", "/api/console/analytics/overview?days=7"] {
        let r = env.app.handle_request(&req_auth("GET", path, &member_tok)).await;
        assert_eq!(r.status, 403, "member must get 403 on {path}, got {} {}", r.status, r.body);
    }

    // 2. Admin lists users with X-Client-Pubkey -> password SEC-02 decrypts cleanly
    let (priv_key, pubkey_b64) = generate_test_rsa_keypair();
    let users_resp = env
        .app
        .handle_request(
            &req_auth("GET", "/api/admin/users", &admin_tok)
                .with_header("X-Client-Pubkey", &pubkey_b64),
        )
        .await;
    assert_eq!(users_resp.status, 200, "list users failed: {}", users_resp.body);
    let users = parse_body(&users_resp);
    let member_row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == format!("mem_con_{sfx}"))
        .expect("member must appear in admin user list");
    let sealed_pw = member_row["password"].as_str().expect("sealed password");
    assert_eq!(decrypt_sec02(&priv_key, sealed_pw), "MemCon#2026");

    // 3. Mail account create + SEC-02 decryption + delete
    let mail_create = env
        .app
        .handle_request(
            &req_auth_json(
                "POST",
                "/api/admin/mail-accounts",
                &admin_tok,
                &format!(
                    r#"{{"name":"TestSMTP_{sfx}","smtp_host":"mail.local.test","smtp_port":465,"use_tls":true,"username":"bot@local.test","password":"SmtpSecret#{sfx}","from_email":"bot@local.test","enabled":true,"priority":10}}"#
                ),
            )
            .with_header("X-Client-Pubkey", &pubkey_b64),
        )
        .await;
    assert!(mail_create.status == 200 || mail_create.status == 201, "create mail failed: {} {}", mail_create.status, mail_create.body);
    let mail_json = parse_body(&mail_create);
    let mail_id = mail_json["id"].as_str().expect("mail id").to_string();
    let sealed_smtp = mail_json["password"].as_str().expect("sealed smtp password");
    assert_eq!(decrypt_sec02(&priv_key, sealed_smtp), format!("SmtpSecret#{sfx}"));

    let mail_del = env
        .app
        .handle_request(&req_auth("DELETE", &format!("/api/admin/mail-accounts/{mail_id}"), &admin_tok))
        .await;
    assert!(mail_del.status == 200 || mail_del.status == 204);

    // 4. Announcement create -> visible in public /api/announcements -> delete
    let ann_create = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/admin/announcements",
            &admin_tok,
            &format!(r#"{{"title":"公告_{sfx}","content":"系统正常运行","level":"info","published":true}}"#),
        ))
        .await;
    assert!(ann_create.status == 200 || ann_create.status == 201, "create ann failed: {} {}", ann_create.status, ann_create.body);
    let ann_id = parse_body(&ann_create)["id"].as_str().expect("ann id").to_string();

    let pub_anns = parse_body(&env.app.handle_request(&HttpRequest::new("GET", "/api/announcements")).await);
    assert!(
        pub_anns.as_array().unwrap().iter().any(|a| a["id"] == ann_id),
        "published announcement must be visible on /api/announcements"
    );
    let ann_del = env
        .app
        .handle_request(&req_auth("DELETE", &format!("/api/admin/announcements/{ann_id}"), &admin_tok))
        .await;
    assert!(ann_del.status == 200 || ann_del.status == 204);

    // 5. Analytics overview returns non-zero user totals from real PG
    let analytics = env
        .app
        .handle_request(&req_auth("GET", "/api/console/analytics/overview?days=7&force_refresh=true", &admin_tok))
        .await;
    assert_eq!(analytics.status, 200, "analytics failed: {}", analytics.body);
    let a_json = parse_body(&analytics);
    assert!(a_json["totals"]["total_users"].as_i64().unwrap_or(0) >= 2);

    // 6. App updates webhook rejects bad secret (401), accepts valid secret (201), and GET latest returns it
    let gh_host = format!("github{}", ".com");
    let release_body = format!(
        r#"{{"version":"0.9.{sfx}","version_code":999001,"download_url":"https://{gh_host}/WDG411/universal-agent/releases/download/android-dev/app.apk","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","release_notes":"TDD发版验证","mandatory":false}}"#
    );
    let bad_wh = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/updates/android/webhook")
                .with_header("X-Webhook-Secret", "wrong-secret")
                .with_body(&release_body),
        )
        .await;
    assert_eq!(bad_wh.status, 401, "invalid webhook secret must be rejected");

    let good_wh = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/updates/android/webhook")
                .with_header("X-Webhook-Secret", "test-android-webhook-secret-2026")
                .with_body(&release_body),
        )
        .await;
    assert_eq!(good_wh.status, 201, "valid webhook failed: {} {}", good_wh.status, good_wh.body);

    let latest = env
        .app
        .handle_request(&req_auth("GET", "/api/updates/android/latest?current_version_code=1", &member_tok))
        .await;
    assert_eq!(latest.status, 200, "latest release failed: {}", latest.body);
    let latest_json = parse_body(&latest);
    assert_eq!(latest_json["version_code"], 999001);
}
