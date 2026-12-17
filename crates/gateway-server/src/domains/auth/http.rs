//! Authentication & session handlers for [`GatewayApp`].

use crate::auth::{AuthError, Role};
use crate::http::{format_unix_iso, json_user_id, send_smtp_verification_email, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};

impl GatewayApp {
    pub(crate) async fn handle_send_code(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let email = json.get_str("email").unwrap_or("");
        let email_norm = email.trim().to_ascii_lowercase();
        if !email_norm.is_empty() {
            if let Err(wait_secs) =
                self.redis_cache
                    .check_rate_limit(&format!("send_code:{}", email_norm), 10, 3600)
                    .await
            {
                return HttpResponse::error(
                    429,
                    "RATE_LIMITED",
                    &format!("验证码发送过于频繁，请 {} 秒后再试", wait_secs),
                );
            }
        }
        let code = match self.auth.issue_email_code(email).await {
            Ok(c) => c,
            Err(AuthError::RateLimited(secs)) => {
                return HttpResponse::error(
                    429,
                    "RATE_LIMITED",
                    &format!("请等待 {} 秒后再重新获取验证码", secs),
                );
            }
            Err(e) => return HttpResponse::error(400, "INVALID_EMAIL", &e.to_string()),
        };
        // When Redis is enabled (`self.redis_pool.is_some()`), `self.auth.issue_email_code`
        // already persisted both cooldown and code strictly in Redis (no in-memory bypass).
        // Prefer async RabbitMQ Outbox mail dispatch when broker + outbox are active;
        // fall back to synchronous SMTP otherwise.
        if let (Some(ref outbox), Some(_)) = (self.outbox.as_ref(), self.config.rabbitmq_url.as_ref()) {
            let event_key = format!("mail:{}:{}", email_norm, crate::crypto::unix_now_secs());
            let payload = crate::infra::rabbitmq_worker::MailSendPayload {
                event_key: event_key.clone(),
                email: email.trim().to_string(),
                code: code.clone(),
            };
            if let Ok(json_str) = serde_json::to_string(&payload) {
                if outbox
                    .enqueue_event(
                        &event_key,
                        crate::infra::rabbitmq_worker::QUEUE_MAIL_SEND,
                        &json_str,
                    )
                    .await
                    .is_ok()
                {
                    return HttpResponse::json(
                        200,
                        r#"{"ok":true,"cooldown_seconds":60,"sent":true,"queued":true,"expires_in":600}"#
                            .to_string(),
                    );
                }
            }
        }
        if let Err(err) = send_smtp_verification_email(&self.config, email.trim(), &code).await {
            return HttpResponse::error(502, "MAIL_SEND_FAILED", &err);
        }
        HttpResponse::json(
            200,
            r#"{"ok":true,"cooldown_seconds":60,"sent":true,"expires_in":600}"#.to_string(),
        )
    }

    pub(crate) async fn handle_register(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let username = json.get_str("username").unwrap_or("");
        let email = json.get_str("email").unwrap_or("");
        let password = json.get_str("password").unwrap_or("");
        let verification_code = json
            .get_str("verification_code")
            .or_else(|| json.get_str("email_code"))
            .or_else(|| json.get_str("code"));
        if let Some(ref pg) = self.pg {
            if !crate::modules::console_pg::is_registration_enabled(pg).await.unwrap_or(false) {
                return HttpResponse::error(
                    403,
                    "REGISTRATION_DISABLED",
                    "public registration is currently disabled",
                );
            }
        }
        let role = crate::modules::auth_pg::enforce_public_register_role();

        let smtp_enabled = self
            .config
            .smtp_host
            .as_deref()
            .map(|h| !h.trim().is_empty())
            .unwrap_or(false);
        if smtp_enabled || verification_code.is_some() {
            let code_str = verification_code.unwrap_or("");
            if self.redis_pool.is_some() {
                if let Err(e) = self.auth.verify_email_code(email, code_str).await {
                    return HttpResponse::error(400, "INVALID_VERIFICATION_CODE", &e.to_string());
                }
            } else {
                let redis_verified = matches!(
                    self.redis_cache.verify_email_code(email, code_str).await,
                    Ok(true)
                );
                if !redis_verified {
                    if let Err(e) = self.auth.verify_email_code(email, code_str).await {
                        return HttpResponse::error(400, "INVALID_VERIFICATION_CODE", &e.to_string());
                    }
                }
            }
        }

        match self.auth.register(username, email, password, role).await {
            Ok(u) => {
                let user_json = Self::user_dto_json(&u);
                if let Ok(resp) = self.auth.login(username, password).await {
                    let hdrs = self.issue_refresh_cookie_headers(req, &resp.user_id, &resp.session_id).await;
                    HttpResponse::json(
                        201,
                        format!(
                            r#"{{"id":{},"username":{},"email":{},"role":{},"password_key_version":{},"access_token":{},"token_type":"Bearer","expires_in":{},"session_id":{},"user_id":{},"expires_at":{},"user":{}}}"#,
                            json_string(&u.id),
                            json_string(&u.username),
                            json_string(&u.email),
                            json_string(u.role.as_str()),
                            u.password_key_version,
                            json_string(&resp.access_token),
                            self.config.jwt_ttl_secs,
                            json_string(&resp.session_id),
                            json_string(&resp.user_id),
                            resp.expires_at,
                            user_json
                        ),
                    )
                    .with_headers(hdrs)
                } else {
                    HttpResponse::json(
                        201,
                        format!(
                            r#"{{"id":{},"username":{},"email":{},"role":{},"password_key_version":{},"user":{}}}"#,
                            json_string(&u.id),
                            json_string(&u.username),
                            json_string(&u.email),
                            json_string(u.role.as_str()),
                            u.password_key_version,
                            user_json
                        ),
                    )
                }
            }
            Err(AuthError::UserAlreadyExists(m)) => HttpResponse::error(409, "USER_EXISTS", &m),
            Err(e) => HttpResponse::error(400, "REGISTER_FAILED", &e.to_string()),
        }
    }

    pub(crate) fn refresh_cookie_ttl_secs() -> u64 {
        30 * 24 * 3600
    }

    pub(crate) fn format_refresh_set_cookie(raw_token: &str, max_age: u64) -> String {
        format!(
            "agent_refresh={}; Path=/api/auth; Max-Age={}; HttpOnly; Secure; SameSite=Strict",
            raw_token, max_age
        )
    }

    pub(crate) fn clear_refresh_cookie_headers() -> Vec<(String, String)> {
        vec![
            (
                "Set-Cookie".to_string(),
                "agent_refresh=; Path=/api/auth; Max-Age=0; HttpOnly; Secure; SameSite=Strict"
                    .to_string(),
            ),
            ("Cache-Control".to_string(), "no-store".to_string()),
        ]
    }

    pub(crate) async fn issue_refresh_cookie_headers(
        &self,
        req: &HttpRequest,
        user_id: &str,
        fallback_session_id: &str,
    ) -> Vec<(String, String)> {
        let ttl = Self::refresh_cookie_ttl_secs();
        let raw_token = self.auth.generate_refresh_token();
        let token_hash = crate::modules::auth_pg::hash_refresh_token(&raw_token);
        if let Some(ref pg) = self.pg {
            let store = crate::modules::auth_pg::PgRefreshSessionStore::new(pg.clone());
            let ua = req.header("user-agent");
            let ip = req
                .header("x-forwarded-for")
                .and_then(|s| s.split(',').next())
                .map(|s| s.trim());
            let _ = store.create_session(user_id, &token_hash, ttl, ua, ip).await;
        } else {
            self.auth
                .create_redis_refresh_session(user_id, fallback_session_id, &token_hash, ttl)
                .await;
        }
        vec![
            (
                "Set-Cookie".to_string(),
                Self::format_refresh_set_cookie(&raw_token, ttl),
            ),
            ("Cache-Control".to_string(), "no-store".to_string()),
        ]
    }

    pub(crate) fn user_dto_json(u: &crate::auth::UserRecord) -> String {
        let (role_str, roles_arr, perms_arr) = match u.role {
            Role::Admin => {
                let perms: Vec<String> = crate::http_aligned::ALL_ADMIN_PERMISSIONS
                    .iter()
                    .map(|(code, _, _)| json_string(code))
                    .collect();
                ("admin", r#"["admin"]"#, format!("[{}]", perms.join(",")))
            }
            Role::User => ("member", r#"["user"]"#, "[]".to_string()),
        };
        format!(
            r#"{{"id":{},"username":{},"display_name":{},"email":{},"role":{},"roles":{},"permissions":{},"is_active":{},"created_at":{}}}"#,
            json_user_id(&u.id),
            json_string(&u.username),
            json_string(&u.username),
            json_string(&u.email),
            json_string(role_str),
            roles_arr,
            perms_arr,
            u.is_active,
            json_string(&format_unix_iso(u.created_at))
        )
    }

    pub(crate) async fn handle_login(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let identifier = json
            .get_str("identifier")
            .or_else(|| json.get_str("username"))
            .or_else(|| json.get_str("email"))
            .unwrap_or("");
        let password = json.get_str("password").unwrap_or("");

        match self.auth.login(identifier, password).await {
            Ok(resp) => {
                let user_json = self
                    .auth
                    .user_store()
                    .find_by_id(&resp.user_id)
                    .await
                    .map(|u| Self::user_dto_json(&u))
                    .unwrap_or_else(|| {
                        format!(
                            r#"{{"id":{},"username":{},"display_name":{},"email":"","role":{},"is_active":true,"created_at":"0"}}"#,
                            json_user_id(&resp.user_id),
                            json_string(&resp.username),
                            json_string(&resp.username),
                            json_string(resp.role.as_str())
                        )
                    });
                let hdrs = self.issue_refresh_cookie_headers(req, &resp.user_id, &resp.session_id).await;
                HttpResponse::json(
                    200,
                    format!(
                        r#"{{"access_token":{},"token_type":"Bearer","expires_in":{},"session_id":{},"user_id":{},"username":{},"role":{},"expires_at":{},"user":{}}}"#,
                        json_string(&resp.access_token),
                        self.config.jwt_ttl_secs,
                        json_string(&resp.session_id),
                        json_string(&resp.user_id),
                        json_string(&resp.username),
                        json_string(resp.role.as_str()),
                        resp.expires_at,
                        user_json
                    ),
                )
                .with_headers(hdrs)
            }
            Err(AuthError::InvalidCredentials) => {
                HttpResponse::error(401, "INVALID_CREDENTIALS", "invalid credentials")
            }
            Err(AuthError::RateLimited(secs)) => HttpResponse::error(
                429,
                "RATE_LIMITED",
                &format!("登录失败次数过多，请等待 {} 秒后再试", secs),
            ),
            Err(e) => HttpResponse::error(403, "LOGIN_DENIED", &e.to_string()),
        }
    }

    pub(crate) async fn handle_me(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        match self.auth.user_store().find_by_id(&principal.user_id).await {
            Some(u) => HttpResponse::json(200, Self::user_dto_json(&u)),
            None => HttpResponse::error(404, "USER_NOT_FOUND", "user not found"),
        }
    }



    pub(crate) async fn handle_logout(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        self.auth.logout(&principal.session_id).await;
        if let Some(raw_rt) = req.extract_cookie("agent_refresh") {
            let hash = crate::modules::auth_pg::hash_refresh_token(&raw_rt);
            if let Some(ref pg) = self.pg {
                let store = crate::modules::auth_pg::PgRefreshSessionStore::new(pg.clone());
                if let Ok(rows) = pg.query_params(
                    "SELECT rt.session_id::text AS session_id \
                     FROM identity.refresh_tokens rt \
                     WHERE rt.token_hash = decode($1, 'hex') \
                     LIMIT 1",
                    &[&hash],
                ).await {
                    if let Some(r) = rows.first() {
                        let sid = r.get_str("session_id");
                        if !sid.is_empty() {
                            let _ = store.revoke_session(&sid).await;
                        }
                    }
                }
            } else {
                self.auth.revoke_redis_refresh_token(&hash).await;
            }
        }
        HttpResponse::json(200, r#"{"revoked":true,"ok":true}"#.to_string())
            .with_headers(Self::clear_refresh_cookie_headers())
    }

}
