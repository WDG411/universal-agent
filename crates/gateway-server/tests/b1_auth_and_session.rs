//! B1 接缝：认证、注册验证码、登录/资料/改密、Refresh Token 单次轮换与重放后会话/令牌族联动吊销、
//! 登出失效与注册开关阻断（unwind-safe guard 保护）。

mod common;

use common::{
    extract_refresh_cookie, parse_body, req_auth, req_auth_json, unique_suffix,
    with_api_switch_disabled, TestEnv,
};
use gateway_server::auth::Role;
use gateway_server::http::HttpRequest;

#[tokio::test]
async fn health_endpoint_returns_200_ok() {
    let env = TestEnv::new().await;
    let resp = env.app.handle_request(&HttpRequest::new("GET", "/health")).await;
    assert_eq!(resp.status, 200);
    let body = parse_body(&resp);
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn auth_full_lifecycle_login_profile_password_refresh_rotation_and_logout() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let username = format!("u_auth_{sfx}");
    let email = format!("u_auth_{sfx}@local.test");

    // 1. Seed email verification code in test Redis and register via HTTP
    env.app
        .redis_cache
        .set_email_code(&email, "246810", 60, 300)
        .await
        .expect("seed email code");

    let reg_req = HttpRequest::new("POST", "/api/auth/register")
        .with_header("Content-Type", "application/json")
        .with_body(&format!(
            r#"{{"username":"{username}","display_name":"初始昵称","email":"{email}","password":"InitPass#2026","verification_code":"246810"}}"#
        ));
    let reg_resp = env.app.handle_request(&reg_req).await;
    assert!(
        reg_resp.status == 200 || reg_resp.status == 201,
        "register failed: {} {}",
        reg_resp.status,
        reg_resp.body
    );
    let reg_json = parse_body(&reg_resp);
    let token1 = reg_json["access_token"].as_str().unwrap_or("").to_string();
    assert!(!token1.is_empty(), "register must issue access_token");
    let refresh1 = extract_refresh_cookie(&reg_resp).expect("register must set agent_refresh cookie");

    // 2. GET /api/auth/me returns registered user
    let me_resp = env.app.handle_request(&req_auth("GET", "/api/auth/me", &token1)).await;
    assert_eq!(me_resp.status, 200, "me failed: {}", me_resp.body);
    let me_json = parse_body(&me_resp);
    assert_eq!(me_json["username"], username);

    // 3. PATCH /api/auth/me updates display_name (persisted as username in identity.users)
    let renamed = format!("u_renamed_{sfx}");
    let patch_resp = env
        .app
        .handle_request(&req_auth_json(
            "PATCH",
            "/api/auth/me",
            &token1,
            &format!(r#"{{"display_name":"{renamed}"}}"#),
        ))
        .await;
    assert_eq!(patch_resp.status, 200, "patch me failed: {}", patch_resp.body);
    let patch_json = parse_body(&patch_resp);
    assert_eq!(patch_json["display_name"], renamed);
    assert_eq!(patch_json["username"], renamed);

    // 4. POST /api/auth/change-password -> revokes prior sessions, old password rejected, new password succeeds
    let chg_resp = env
        .app
        .handle_request(&req_auth_json(
            "POST",
            "/api/auth/change-password",
            &token1,
            r#"{"old_password":"InitPass#2026","new_password":"NewPass#2027"}"#,
        ))
        .await;
    assert_eq!(chg_resp.status, 200, "change-password failed: {}", chg_resp.body);

    let revoked_old_tok = env.app.handle_request(&req_auth("GET", "/api/auth/me", &token1)).await;
    assert_eq!(revoked_old_tok.status, 401, "old JWT must be revoked after password change");

    let bad_login = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/login").with_body(&format!(
                r#"{{"username":"{renamed}","password":"InitPass#2026"}}"#
            )),
        )
        .await;
    assert_eq!(bad_login.status, 401, "old password must be rejected");

    let good_login = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/login").with_body(&format!(
                r#"{{"username":"{renamed}","password":"NewPass#2027"}}"#
            )),
        )
        .await;
    assert_eq!(good_login.status, 200, "new password login failed: {}", good_login.body);
    let fresh_refresh =
        extract_refresh_cookie(&good_login).expect("login must set fresh agent_refresh cookie");

    // 5. Refresh token rotation & replay detection:
    //    replaying spent refresh token MUST return 401 AND revoke the entire session & token family!
    let ref_req1 = HttpRequest::new("POST", "/api/auth/refresh")
        .with_header("Cookie", &format!("agent_refresh={fresh_refresh}"));
    let ref_resp1 = env.app.handle_request(&ref_req1).await;
    assert_eq!(ref_resp1.status, 200, "first refresh failed: {}", ref_resp1.body);
    let ref_json1 = parse_body(&ref_resp1);
    let token2 = ref_json1["access_token"]
        .as_str()
        .expect("rotated access_token")
        .to_string();
    let refresh2 = extract_refresh_cookie(&ref_resp1).expect("rotated agent_refresh cookie");
    assert_ne!(fresh_refresh, refresh2, "refresh token must rotate");
    assert_ne!(refresh1, refresh2);

    // Replay spent token -> 401
    let replay_resp = env.app.handle_request(&ref_req1).await;
    assert_eq!(
        replay_resp.status, 401,
        "replaying spent refresh token must return 401, got {} {}",
        replay_resp.status, replay_resp.body
    );

    // Verify token family & session revocation after replay:
    // both the rotated access token (token2) and rotated refresh token (refresh2) must now be rejected.
    let token2_after_replay = env
        .app
        .handle_request(&req_auth("GET", "/api/auth/me", &token2))
        .await;
    assert_eq!(
        token2_after_replay.status, 401,
        "rotated access token must be revoked after refresh replay"
    );
    let refresh2_after_replay = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/refresh")
                .with_header("Cookie", &format!("agent_refresh={refresh2}")),
        )
        .await;
    assert_eq!(
        refresh2_after_replay.status, 401,
        "rotated refresh token family must be revoked after replay"
    );

    // 6. Fresh login + explicit logout revokes session immediately
    let login3 = env
        .app
        .handle_request(
            &HttpRequest::new("POST", "/api/auth/login").with_body(&format!(
                r#"{{"username":"{renamed}","password":"NewPass#2027"}}"#
            )),
        )
        .await;
    assert_eq!(login3.status, 200);
    let token3 = parse_body(&login3)["access_token"]
        .as_str()
        .expect("token3")
        .to_string();
    let refresh3 = extract_refresh_cookie(&login3).expect("refresh3");

    let logout_req = req_auth("POST", "/api/auth/logout", &token3)
        .with_header("Cookie", &format!("agent_refresh={refresh3}"));
    let logout_resp = env.app.handle_request(&logout_req).await;
    assert!(
        logout_resp.status == 200 || logout_resp.status == 204,
        "logout failed: {} {}",
        logout_resp.status,
        logout_resp.body
    );

    let after_logout_me = env.app.handle_request(&req_auth("GET", "/api/auth/me", &token3)).await;
    assert_eq!(
        after_logout_me.status, 401,
        "revoked JWT must be rejected after logout"
    );
}

#[tokio::test]
async fn admin_disabling_auth_register_blocks_new_registration_with_403() {
    let env = TestEnv::new().await;
    let sfx = unique_suffix();
    let (admin_tok, _, _) = env
        .create_user_and_login(
            &format!("adm_reg_{sfx}"),
            &format!("adm_reg_{sfx}@local.test"),
            "AdminPass#2026",
            Role::Admin,
        )
        .await;

    with_api_switch_disabled(&env, &admin_tok, "auth_register", || async {
        let blocked = env
            .app
            .handle_request(&HttpRequest::new("POST", "/api/auth/register").with_body(&format!(
                r#"{{"username":"blocked_{sfx}","email":"blocked_{sfx}@local.test","password":"Pass#2026","verification_code":"000000"}}"#
            )))
            .await;
        assert_eq!(
            blocked.status, 403,
            "expected 403 when auth_register disabled: {}",
            blocked.body
        );
    })
    .await;
}
