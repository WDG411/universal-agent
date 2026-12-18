//! Console admin HTTP handlers for announcements and SMTP mail account pool.

use crate::crypto::{parse_client_pubkey_header, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::console_pg;

async fn send_smtp_test_email(
    host: &str,
    port: i32,
    use_tls: bool,
    username: &str,
    password: &str,
    from_email: &str,
    from_name: &str,
    to_email: &str,
) -> Result<(), String> {
    let port_u16 = u16::try_from(port).map_err(|_| format!("invalid SMTP port: {}", port))?;
    crate::infra::smtp::send_email(
        &crate::infra::smtp::SmtpConfig {
            host,
            port: port_u16,
            use_tls,
            username,
            password,
        },
        &crate::infra::smtp::SmtpMessage {
            from_name,
            from_email,
            to_email,
            subject: "Universal Agent SMTP Test",
            body: "This is a connectivity test email from Universal Agent console.",
        },
    ).await
}

impl GatewayApp {
    // ========================================================================
    // 05-Console Announcements, Mail Accounts & System Prompts
    // ========================================================================

    pub(crate) async fn handle_console_announcement_update_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let ann_id = json.get_str("id").unwrap_or("").trim();
        if ann_id.is_empty() {
            return HttpResponse::error(400, "INVALID_ANNOUNCEMENT", "id is required");
        }
        self.handle_admin_update_announcement_pg(req, ann_id).await
    }

    pub(crate) async fn handle_console_announcement_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let ann_id = json.get_str("id").unwrap_or("").trim();
        if ann_id.is_empty() {
            return HttpResponse::error(400, "INVALID_ANNOUNCEMENT", "id is required");
        }
        let resp = self.handle_admin_delete_announcement_pg(req, ann_id).await;
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    pub(crate) fn format_mail_account_json(&self, m: &console_pg::MailAccountRecord, pubkey_hdr: Option<&str>) -> String {
        let pubkey_opt = parse_client_pubkey_header(pubkey_hdr).ok().flatten();
        let sealed_pwd = if let Some(ref pk) = pubkey_opt {
            if let Ok(plain) = console_pg::decrypt_mail_account_password(self.auth.cipher().as_ref(), m) {
                wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain)
                    .ok()
                    .flatten()
            } else {
                None
            }
        } else {
            None
        };
        let last_used = m.last_used_at.map(format_unix_iso);
        format!(
            r#"{{"id":{},"name":{},"smtp_host":{},"smtp_port":{},"use_tls":{},"username":{},"password":{},"from_email":{},"from_name":{},"enabled":{},"priority":{},"last_used_at":{},"last_error":{},"created_at":{},"updated_at":{}}}"#,
            json_string(&m.id),
            json_string(&m.name),
            json_string(&m.smtp_host),
            m.smtp_port,
            m.use_tls,
            json_string(&m.username),
            json_opt_string(sealed_pwd.as_deref()),
            json_string(&m.from_email),
            json_string(&m.from_name),
            m.enabled,
            m.priority,
            json_opt_string(last_used.as_deref()),
            json_opt_string(m.last_error.as_deref()),
            json_string(&format_unix_iso(m.created_at)),
            json_string(&format_unix_iso(m.updated_at)),
        )
    }

    pub(crate) async fn handle_console_mail_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:mail:write").await {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let smtp_host = json.get_str("smtp_host").unwrap_or("").trim();
        let smtp_port = json.get_u64("smtp_port").unwrap_or(465) as i32;
        let use_tls = json.get_bool("use_tls").unwrap_or(true);
        let username = json.get_str("username").unwrap_or("").trim();
        let from_email = json.get_str("from_email").unwrap_or("").trim().to_ascii_lowercase();
        let from_name = json.get_str("from_name").unwrap_or("Universal Agent").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let priority = json.get_u64("priority").unwrap_or(100) as i32;
        let raw_pwd = json
            .get_str("password")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        if id.is_empty() || name.is_empty() || smtp_host.is_empty() || username.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "required mail fields missing");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let update_res = if let Some(pwd) = raw_pwd {
            let ver = self.auth.cipher().active_key_version();
            let enc = match self.auth.cipher().encrypt_reversible(ver, pwd.as_bytes()) {
                Ok(c) => c,
                Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e.to_string()),
            };
            let enc_bytes = enc.into_bytes();
            pg.query_params(
                "UPDATE system.mail_accounts \
                 SET name = $1, smtp_host = $2, smtp_port = $3, use_tls = $4, username = $5, \
                     from_email = $6, from_name = $7, enabled = $8, priority = $9, password_ciphertext = $10 \
                 WHERE id::text = $11 RETURNING id::text AS id",
                &[
                    &name,
                    &smtp_host,
                    &smtp_port,
                    &use_tls,
                    &username,
                    &from_email,
                    &from_name,
                    &enabled,
                    &priority,
                    &enc_bytes,
                    &id,
                ],
            ).await
        } else {
            pg.query_params(
                "UPDATE system.mail_accounts \
                 SET name = $1, smtp_host = $2, smtp_port = $3, use_tls = $4, username = $5, \
                     from_email = $6, from_name = $7, enabled = $8, priority = $9 \
                 WHERE id::text = $10 RETURNING id::text AS id",
                &[
                    &name,
                    &smtp_host,
                    &smtp_port,
                    &use_tls,
                    &username,
                    &from_email,
                    &from_name,
                    &enabled,
                    &priority,
                    &id,
                ],
            ).await
        };
        match update_res {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "NOT_FOUND", "mail account not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "MAIL_UPDATE_FAILED", &e),
        }
        match console_pg::list_mail_accounts(pg).await {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_console_mail_toggle(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:mail:write").await {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        if id.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        match pg.query_params(
            "UPDATE system.mail_accounts SET enabled = $1 WHERE id::text = $2 RETURNING id::text AS id",
            &[&enabled, &id],
        ).await {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "NOT_FOUND", "mail account not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "MAIL_TOGGLE_FAILED", &e),
        }
        match console_pg::list_mail_accounts(pg).await {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_console_mail_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        if id.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "id is required");
        }
        let resp = self.handle_admin_delete_mail_account(req, id).await;
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    pub(crate) async fn handle_console_mail_test(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:mail:write").await {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let to_email = json.get_str("to_email").unwrap_or("").trim();
        if id.is_empty() || !to_email.contains('@') {
            return HttpResponse::error(400, "INVALID_REQUEST", "id and valid to_email are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let acc = match console_pg::list_mail_accounts(pg).await {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => m,
                None => return HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let password = match console_pg::decrypt_mail_account_password(self.auth.cipher().as_ref(), &acc) {
            Ok(p) => p,
            Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e),
        };
        let send_res = send_smtp_test_email(
            &acc.smtp_host,
            acc.smtp_port,
            acc.use_tls,
            &acc.username,
            &password,
            &acc.from_email,
            &acc.from_name,
            to_email,
        ).await;
        match send_res {
            Ok(()) => {
                let _ = pg.execute_params(
                    "UPDATE system.mail_accounts SET last_used_at = NOW(), last_error = NULL WHERE id::text = $1",
                    &[&id],
                ).await;
            }
            Err(ref err) => {
                let _ = pg.execute_params(
                    "UPDATE system.mail_accounts SET last_error = $1 WHERE id::text = $2",
                    &[&err, &id],
                ).await;
                return HttpResponse::error(502, "MAIL_TEST_FAILED", err);
            }
        }
        match console_pg::list_mail_accounts(pg).await {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_console_list_mail_accounts_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:mail:read").await {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::list_mail_accounts(pg).await {
                Ok(list) => {
                    let pubkey = req.header("x-client-pubkey");
                    let rows: Vec<String> = list
                        .iter()
                        .map(|m| self.format_mail_account_json(m, pubkey))
                        .collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(200, "[]".to_string())
        }
    }

}
