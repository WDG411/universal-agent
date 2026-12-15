//! Public/admin announcements, admin settings, mail account pool, and Android release handlers.

use super::{mail_account_dto_json, pg_announcement_dto_json, require_admin};
use crate::console::ConsoleError;
use crate::crypto::unix_now_secs;
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::{
    console_pg::{self, CreateMailAccountInput},
    updates_pg::{self, UpsertReleaseInput},
};

impl GatewayApp {
    // ========================================================================
    // 07-Console: Published-Only Public Announcements, Admin CRUD, Settings, Mail Pool
    // ========================================================================

    pub(crate) async fn handle_list_public_announcements(&self) -> HttpResponse {
        if let Some(ref pg) = self.pg {
            match console_pg::list_published_announcements(pg).await {
                Ok(list) => {
                    let rows: Vec<String> = list.iter().map(pg_announcement_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            let anns: Vec<String> = self
                .console
                .list_announcements(true)
                .iter()
                .map(Self::announcement_dto_json)
                .collect();
            HttpResponse::json(200, format!("[{}]", anns.join(",")))
        }
    }

    pub(crate) async fn handle_admin_list_announcements(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::list_all_announcements(pg).await {
                Ok(list) => {
                    let rows: Vec<String> = list.iter().map(pg_announcement_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            let anns: Vec<String> = self
                .console
                .list_announcements(false)
                .iter()
                .map(Self::announcement_dto_json)
                .collect();
            HttpResponse::json(200, format!("[{}]", anns.join(",")))
        }
    }

    pub(crate) async fn handle_admin_create_announcement_pg(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let title = json.get_str("title").unwrap_or("");
        let body = json
            .get_str("content")
            .or_else(|| json.get_str("body"))
            .unwrap_or("");
        let level_raw = json.get_str("level").unwrap_or("info");
        let level = if level_raw == "maintenance" {
            "important"
        } else {
            level_raw
        };
        let published = json
            .get_bool("published")
            .or_else(|| json.get_bool("pinned"))
            .unwrap_or(false);

        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            match console_pg::create_announcement(pg, title, body, level, published, actor_uid).await {
                Ok(a) => HttpResponse::json(201, pg_announcement_dto_json(&a)),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e),
            }
        } else {
            match self
                .console
                .admin_create_announcement(&principal, title, body, published)
                .await
            {
                Ok(a) => HttpResponse::json(201, Self::announcement_dto_json(&a)),
                Err(ConsoleError::Forbidden) => {
                    HttpResponse::error(403, "FORBIDDEN", "admin role required")
                }
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e.to_string()),
            }
        }
    }

    pub(crate) async fn handle_admin_update_announcement_pg(
        &self,
        req: &HttpRequest,
        ann_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let published = json.get_bool("published");
        if let Some(ref pg) = self.pg {
            let existing = match console_pg::list_all_announcements(pg).await {
                Ok(list) => list.into_iter().find(|a| a.id == ann_id),
                Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
            };
            let existing = match existing {
                Some(a) => a,
                None => return HttpResponse::error(404, "NOT_FOUND", "announcement not found"),
            };
            let title = json.get_str("title").unwrap_or(&existing.title);
            let content = json
                .get_str("content")
                .or_else(|| json.get_str("body"))
                .unwrap_or(&existing.content);
            let level = match json.get_str("level") {
                Some("maintenance") => "important",
                Some(l) => l,
                None => existing.level.as_str(),
            };
            let next_published = published.unwrap_or(existing.published);
            match console_pg::update_announcement(
                pg,
                ann_id,
                title,
                content,
                level,
                next_published,
            ).await {
                Ok(a) => HttpResponse::json(200, pg_announcement_dto_json(&a)),
                Err(e) if e.contains("not found") => HttpResponse::error(404, "NOT_FOUND", &e),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e),
            }
        } else {
            match self.console.admin_set_announcement_active(
                &principal,
                ann_id,
                published.unwrap_or(true),
            ) {
                Ok(a) => HttpResponse::json(200, Self::announcement_dto_json(&a)),
                Err(ConsoleError::Forbidden) => {
                    HttpResponse::error(403, "FORBIDDEN", "admin role required")
                }
                Err(ConsoleError::NotFound(m)) => HttpResponse::error(404, "NOT_FOUND", &m),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e.to_string()),
            }
        }
    }

    pub(crate) async fn handle_admin_delete_announcement_pg(
        &self,
        req: &HttpRequest,
        ann_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::delete_announcement(pg, ann_id).await {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "announcement not found"),
                Err(e) => HttpResponse::error(400, "DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "announcement not found")
        }
    }

    pub(crate) async fn handle_admin_get_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            let enabled = console_pg::is_registration_enabled(pg).await.unwrap_or(true);
            let updated_iso = console_pg::get_setting(pg, "registration_enabled")
                .await
                .ok()
                .flatten()
                .filter(|s| s.updated_at > 0)
                .map(|s| format_unix_iso(s.updated_at));
            HttpResponse::json(
                200,
                format!(
                    r#"{{"registration_enabled":{},"updated_at":{}}}"#,
                    enabled,
                    json_opt_string(updated_iso.as_deref()),
                ),
            )
        } else {
            HttpResponse::json(
                200,
                r#"{"registration_enabled":true,"updated_at":null}"#.to_string(),
            )
        }
    }

    pub(crate) async fn handle_admin_patch_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let enabled = match json.get_bool("registration_enabled") {
            Some(v) => v,
            None => {
                return HttpResponse::error(
                    400,
                    "INVALID_SETTINGS",
                    "registration_enabled boolean is required",
                );
            }
        };
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            let val_json = if enabled { "true" } else { "false" };
            match console_pg::upsert_setting(pg, "registration_enabled", val_json, actor_uid).await {
                Ok(rec) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"registration_enabled":{},"updated_at":{}}}"#,
                        enabled,
                        json_string(&format_unix_iso(rec.updated_at)),
                    ),
                ),
                Err(e) => HttpResponse::error(400, "SETTINGS_UPDATE_FAILED", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"registration_enabled":{},"updated_at":null}}"#,
                    enabled
                ),
            )
        }
    }

    pub(crate) async fn handle_admin_create_mail_account(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let input = CreateMailAccountInput {
            name: json.get_str("name").unwrap_or("").to_string(),
            smtp_host: json.get_str("smtp_host").unwrap_or("").to_string(),
            smtp_port: json.get_u64("smtp_port").unwrap_or(465) as i32,
            use_tls: json.get_bool("use_tls").unwrap_or(true),
            username: json.get_str("username").unwrap_or("").to_string(),
            raw_password: json.get_str("password").unwrap_or("").to_string(),
            from_email: json.get_str("from_email").unwrap_or("").to_string(),
            from_name: json.get_str("from_name").unwrap_or("Universal Agent").to_string(),
            enabled: json.get_bool("enabled").unwrap_or(true),
            priority: json.get_u64("priority").unwrap_or(100) as i32,
        };
        if let Some(ref pg) = self.pg {
            match console_pg::create_mail_account(pg, self.auth.cipher().as_ref(), &input).await {
                Ok(rec) => HttpResponse::json(201, mail_account_dto_json(&rec)),
                Err(e) => HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", &e),
            }
        } else {
            HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required for mail accounts")
        }
    }

    pub(crate) async fn handle_admin_delete_mail_account(
        &self,
        req: &HttpRequest,
        acc_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::delete_mail_account(pg, acc_id).await {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
                Err(e) => HttpResponse::error(400, "DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "mail account not found")
        }
    }

    // ========================================================================
    // 08-App-Updates: HMAC-SHA256 / Secret + GitHub/Gitee Allowlist + PG Persistence
    // ========================================================================

    pub(crate) async fn handle_android_webhook_real(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };

        let webhook_secret = self
            .config
            .android_webhook_secret
            .as_deref()
            .unwrap_or("");
        let sig_hdr = req.header("x-webhook-signature-256");
        let ts_hdr = req.header("x-webhook-timestamp");
        if let (Some(sig), Some(ts)) = (sig_hdr, ts_hdr) {
            if let Err(e) = updates_pg::verify_webhook_signature(
                webhook_secret,
                ts,
                sig,
                req.body.as_bytes(),
                unix_now_secs(),
            ) {
                return HttpResponse::error(401, "INVALID_WEBHOOK_SECRET", &e);
            }
        } else {
            let provided = req.header("x-webhook-secret").unwrap_or("");
            if webhook_secret.is_empty()
                || !crate::crypto::constant_time_eq(
                    webhook_secret.as_bytes(),
                    provided.as_bytes(),
                )
            {
                return HttpResponse::error(
                    401,
                    "INVALID_WEBHOOK_SECRET",
                    "unauthorized webhook secret",
                );
            }
        }

        let version = json.get_str("version").unwrap_or("");
        let version_code = json.get_u64("version_code").unwrap_or(0);
        let download_url = json.get_str("download_url").unwrap_or("");
        let sha256 = json.get_str("sha256").unwrap_or("");
        let release_notes = json.get_str("release_notes").unwrap_or("");
        let mandatory = json.get_bool("mandatory").unwrap_or(false);

        if let Err(e) = updates_pg::validate_release_download_url(download_url) {
            return HttpResponse::error(400, "UNTRUSTED_DOWNLOAD_URL", &e);
        }

        if let Some(ref pg) = self.pg {
            let input = UpsertReleaseInput {
                platform: "android".to_string(),
                version: version.to_string(),
                version_code: version_code as i32,
                download_url: download_url.to_string(),
                sha256: sha256.to_string(),
                release_notes: release_notes.to_string(),
                mandatory,
            };
            match updates_pg::upsert_release(pg, &input).await {
                Ok(rel) => {
                    let payload = format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"mandatory":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_opt_string(rel.sha256.as_deref()),
                        rel.mandatory,
                    );
                    let _ = self.streams.publish(
                        crate::streams::EventStreamHub::STREAM_SYSTEM_UPDATES,
                        crate::streams::EventKind::AndroidRelease,
                        payload.clone(),
                    ).await;
                    HttpResponse::json(201, payload)
                }
                Err(e) => HttpResponse::error(400, "WEBHOOK_ERROR", &e),
            }
        } else {
            // Fallback to in-memory UpdateService for offline tests
            match self.updates.ingest_android_webhook(
                Some(webhook_secret),
                version,
                version_code,
                download_url,
                sha256,
                release_notes,
            ).await {
                Ok(rel) => HttpResponse::json(
                    201,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"mandatory":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_string(&rel.sha256),
                        mandatory,
                    ),
                ),
                Err(e) => HttpResponse::error(400, "WEBHOOK_ERROR", &e.to_string()),
            }
        }
    }

    pub(crate) async fn handle_android_latest_real(&self, req: &HttpRequest) -> HttpResponse {
        let current_vc = req
            .path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&')
                    .find_map(|kv| kv.strip_prefix("current_version_code="))
            })
            .and_then(|v| v.parse::<i32>().ok());

        if let Some(ref pg) = self.pg {
            if let Some(vc) = current_vc {
                return match updates_pg::check_update(pg, "android", vc).await {
                    Ok(res) => match res.latest {
                        Some(rel) => HttpResponse::json(
                            200,
                            format!(
                                r#"{{"update_available":{},"force_update":{},"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"mandatory":{},"published_at":{}}}"#,
                                res.update_available,
                                res.force_update,
                                json_string(&rel.version),
                                rel.version_code,
                                json_string(&rel.download_url),
                                json_opt_string(rel.sha256.as_deref()),
                                json_string(&rel.release_notes),
                                rel.mandatory,
                                rel.published_at,
                            ),
                        ),
                        None => HttpResponse::error(
                            404,
                            "NO_RELEASE",
                            "no android release published yet",
                        ),
                    },
                    Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
                };
            }
            match updates_pg::get_latest_release(pg, "android").await {
                Ok(Some(rel)) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"mandatory":{},"published_at":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_opt_string(rel.sha256.as_deref()),
                        json_string(&rel.release_notes),
                        rel.mandatory,
                        rel.published_at,
                    ),
                ),
                Ok(None) => {
                    HttpResponse::error(404, "NO_RELEASE", "no android release published yet")
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            match self.updates.latest_release() {
                Some(rel) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"published_at":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_string(&rel.sha256),
                        json_string(&rel.release_notes),
                        rel.published_at,
                    ),
                ),
                None => HttpResponse::error(404, "NO_RELEASE", "no android release published yet"),
            }
        }
    }
}
