//! HTTP request/response types, `deploy-contract.md` health & readiness probes,
//! control-plane route dispatcher, and zero-dependency HTTP/1.1 server runner.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::auth::{AuthError, AuthPrincipal, AuthService, Role};
use crate::config::GatewayConfig;
use crate::console::{ConsoleError, ConsoleService};
use crate::conversations::{ComplianceStatus, ConversationError, ConversationService};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::crypto::{parse_client_pubkey_header, wrap_optional_secret};
use crate::infra::ssrf::{normalize_provider_base_url, validate_outbound_url};
use crate::models::ModelService;
use crate::modules::llm_stream::{
    stream_chat_completion_incremental, LlmStreamEvent, StreamChatMessage, StreamChatRequest,
};
use crate::modules::models_ext::{self, ModelPatch, ModelReferenceGuard};
use crate::mq::{MilvusClient, MinioClient};
use crate::pg_stores::{UserModelCatalogService, ALLOWED_ROLES};
use crate::prod_adapters::HttpDependencyProbe;
use crate::streams::EventStreamHub;
use crate::updates::UpdateService;


/// Format a Unix epoch second timestamp into an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub(crate) fn format_unix_iso(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let rem = ts % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    // Howard Hinnant civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, m, d, hour, minute, second
    )
}

fn send_smtp_verification_email(
    cfg: &GatewayConfig,
    to_email: &str,
    code: &str,
) -> Result<(), String> {
    let host = match cfg.smtp_host.as_deref() {
        Some(h) if !h.trim().is_empty() => h.trim(),
        _ => return Ok(()),
    };
    let port = cfg.smtp_port.unwrap_or(465);
    let username = cfg.smtp_username.as_deref().unwrap_or("").trim();
    let password = cfg.smtp_password.as_deref().unwrap_or("");
    let from_addr = cfg.smtp_from.as_deref().unwrap_or(username).trim();
    if from_addr.is_empty() || username.is_empty() || password.is_empty() {
        return Err("SMTP credentials incomplete".to_string());
    }
    let body = format!(
        "Your verification code is: {code}\nValid for 10 minutes. If you did not request this, please ignore."
    );
    crate::infra::smtp::send_email(
        &crate::infra::smtp::SmtpConfig {
            host,
            port,
            use_tls: true,
            username,
            password,
        },
        &crate::infra::smtp::SmtpMessage {
            from_name: "Universal Agent",
            from_email: from_addr,
            to_email,
            subject: "Universal Agent Registration Verification Code",
            body: &body,
        },
    )
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl HttpRequest {
    pub fn new(method: &str, path: &str) -> Self {
        Self {
            method: method.to_ascii_uppercase(),
            path: path.to_string(),
            headers: BTreeMap::new(),
            body: String::new(),
        }
    }

    pub fn with_header(mut self, key: &str, value: &str) -> Self {
        self.headers
            .insert(key.to_ascii_lowercase(), value.to_string());
        self
    }

    pub fn with_body(mut self, body: &str) -> Self {
        self.body = body.to_string();
        self
    }

    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .get(&key.to_ascii_lowercase())
            .map(|s| s.as_str())
    }

    pub fn bearer_token(&self) -> Option<&str> {
        let auth = self.header("authorization")?;
        auth.strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    pub fn extract_cookie(&self, name: &str) -> Option<String> {
        let raw = self.header("cookie")?;
        for part in raw.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == name {
                    let val = v.trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub extra_headers: Vec<(String, String)>,
    pub body: String,
    pub raw_body: Option<Vec<u8>>,
}

impl HttpResponse {
    pub fn json(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8".to_string(),
            extra_headers: Vec::new(),
            body,
            raw_body: None,
        }
    }

    pub fn sse(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "text/event-stream; charset=utf-8".to_string(),
            extra_headers: Vec::new(),
            body,
            raw_body: None,
        }
    }

    pub fn bytes(status: u16, content_type: &str, bytes: Vec<u8>) -> Self {
        Self {
            status,
            content_type: content_type.to_string(),
            extra_headers: Vec::new(),
            body: String::new(),
            raw_body: Some(bytes),
        }
    }

    pub fn with_header(mut self, name: &str, value: String) -> Self {
        self.extra_headers.push((name.to_string(), value));
        self
    }

    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.extra_headers.extend(headers);
        self
    }

    pub fn error(status: u16, code: &str, message: &str) -> Self {
        Self::json(
            status,
            format!(
                r#"{{"error":{},"message":{}}}"#,
                json_string(code),
                json_string(message)
            ),
        )
    }

    fn reason_phrase(status: u16) -> &'static str {
        match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            409 => "Conflict",
            413 => "Payload Too Large",
            429 => "Too Many Requests",
            501 => "Not Implemented",
            502 => "Bad Gateway",
            503 => "Service Unavailable",
            _ => "Internal Server Error",
        }
    }
}

/// Aggregated control-plane gateway application.
pub struct GatewayApp {
    pub config: GatewayConfig,
    pub pg: Option<crate::pg::PgClient>,
    pub auth: Arc<AuthService>,
    pub conversations: Arc<ConversationService>,
    pub models: Arc<ModelService>,
    pub model_catalog: Arc<UserModelCatalogService>,
    pub console: Arc<ConsoleService>,
    pub updates: Arc<UpdateService>,
    pub streams: Arc<EventStreamHub>,
    pub minio: Arc<dyn MinioClient>,
    pub milvus: Arc<dyn MilvusClient>,
    pub dependency_probe: Option<Arc<HttpDependencyProbe>>,
    pub graph_checkpoints: Arc<ai_runtime::graph::InMemoryCheckpointStore>,
}

impl GatewayApp {
    /// `GET /health` per `docs/deploy-contract.md` (unauthenticated, zero external I/O).
    pub fn health_response(&self) -> HttpResponse {
        let body = format!(
            r#"{{"status":"ok","git_sha":{},"deployed_at":{}}}"#,
            json_opt_string(self.config.app_git_sha.as_deref()),
            json_opt_string(self.config.app_deployed_at.as_deref()),
        );
        HttpResponse::json(200, body)
    }

    /// `GET /health/ready` per `docs/deploy-contract.md` (unauthenticated, probes Postgres, Redis, MinIO, Milvus, and RabbitMQ when configured).
    pub fn ready_response(&self) -> HttpResponse {
        let fmt_check = |res: Result<(), String>| -> String {
            match res {
                Ok(()) => json_string("ok"),
                Err(e) => json_string(&format!("error: {}", e)),
            }
        };

        if let Some(ref probe) = self.dependency_probe {
            let pg = if probe.postgres_addr.is_some() {
                probe.probe_postgres()
            } else {
                self.auth.user_store().ping()
            };
            let redis = if probe.redis_url.is_some() {
                probe.probe_redis()
            } else {
                self.streams.ping()
            };
            let minio = if probe.minio_endpoint.is_some() {
                probe.probe_minio()
            } else {
                self.minio.health_check()
            };
            let milvus = if probe.milvus_endpoint.is_some() {
                probe.probe_milvus()
            } else {
                self.milvus.health_check()
            };
            let rabbitmq = probe.probe_rabbitmq();

            let all_ok = pg.is_ok()
                && redis.is_ok()
                && minio.is_ok()
                && milvus.is_ok()
                && rabbitmq.is_ok();
            let status_code = if all_ok { 200 } else { 503 };
            let overall = if all_ok { "ok" } else { "degraded" };

            let body = format!(
                r#"{{"status":{},"git_sha":{},"deployed_at":{},"checks":{{"postgres":{},"redis":{},"minio":{},"milvus":{},"rabbitmq":{}}}}}"#,
                json_string(overall),
                json_opt_string(self.config.app_git_sha.as_deref()),
                json_opt_string(self.config.app_deployed_at.as_deref()),
                fmt_check(pg),
                fmt_check(redis),
                fmt_check(minio),
                fmt_check(milvus),
                fmt_check(rabbitmq),
            );
            return HttpResponse::json(status_code, body);
        }

        let pg = self.auth.user_store().ping();
        let redis = self.streams.ping();
        let minio = self.minio.health_check();
        let milvus = self.milvus.health_check();

        let all_ok = pg.is_ok() && redis.is_ok() && minio.is_ok() && milvus.is_ok();
        let status_code = if all_ok { 200 } else { 503 };
        let overall = if all_ok { "ok" } else { "degraded" };

        let body = format!(
            r#"{{"status":{},"git_sha":{},"deployed_at":{},"checks":{{"postgres":{},"redis":{},"minio":{},"milvus":{}}}}}"#,
            json_string(overall),
            json_opt_string(self.config.app_git_sha.as_deref()),
            json_opt_string(self.config.app_deployed_at.as_deref()),
            fmt_check(pg),
            fmt_check(redis),
            fmt_check(minio),
            fmt_check(milvus),
        );
        HttpResponse::json(status_code, body)
    }

    pub(crate) fn authenticate(&self, req: &HttpRequest) -> Result<AuthPrincipal, HttpResponse> {
        let token = req
            .bearer_token()
            .ok_or_else(|| HttpResponse::error(401, "UNAUTHORIZED", "missing bearer token"))?;
        self.auth
            .verify_token(token)
            .map_err(|e| HttpResponse::error(401, "UNAUTHORIZED", &e.to_string()))
    }

    /// Central HTTP route dispatcher.
    pub fn handle_request(&self, req: &HttpRequest) -> HttpResponse {
        let path = req.path.split('?').next().unwrap_or(req.path.as_str());
        let method = req.method.as_str();

        match (method, path) {
            ("GET", "/health") => self.health_response(),
            ("GET", "/health/ready") => self.ready_response(),
            ("GET", "/api/auth/registration-status") => self.handle_registration_status(),
            ("GET", "/api/auth/check-availability") => self.handle_check_availability(req),
            ("POST", "/api/auth/send-code") | ("POST", "/api/auth/send-email-code") => {
                self.handle_send_code(req)
            }
            ("POST", "/api/auth/register") => self.handle_register(req),
            ("POST", "/api/auth/login") => self.handle_login(req),
            ("POST", "/api/auth/refresh") => self.handle_auth_refresh(req),
            ("GET", "/api/auth/me") => self.handle_me(req),
            ("PATCH", "/api/auth/me") => self.handle_update_profile(req),
            ("POST", "/api/auth/change-password") => self.handle_change_password(req),
            ("POST", "/api/auth/logout") => self.handle_logout(req),
            ("GET", "/api/conversations") => self.handle_list_conversations(req),
            ("POST", "/api/conversations") => self.handle_create_conversation(req),
            ("GET", "/api/models") => self.handle_list_models(req),
            ("GET", "/api/admin/models") => self.handle_admin_list_models(req),
            ("GET", "/api/models/list") => self.handle_models_console_list(req),
            ("GET", "/api/meta/models") => self.handle_meta_models(req),
            ("POST", "/api/models/test-connection") => self.handle_test_model_connection(req),
            ("POST", "/api/models/platforms/create") => self.handle_platform_create(req),
            ("POST", "/api/models/platforms/update") => self.handle_platform_update(req),
            ("POST", "/api/models/platforms/delete") => self.handle_platform_delete(req),
            ("POST", "/api/models/platforms/import-bailian") => {
                self.handle_import_bailian(req, false)
            }
            ("POST", "/api/models/platforms/import-bailian-speech") => {
                self.handle_import_bailian(req, true)
            }
            ("POST", "/api/models/platforms/quotas") => self.handle_bailian_quotas(req),
            ("POST", "/api/models/clear-local-voice-profiles") => {
                self.handle_clear_local_voice_profiles(req)
            }
            ("POST", "/api/models/create") => self.handle_model_create(req),
            ("POST", "/api/models/update") => self.handle_model_update(req),
            ("POST", "/api/models/delete") => self.handle_model_delete(req),
            ("POST", "/api/models/set-role") => self.handle_model_set_role(req),
            ("GET", "/api/chat-thread/list") => self.handle_android_chat_thread_list(req),
            ("POST", "/api/chat-thread/create") => self.handle_create_conversation(req),
            ("POST", "/api/chat-thread/rename") => self.handle_chat_thread_rename(req),
            ("POST", "/api/chat-thread/pin") => self.handle_android_chat_thread_pin(req),
            ("POST", "/api/chat-thread/delete") => self.handle_android_chat_thread_delete(req),
            ("GET", "/api/chat-thread/messages") => self.handle_android_chat_thread_messages(req),
            ("GET", "/api/chat-thread/state") => self.handle_chat_thread_state(req),
            ("POST", "/api/chat/stream") => self.handle_chat_stream_alias(req),
            ("GET", "/api/chat/events") => self.handle_chat_events_sse(req),
            ("POST", "/api/chat/resume") => self.handle_chat_resume(req),
            ("GET", "/api/voice/voices") => self.handle_list_voices_real(req),
            ("POST", "/api/voice/sessions") | ("POST", "/api/voice/webrtc/session") => {
                self.handle_create_voice_session_real(req)
            }
            ("POST", "/api/voice/delete") => self.handle_voice_delete(req),
            ("GET", "/api/voice/config") => self.handle_android_voice_config_real(req),
            ("POST", "/api/voice/preview") => self.handle_voice_preview(req),
            ("POST", "/api/voice/barge-in")
            | ("POST", "/api/voice/enroll")
            | ("POST", "/api/voice/import-onnx")
            | ("POST", "/api/voice/chat/stream") => self.handle_voice_compat_endpoint(req),
            ("GET", "/api/voice/asr-model/info")
            | ("GET", "/api/voice/asr-model/download")
            | ("GET", "/api/voice/asr-model/streaming-zipformer/download") => {
                self.handle_voice_asr_model(req)
            }
            ("GET", "/api/knowledge/bases") => self.handle_knowledge_list_aligned(req),
            ("POST", "/api/knowledge/bases") | ("POST", "/api/knowledge/create") => {
                self.handle_knowledge_create_aligned(req)
            }
            ("GET", "/api/knowledge/list") => self.handle_knowledge_list_aligned(req),
            ("POST", "/api/knowledge/update") => self.handle_knowledge_update(req),
            ("POST", "/api/knowledge/update-config") => self.handle_knowledge_update_config(req),
            ("POST", "/api/knowledge/delete") => self.handle_knowledge_delete_post(req),
            ("POST", "/api/knowledge/document-toggle") => self.handle_knowledge_doc_toggle(req),
            ("POST", "/api/knowledge/document-delete") => {
                self.handle_knowledge_doc_delete_post(req)
            }
            ("POST", "/api/knowledge/document-ingest")
            | ("POST", "/api/knowledge/document-retry") => {
                self.handle_knowledge_doc_ingest_or_retry(req)
            }
            ("POST", "/api/knowledge/document-recommend-chunking") => {
                self.handle_knowledge_recommend_chunking(req)
            }
            ("POST", "/api/knowledge/retrieve") => self.handle_knowledge_retrieve(req),
            ("GET", "/api/knowledge/events") => self.handle_knowledge_events_sse(req),
            ("GET", "/api/knowledge/settings") => self.handle_get_knowledge_settings(req),
            ("POST", "/api/knowledge/settings") => self.handle_update_knowledge_settings(req),
            ("GET", "/api/console/credentials") => self.handle_get_credentials(req),
            ("POST", "/api/console/credentials") => self.handle_save_credential(req),
            ("GET", "/api/admin/users") | ("GET", "/api/console/users") => {
                self.handle_admin_list_users(req)
            }
            ("POST", "/api/console/users/update") => self.handle_console_user_update(req),
            ("POST", "/api/console/users/set-status") => self.handle_console_user_set_status(req),
            ("POST", "/api/console/users/revoke-sessions") => {
                self.handle_console_user_revoke_sessions(req)
            }
            ("POST", "/api/console/users/delete") => self.handle_console_user_delete(req),
            ("GET", "/api/admin/roles") | ("GET", "/api/console/roles") => {
                self.handle_console_list_roles_pg(req)
            }
            ("GET", "/api/console/permissions") => self.handle_console_list_permissions(req),
            ("POST", "/api/console/roles/create") => self.handle_console_create_role(req),
            ("POST", "/api/console/roles/update") => self.handle_console_update_role(req),
            ("POST", "/api/console/roles/delete") => self.handle_console_delete_role(req),
            ("GET", "/api/announcements") | ("GET", "/api/announcements/active") => {
                self.handle_list_public_announcements()
            }
            ("GET", "/api/admin/announcements") | ("GET", "/api/console/announcements") => {
                self.handle_admin_list_announcements(req)
            }
            ("POST", "/api/admin/announcements") | ("POST", "/api/console/announcements/create") => {
                self.handle_admin_create_announcement_pg(req)
            }
            ("POST", "/api/console/announcements/update")
            | ("POST", "/api/console/announcements/toggle") => {
                self.handle_console_announcement_update_post(req)
            }
            ("POST", "/api/console/announcements/delete") => {
                self.handle_console_announcement_delete_post(req)
            }
            ("GET", "/api/admin/settings") => self.handle_admin_get_settings(req),
            ("PATCH", "/api/admin/settings") => self.handle_admin_patch_settings(req),
            ("GET", "/api/admin/mail-accounts") | ("GET", "/api/console/mail-accounts") => {
                self.handle_console_list_mail_accounts_aligned(req)
            }
            ("POST", "/api/admin/mail-accounts") | ("POST", "/api/console/mail-accounts/create") => {
                self.handle_admin_create_mail_account(req)
            }
            ("POST", "/api/console/mail-accounts/update") => self.handle_console_mail_update(req),
            ("POST", "/api/console/mail-accounts/toggle") => self.handle_console_mail_toggle(req),
            ("POST", "/api/console/mail-accounts/delete") => {
                self.handle_console_mail_delete_post(req)
            }
            ("POST", "/api/console/mail-accounts/test") => self.handle_console_mail_test(req),
            ("GET", "/api/console/prompts") => self.handle_console_list_prompts(req),
            ("POST", "/api/console/prompts/update") => self.handle_console_update_prompt(req),
            ("POST", "/api/console/prompts/reset") => self.handle_console_reset_prompt(req),
            ("GET", "/api/console/apis") => self.handle_console_list_apis(req),
            ("POST", "/api/console/apis/toggle") => self.handle_console_toggle_api(req),
            ("GET", "/api/console/analytics/overview") => {
                self.handle_console_analytics_overview(req)
            }
            ("POST", "/api/updates/android/webhook")
            | ("POST", "/api/app/android-release/webhook") => self.handle_android_webhook_real(req),
            ("GET", "/api/updates/android/latest")
            | ("GET", "/api/app/android-release/latest") => self.handle_android_latest_real(req),
            _ => self.handle_dynamic_routes(method, path, req),
        }
    }

    fn handle_dynamic_routes(&self, method: &str, path: &str, req: &HttpRequest) -> HttpResponse {
        if let Some(rest) = path.strip_prefix("/api/conversations/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", [conv_id, "messages"]) => self.handle_list_messages(req, conv_id),
                ("POST", [conv_id, "messages"]) | ("POST", [conv_id, "messages:stream"]) => {
                    self.handle_stream_message(req, conv_id)
                }
                ("PATCH", [conv_id]) | ("PATCH", [conv_id, "pin"]) => {
                    self.handle_patch_conversation(req, conv_id)
                }
                ("PATCH", [conv_id, "compliance"]) => self.handle_update_compliance(req, conv_id),
                ("DELETE", [conv_id]) => self.handle_delete_conversation(req, conv_id),
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(rest) = path.strip_prefix("/api/approvals/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("POST", [approval_id, "decision"]) => {
                    self.handle_approval_decision(req, approval_id)
                }
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(rest) = path.strip_prefix("/api/admin/users/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", [user_id, "password"]) => self.handle_admin_reveal_password(req, user_id),
                ("POST", [user_id, "reset-password"]) => {
                    self.handle_admin_reset_password(req, user_id)
                }
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(model_id) = path.strip_prefix("/api/admin/models/") {
            if method == "PATCH" && !model_id.is_empty() && !model_id.contains('/') {
                self.handle_admin_toggle_model(req, model_id)
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(ann_id) = path.strip_prefix("/api/admin/announcements/") {
            if !ann_id.is_empty() && !ann_id.contains('/') {
                match method {
                    "PATCH" => self.handle_admin_update_announcement_pg(req, ann_id),
                    "DELETE" => self.handle_admin_delete_announcement_pg(req, ann_id),
                    _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
                }
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(acc_id) = path.strip_prefix("/api/admin/mail-accounts/") {
            if method == "DELETE" && !acc_id.is_empty() && !acc_id.contains('/') {
                self.handle_admin_delete_mail_account(req, acc_id)
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(rest) = path.strip_prefix("/api/knowledge/bases/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("DELETE", [kb_id]) => self.handle_delete_knowledge_base(req, kb_id),
                ("GET", [kb_id, "documents"]) => self.handle_list_knowledge_documents(req, kb_id),
                ("DELETE", [kb_id, "documents", doc_id]) => {
                    self.handle_delete_knowledge_document(req, kb_id, doc_id)
                }
                ("POST", [kb_id, "search"]) => {
                    let query = parse_json(&req.body)
                        .ok()
                        .and_then(|j| j.get_str("query").map(|s| s.to_string()))
                        .unwrap_or_default();
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"query":{},"kb_id":{},"elapsed_ms":1,"hits":[]}}"#,
                            json_string(&query),
                            json_string(kb_id)
                        ),
                    )
                }
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(topic) = path.strip_prefix("/api/streams/") {
            if method == "GET" && !topic.is_empty() {
                self.handle_stream_replay(req, topic)
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "route not found")
        }
    }

    fn handle_send_code(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let email = json.get_str("email").unwrap_or("");
        let code = match self.auth.issue_email_code(email) {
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
        if let Err(err) = send_smtp_verification_email(&self.config, email.trim(), &code) {
            return HttpResponse::error(502, "MAIL_SEND_FAILED", &err);
        }
        HttpResponse::json(
            200,
            r#"{"ok":true,"cooldown_seconds":60,"sent":true,"expires_in":600}"#.to_string(),
        )
    }

    fn handle_register(&self, req: &HttpRequest) -> HttpResponse {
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
            if !crate::modules::console_pg::is_registration_enabled(pg).unwrap_or(true) {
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
            if let Err(e) = self.auth.verify_email_code(email, code_str) {
                return HttpResponse::error(400, "INVALID_VERIFICATION_CODE", &e.to_string());
            }
        }

        match self.auth.register(username, email, password, role) {
            Ok(u) => {
                let user_json = Self::user_dto_json(&u);
                if let Ok(resp) = self.auth.login(username, password) {
                    let hdrs = self.issue_refresh_cookie_headers(req, &resp.user_id, &resp.session_id);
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

    pub(crate) fn issue_refresh_cookie_headers(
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
            let _ = store.create_session(user_id, &token_hash, ttl, ua, ip);
        } else {
            self.auth
                .create_mem_refresh_session(user_id, fallback_session_id, &token_hash, ttl);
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

    fn handle_login(&self, req: &HttpRequest) -> HttpResponse {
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

        match self.auth.login(identifier, password) {
            Ok(resp) => {
                let user_json = self
                    .auth
                    .user_store()
                    .find_by_id(&resp.user_id)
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
                let hdrs = self.issue_refresh_cookie_headers(req, &resp.user_id, &resp.session_id);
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
            Err(e) => HttpResponse::error(403, "LOGIN_DENIED", &e.to_string()),
        }
    }

    fn handle_me(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        match self.auth.user_store().find_by_id(&principal.user_id) {
            Some(u) => HttpResponse::json(200, Self::user_dto_json(&u)),
            None => HttpResponse::error(404, "USER_NOT_FOUND", "user not found"),
        }
    }



    fn handle_logout(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        self.auth.logout(&principal.session_id);
        if let Some(raw_rt) = req.extract_cookie("agent_refresh") {
            let hash = crate::modules::auth_pg::hash_refresh_token(&raw_rt);
            if let Some(ref pg) = self.pg {
                let store = crate::modules::auth_pg::PgRefreshSessionStore::new(pg.clone());
                if let Ok(sql) = crate::modules::auth_pg::build_lookup_refresh_token_sql(&hash) {
                    if let Ok(rows) = pg.query(&sql) {
                        if let Some(r) = rows.first() {
                            let sid = r.get_str("session_id");
                            if !sid.is_empty() {
                                let _ = store.revoke_session(&sid);
                            }
                        }
                    }
                }
            } else {
                self.auth.revoke_mem_refresh_token(&hash);
            }
        }
        HttpResponse::json(200, r#"{"revoked":true,"ok":true}"#.to_string())
            .with_headers(Self::clear_refresh_cookie_headers())
    }

    pub(crate) fn conversation_dto_json(c: &crate::conversations::Conversation) -> String {
        let pinned = c.pinned_at.is_some();
        let pinned_at_iso = c.pinned_at.map(format_unix_iso);
        let updated_iso = format_unix_iso(c.updated_at);
        let created_iso = format_unix_iso(c.created_at);
        format!(
            r#"{{"id":{},"thread_id":{},"title":{},"model_id":{},"pinned":{},"is_pinned":{},"pinned_at":{},"compliance_status":{},"compliance_version":{},"updated_at":{},"created_at":{}}}"#,
            json_string(&c.id),
            json_string(&c.id),
            json_string(&c.title),
            json_string(&c.model_id),
            pinned,
            pinned,
            json_opt_string(pinned_at_iso.as_deref()),
            json_string(c.compliance_status.as_str()),
            c.compliance_version,
            json_string(&updated_iso),
            json_string(&created_iso),
        )
    }

    fn handle_list_conversations(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id);
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!("[{}]", serialized.join(",")))
    }

    fn handle_android_chat_thread_list(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id);
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!(r#"{{"threads":[{}]}}"#, serialized.join(",")))
    }

    fn handle_create_conversation(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let title = json.get_str("title").unwrap_or("新对话");
        let model_id = json.get_str("model_id").unwrap_or("deepseek-v3-chat");
        let c = self
            .conversations
            .create_conversation(&principal.user_id, title, model_id, None);
        HttpResponse::json(201, Self::conversation_dto_json(&c))
    }



    fn handle_update_compliance(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let status = match json
            .get_str("compliance_status")
            .and_then(ComplianceStatus::parse)
        {
            Some(s) => s,
            None => return HttpResponse::error(400, "INVALID_STATUS", "invalid compliance_status"),
        };
        let expected = json.get_str("expected").and_then(ComplianceStatus::parse);
        let reason = json.get_str("reason").map(|s| s.to_string());

        match self
            .conversations
            .update_compliance_status(conv_id, expected, status, reason)
        {
            Ok(c) => HttpResponse::json(
                200,
                format!(
                    r#"{{"id":{},"compliance_status":{},"compliance_version":{}}}"#,
                    json_string(&c.id),
                    json_string(c.compliance_status.as_str()),
                    c.compliance_version
                ),
            ),
            Err(ConversationError::ComplianceCasConflict { .. }) => {
                HttpResponse::error(409, "COMPLIANCE_CAS_CONFLICT", "concurrent status update")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    fn handle_delete_conversation(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        match self
            .conversations
            .delete_conversation(conv_id, &principal.user_id, is_admin)
        {
            Ok(()) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    fn handle_list_messages(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        if let Err(e) =
            self.conversations
                .get_conversation_for_user(conv_id, &principal.user_id, is_admin)
        {
            let code = if matches!(e, ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
        }
        let msgs: Vec<String> = self
            .conversations
            .get_messages(conv_id)
            .iter()
            .map(|m| {
                format!(
                    r#"{{"id":{},"conversation_id":{},"role":{},"content":{},"created_at":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.conversation_id),
                    json_string(&m.role),
                    json_string(&m.content),
                    json_string(&format_unix_iso(m.created_at))
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", msgs.join(",")))
    }

    fn handle_android_chat_thread_pin(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_patch_conversation(req, conv_id)
    }

    fn handle_android_chat_thread_delete(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_delete_conversation(req, conv_id)
    }

    fn handle_android_chat_thread_messages(&self, req: &HttpRequest) -> HttpResponse {
        let conv_id = req
            .path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&')
                    .find_map(|kv| kv.strip_prefix("thread_id="))
            })
            .unwrap_or("");
        self.handle_list_messages(req, conv_id)
    }

    fn prepare_chat_stream_turn(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> Result<
        (
            AuthPrincipal,
            String,
            String,
            String,
            bool,
            StreamChatRequest,
            ai_runtime::graph::TurnGraphState,
            Vec<String>,
        ),
        HttpResponse,
    > {
        let principal = self.authenticate(req)?;
        let is_admin = principal.role == Role::Admin;
        if let Err(e) =
            self.conversations
                .get_conversation_for_user(conv_id, &principal.user_id, is_admin)
        {
            let code = if matches!(e, ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return Err(HttpResponse::error(
                code,
                "CONVERSATION_ACCESS_ERROR",
                &e.to_string(),
            ));
        }
        let json = parse_json(&req.body)
            .map_err(|e| HttpResponse::error(400, "INVALID_JSON", &e.to_string()))?;
        let content = json
            .get_str("content")
            .or_else(|| json.get_str("message"))
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            return Err(HttpResponse::error(
                400,
                "EMPTY_CONTENT",
                "消息内容不能为空",
            ));
        }
        let requested_model = json
            .get_str("model_id")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                json.get("models").and_then(|m| {
                    m.get_str("normal")
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| m.get_str("chat").filter(|s| !s.trim().is_empty()))
                        .or_else(|| m.get_str("chitchat").filter(|s| !s.trim().is_empty()))
                        .or_else(|| m.get_str("router").filter(|s| !s.trim().is_empty()))
                })
            });

        let voice_mode = json.get_bool("voice_mode").unwrap_or(false);
        let custom_system_prompt = json.get_str("system_prompt");
        let kb_count = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .unwrap_or_default();
        let chitchat_model_id = bindings
            .iter()
            .find(|b| b.role == "chitchat")
            .map(|b| b.model_id.clone());

        let mut turn_state = ai_runtime::graph::TurnGraphState::new(
            content,
            voice_mode,
            kb_count,
            requested_model.is_some(),
            chitchat_model_id.is_some(),
        );
        let routing_graph = ai_runtime::graph::build_turn_routing_graph();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let routing_outcome = routing_graph
            .execute(
                conv_id,
                "routing",
                &mut turn_state,
                &cancel,
                None,
                |s, visited, status| s.to_values_json(visited, status),
                |_| {},
            )
            .map_err(|e| HttpResponse::error(500, "GRAPH_ERROR", &e.to_string()))?;

        let effective_requested = requested_model.or_else(|| {
            if turn_state.preferred_role == "chitchat" {
                chitchat_model_id.as_deref()
            } else {
                None
            }
        });

        // Resolve user's real configured model & platform API key (ZERO fake models)
        let (chosen_model, target) = self
            .model_catalog
            .resolve_chat_target(&principal.user_id, effective_requested)
            .map_err(|msg| HttpResponse::error(400, "NO_MODEL_CONFIGURED", &msg))?;

        let user_msg = self
            .conversations
            .add_message(conv_id, "user", content)
            .map_err(|e| HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()))?;

        let raw_messages = self.conversations.get_messages(conv_id);
        let is_first_turn = raw_messages.len() <= 2;

        // Layered system/voice prompt injection + context window budget trimming
        let mut ctx_messages: Vec<ai_runtime::context::ContextMessage> = Vec::with_capacity(raw_messages.len() + 1);
        let has_leading_system = raw_messages.first().map(|m| m.role == "system").unwrap_or(false);
        if !has_leading_system {
            let sys_prompt = ai_runtime::context::build_system_prompt(voice_mode, custom_system_prompt);
            ctx_messages.push(ai_runtime::context::ContextMessage::new("system", sys_prompt));
        }
        for m in raw_messages {
            ctx_messages.push(ai_runtime::context::ContextMessage::new(m.role, m.content));
        }
        let budget = if voice_mode {
            ai_runtime::context::HistoryBudget::voice()
        } else {
            ai_runtime::context::HistoryBudget::text()
        };
        let history: Vec<StreamChatMessage> =
            ai_runtime::context::trim_history_by_budget(&ctx_messages, budget)
                .into_iter()
                .map(|m| StreamChatMessage::new(m.role, m.content))
                .collect();

        let effective_disable_thinking =
            chosen_model.disable_thinking || turn_state.force_disable_thinking;
        turn_state.model_id = Some(chosen_model.id.clone());
        turn_state.upstream_model = Some(chosen_model.upstream_name.clone());
        turn_state.effective_disable_thinking = effective_disable_thinking;
        turn_state.message_count = history.len();

        let stream_req =
            StreamChatRequest::from_target(&target, history, effective_disable_thinking);
        Ok((
            principal,
            chosen_model.id,
            user_msg.id,
            content.to_string(),
            is_first_turn,
            stream_req,
            turn_state,
            routing_outcome.visited_nodes,
        ))
    }

    /// Spawns a detached background thread on the first turn to auto-generate a short Chinese
    /// conversation title (`WHERE title_source = 'default'`, never overwriting user-renamed threads).
    fn maybe_spawn_auto_title(
        &self,
        user_id: &str,
        conv_id: &str,
        user_text: &str,
        assistant_text: &str,
        base_req: &StreamChatRequest,
    ) {
        let Some(pg) = self.pg.clone() else {
            return;
        };
        let Ok(uid) = user_id.parse::<i64>() else {
            return;
        };
        if user_text.trim().is_empty() || assistant_text.trim().is_empty() {
            return;
        }
        let title_messages: Vec<StreamChatMessage> =
            ai_runtime::context::build_auto_title_messages(user_text, assistant_text)
                .into_iter()
                .map(|m| StreamChatMessage::new(m.role, m.content))
                .collect();
        let mut title_req = base_req.clone();
        title_req.messages = title_messages;
        title_req.disable_thinking = true;
        title_req.max_tokens = Some(32);
        title_req.tools_json = None;
        title_req.include_usage = false;
        title_req.timeout_secs = 20;

        let conv_id_owned = conv_id.to_string();
        let _ = std::thread::Builder::new()
            .name("auto-title".to_string())
            .spawn(move || {
                if let Ok(summary) = stream_chat_completion_incremental(&title_req, |_| true) {
                    if let Some(title) =
                        ai_runtime::context::sanitize_generated_title(&summary.content)
                    {
                        let _ = crate::modules::conversations_pg::PgConversationExt::apply_auto_title(
                            &pg,
                            uid,
                            &conv_id_owned,
                            &title,
                        );
                    }
                }
            });
    }

    fn format_sse_state_update(
        seq: usize,
        run_id: &str,
        next_nodes: &[&str],
        values_json: &str,
    ) -> String {
        let mut nodes_json = String::from("[");
        for (i, n) in next_nodes.iter().enumerate() {
            if i > 0 {
                nodes_json.push(',');
            }
            nodes_json.push_str(&json_string(n));
        }
        nodes_json.push(']');
        format!(
            "id: {}-0\nevent: state_update\ndata: {{\"run_id\":{},\"next_nodes\":{},\"values\":{}}}\n\n",
            seq,
            json_string(run_id),
            nodes_json,
            values_json,
        )
    }

    fn save_turn_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        step_tag: &str,
        status: ai_runtime::graph::GraphRunStatus,
        current_node: &str,
        next_nodes: Vec<String>,
        visited_nodes: &[String],
        values_json: String,
    ) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        ai_runtime::graph::GraphCheckpointStore::save_snapshot(
            self.graph_checkpoints.as_ref(),
            ai_runtime::graph::ThreadGraphSnapshot {
                thread_id: thread_id.to_string(),
                run_id: run_id.to_string(),
                checkpoint_id: format!("ckpt_{}_{}", run_id, step_tag),
                status,
                current_node: current_node.to_string(),
                next_nodes,
                visited_nodes: visited_nodes.to_vec(),
                values_json,
                updated_at_epoch: now_secs,
            },
        );
    }

    fn record_chat_quota_if_needed(&self, user_id: &str, model_id: &str, total_tokens: u64) {
        if let Some(ref pg) = self.pg {
            if total_tokens > 0 {
                let _ = models_ext::record_model_quota_usage(pg, user_id, model_id, total_tokens);
            }
        }
    }

    fn format_sse_run_started(run_id: &str, message_id: &str) -> String {
        format!(
            "id: 1-0\nevent: run_started\ndata: {{\"type\":\"run_started\",\"run_id\":{},\"message_id\":{}}}\n\n",
            json_string(run_id),
            json_string(message_id),
        )
    }

    fn format_sse_delta(seq: usize, ev_type: &str, message_id: &str, text: &str) -> String {
        format!(
            "id: {}-0\nevent: {}\ndata: {{\"type\":{},\"message_id\":{},\"text\":{}}}\n\n",
            seq,
            ev_type,
            json_string(ev_type),
            json_string(message_id),
            json_string(text),
        )
    }

    fn format_sse_run_completed(
        seq: usize,
        run_id: &str,
        message_id: &str,
        finish_reason: &str,
        ttft_ms: Option<u64>,
        duration_ms: Option<u64>,
    ) -> String {
        let reason = if finish_reason.is_empty() {
            "stop"
        } else {
            finish_reason
        };
        let mut extra = String::new();
        if let Some(ttft) = ttft_ms {
            extra.push_str(&format!(",\"ttft_ms\":{}", ttft));
        }
        if let Some(dur) = duration_ms {
            extra.push_str(&format!(",\"duration_ms\":{}", dur));
        }
        format!(
            "id: {}-0\nevent: run_completed\ndata: {{\"type\":\"run_completed\",\"run_id\":{},\"message_id\":{},\"finish_reason\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(message_id),
            json_string(reason),
            extra,
        )
    }

    pub(crate) fn handle_stream_message(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let (
            principal,
            chosen_model_id,
            _user_msg_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
        ) = match self.prepare_chat_stream_turn(req, conv_id) {
            Ok(v) => v,
            Err(resp) => return resp,
        };

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut events: Vec<(bool, String)> = Vec::new();
        let summary = match stream_chat_completion_incremental(&stream_req, |ev| {
            match ev {
                LlmStreamEvent::ReasoningDelta(r) => {
                    if ttft_ms.is_none() && !r.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((true, r));
                }
                LlmStreamEvent::ContentDelta(c) => {
                    if ttft_ms.is_none() && !c.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((false, c));
                }
                _ => {}
            }
            true
        }) {
            Ok(s) => s,
            Err(err) => return HttpResponse::error(502, "UPSTREAM_LLM_ERROR", &err),
        };
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        self.record_chat_quota_if_needed(&principal.user_id, &chosen_model_id, summary.total_tokens);

        let assistant_msg = match self
            .conversations
            .add_message(conv_id, "assistant", &summary.content)
        {
            Ok(m) => m,
            Err(e) => return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()),
        };
        if is_first_turn {
            self.maybe_spawn_auto_title(
                &principal.user_id,
                conv_id,
                &user_text,
                &summary.content,
                &stream_req,
            );
        }
        let run_id = format!("run_{}", assistant_msg.id);
        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        let mut sse = Self::format_sse_run_started(&run_id, &assistant_msg.id);
        sse.push_str(&Self::format_sse_state_update(
            2,
            &run_id,
            &["llm_stream"],
            &start_values,
        ));
        for (idx, (is_reasoning, text)) in events.iter().enumerate() {
            let ev_type = if *is_reasoning { "reasoning" } else { "delta" };
            sse.push_str(&Self::format_sse_delta(
                idx + 3,
                ev_type,
                &assistant_msg.id,
                text,
            ));
        }
        visited_nodes.push("llm_stream".to_string());
        turn_state.total_tokens = summary.total_tokens;
        turn_state.finish_reason = Some(summary.finish_reason.clone());
        turn_state.message_count += 1;
        turn_state.ttft_ms = ttft_ms;
        turn_state.duration_ms = duration_ms;
        let done_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Completed,
        );
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "done",
            ai_runtime::graph::GraphRunStatus::Completed,
            "llm_stream",
            Vec::new(),
            &visited_nodes,
            done_values.clone(),
        );
        sse.push_str(&Self::format_sse_state_update(
            events.len() + 3,
            &run_id,
            &[],
            &done_values,
        ));
        sse.push_str(&Self::format_sse_run_completed(
            events.len() + 4,
            &run_id,
            &assistant_msg.id,
            &summary.finish_reason,
            ttft_ms,
            duration_ms,
        ));
        HttpResponse::sse(200, sse)
    }

    /// True incremental HTTP/1.1 chunked SSE streaming for live TCP connections.
    /// Returns `Ok(())` once the chunked SSE response has been written to `stream`,
    /// or `Err(HttpResponse)` if validation/auth failed before headers were sent.
    pub(crate) fn handle_stream_message_live(
        &self,
        req: &HttpRequest,
        conv_id: &str,
        stream: &mut TcpStream,
    ) -> Result<(), HttpResponse> {
        let (
            principal,
            chosen_model_id,
            user_msg_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
        ) = self.prepare_chat_stream_turn(req, conv_id)?;

        let stream_msg_id = format!("msg_live_{}", user_msg_id);
        let run_id = format!("run_{}", stream_msg_id);
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        if stream.write_all(headers.as_bytes()).is_err() || stream.flush().is_err() {
            return Ok(());
        }

        let start_frame = Self::format_sse_run_started(&run_id, &stream_msg_id);
        if write_http_chunk(stream, &start_frame).is_err() {
            return Ok(());
        }

        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "start",
            ai_runtime::graph::GraphRunStatus::Running,
            visited_nodes.last().map(|s| s.as_str()).unwrap_or("router"),
            vec!["llm_stream".to_string()],
            &visited_nodes,
            start_values.clone(),
        );
        let state_start_frame =
            Self::format_sse_state_update(2, &run_id, &["llm_stream"], &start_values);
        if write_http_chunk(stream, &state_start_frame).is_err() {
            return Ok(());
        }

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut seq: usize = 3;
        let mut client_alive = true;
        let stream_result = stream_chat_completion_incremental(&stream_req, |ev| {
            let maybe_frame = match ev {
                LlmStreamEvent::ReasoningDelta(r) if !r.is_empty() => Some(("reasoning", r)),
                LlmStreamEvent::ContentDelta(c) if !c.is_empty() => Some(("delta", c)),
                _ => None,
            };
            if let Some((ev_type, text)) = maybe_frame {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                }
                let frame = Self::format_sse_delta(seq, ev_type, &stream_msg_id, &text);
                seq += 1;
                if write_http_chunk(stream, &frame).is_err() {
                    client_alive = false;
                    return false;
                }
            }
            true
        });
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        match stream_result {
            Ok(summary) => {
                self.record_chat_quota_if_needed(
                    &principal.user_id,
                    &chosen_model_id,
                    summary.total_tokens,
                );
                let final_msg_id = if !summary.content.is_empty() {
                    self.conversations
                        .add_message(conv_id, "assistant", &summary.content)
                        .map(|m| m.id)
                        .unwrap_or_else(|_| stream_msg_id.clone())
                } else {
                    stream_msg_id.clone()
                };
                if is_first_turn {
                    self.maybe_spawn_auto_title(
                        &principal.user_id,
                        conv_id,
                        &user_text,
                        &summary.content,
                        &stream_req,
                    );
                }
                visited_nodes.push("llm_stream".to_string());
                turn_state.total_tokens = summary.total_tokens;
                turn_state.finish_reason = Some(summary.finish_reason.clone());
                turn_state.message_count += 1;
                turn_state.ttft_ms = ttft_ms;
                turn_state.duration_ms = duration_ms;
                let done_values = turn_state.to_values_json(
                    &visited_nodes,
                    ai_runtime::graph::GraphRunStatus::Completed,
                );
                self.save_turn_checkpoint(
                    conv_id,
                    &run_id,
                    "done",
                    ai_runtime::graph::GraphRunStatus::Completed,
                    "llm_stream",
                    Vec::new(),
                    &visited_nodes,
                    done_values.clone(),
                );
                if client_alive {
                    let state_done_frame =
                        Self::format_sse_state_update(seq, &run_id, &[], &done_values);
                    seq += 1;
                    let _ = write_http_chunk(stream, &state_done_frame);
                    let done_frame = Self::format_sse_run_completed(
                        seq,
                        &run_id,
                        &final_msg_id,
                        &summary.finish_reason,
                        ttft_ms,
                        duration_ms,
                    );
                    let _ = write_http_chunk(stream, &done_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
            }
            Err(err) => {
                if client_alive {
                    let err_frame = format!(
                        "id: {}-0\nevent: error\ndata: {{\"type\":\"error\",\"run_id\":{},\"message\":{}}}\n\n",
                        seq,
                        json_string(&run_id),
                        json_string(&err),
                    );
                    let _ = write_http_chunk(stream, &err_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        Ok(())
    }

    fn user_model_web_json(
        m: &crate::pg_stores::UserModel,
        platform_map: &std::collections::BTreeMap<String, crate::pg_stores::ModelPlatform>,
    ) -> String {
        let provider_label = platform_map
            .get(&m.platform_id)
            .map(|p| p.name.as_str())
            .unwrap_or("custom");
        let updated_iso = format_unix_iso(m.updated_at);
        format!(
            r#"{{"id":{},"name":{},"display_name":{},"label":{},"upstream_name":{},"platform_id":{},"provider":{},"kind":{},"is_free":false,"enabled":{},"context_window":128000,"supports_voice":false,"updated_at":{}}}"#,
            json_string(&m.id),
            json_string(&m.display_name),
            json_string(&m.display_name),
            json_string(&m.display_name),
            json_string(&m.upstream_name),
            json_string(&m.platform_id),
            json_string(provider_label),
            json_string(&m.kind),
            m.enabled,
            json_string(&updated_iso),
        )
    }

    fn handle_list_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        let items: Vec<String> = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .unwrap_or_default()
            .iter()
            .filter(|m| m.kind == "chat")
            .map(|m| Self::user_model_web_json(m, &pmap))
            .collect();
        HttpResponse::json(200, format!("[{}]", items.join(",")))
    }

    fn handle_admin_list_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        let items: Vec<String> = self
            .model_catalog
            .list_models(&principal.user_id, true)
            .unwrap_or_default()
            .iter()
            .map(|m| Self::user_model_web_json(m, &pmap))
            .collect();
        HttpResponse::json(200, format!("[{}]", items.join(",")))
    }

    fn handle_admin_toggle_model(&self, req: &HttpRequest, model_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        match self
            .model_catalog
            .set_model_enabled(&principal.user_id, model_id, enabled)
        {
            Ok(m) => HttpResponse::json(200, Self::user_model_web_json(&m, &pmap)),
            Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
        }
    }

    fn handle_models_console_list(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let include_secrets = req.path.contains("include_secrets=true");
        let pubkey_opt = if include_secrets {
            match parse_client_pubkey_header(req.header("x-client-pubkey")) {
                Ok(pk) => pk,
                Err(e) => return HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &e.to_string()),
            }
        } else {
            None
        };

        let platforms = match self.model_catalog.list_platforms(&principal.user_id) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let models = match self.model_catalog.list_models(&principal.user_id, true) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .unwrap_or_default();
        let binding_map: std::collections::BTreeMap<String, String> = bindings
            .into_iter()
            .map(|b| (b.role, b.model_id))
            .collect();

        let platform_rows: Vec<String> = platforms
            .iter()
            .map(|p| {
                let sealed_key: Option<String> = if include_secrets {
                    if let (Some(ref pk), Ok(Some(plain))) = (
                        pubkey_opt.as_ref(),
                        self.model_catalog.decrypt_platform_key(p),
                    ) {
                        wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain)
                            .ok()
                            .flatten()
                    } else {
                        None
                    }
                } else {
                    None
                };
                format!(
                    r#"{{"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{},"api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                    json_opt_string(sealed_key.as_deref()),
                )
            })
            .collect();

        let model_rows: Vec<String> = models
            .iter()
            .map(|m| {
                let temp_s = m
                    .temperature
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                let mt_s = m
                    .max_tokens
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                let dim_s = m
                    .dimensions
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                format!(
                    r#"{{"id":{},"display_name":{},"upstream_name":{},"platform_id":{},"kind":{},"enabled":{},"temperature":{},"max_tokens":{},"disable_thinking":{},"dimensions":{},"quota_used":0,"quota_exhausted":false}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    json_string(&m.upstream_name),
                    json_string(&m.platform_id),
                    json_string(&m.kind),
                    m.enabled,
                    temp_s,
                    mt_s,
                    m.disable_thinking,
                    dim_s,
                )
            })
            .collect();

        let role_rows: Vec<String> = ALLOWED_ROLES
            .iter()
            .map(|(role, label, kind, group)| {
                let bound = binding_map.get(*role).map(|s| s.as_str()).unwrap_or("");
                format!(
                    r#"{{"role":{},"label":{},"kind":{},"group":{},"model_id":{}}}"#,
                    json_string(role),
                    json_string(label),
                    json_string(kind),
                    json_string(group),
                    json_string(bound),
                )
            })
            .collect();

        let providers_json = concat!(
            r#"{"name":"deepseek","label":"DeepSeek","kinds":["chat"],"requires_api_key":true,"default_base_url":"https://api.deepseek.com/v1"},"#,
            r#"{"name":"dashscope","label":"阿里百炼 (DashScope)","kinds":["chat","embedding","rerank","asr","tts"],"requires_api_key":true,"default_base_url":"https://dashscope.aliyuncs.com/compatible-mode/v1"},"#,
            r#"{"name":"openai","label":"OpenAI","kinds":["chat","embedding","vision"],"requires_api_key":true,"default_base_url":"https://api.openai.com/v1"},"#,
            r#"{"name":"ollama","label":"Ollama 本地模型","kinds":["chat","embedding"],"requires_api_key":false,"default_base_url":"http://127.0.0.1:11434/v1"},"#,
            r#"{"name":"custom","label":"自定义 OpenAI 兼容平台","kinds":["chat","embedding","rerank","vision"],"requires_api_key":true,"default_base_url":""}"#
        );

        HttpResponse::json(
            200,
            format!(
                r#"{{"can_manage":true,"models":[{}],"platforms":[{}],"providers":[{}],"roles":[{}]}}"#,
                model_rows.join(","),
                platform_rows.join(","),
                providers_json,
                role_rows.join(","),
            ),
        )
    }

    fn handle_meta_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let models = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .unwrap_or_default();
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .unwrap_or_default();
        let binding_map: std::collections::BTreeMap<String, String> = bindings
            .into_iter()
            .map(|b| (b.role, b.model_id))
            .collect();

        let ids: Vec<String> = models
            .iter()
            .filter(|m| m.kind == "chat")
            .map(|m| json_string(&m.id))
            .collect();
        let labels: Vec<String> = models
            .iter()
            .map(|m| format!("{}:{}", json_string(&m.id), json_string(&m.display_name)))
            .collect();
        let roles_kv: Vec<String> = binding_map
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
            .collect();
        let role_options: Vec<String> = ALLOWED_ROLES
            .iter()
            .filter(|(role, _, _, _)| *role != "chunking_advisor" && *role != "document_repair")
            .map(|(role, label, kind, group)| {
                let bound = binding_map.get(*role).map(|s| s.as_str()).unwrap_or("");
                let kind_ids: Vec<String> = models
                    .iter()
                    .filter(|m| m.kind == *kind)
                    .map(|m| json_string(&m.id))
                    .collect();
                format!(
                    r#"{{"role":{},"label":{},"kind":{},"group":{},"default_model":{},"models":[{}]}}"#,
                    json_string(role),
                    json_string(label),
                    json_string(kind),
                    json_string(group),
                    json_string(bound),
                    kind_ids.join(","),
                )
            })
            .collect();

        HttpResponse::json(
            200,
            format!(
                r#"{{"loaded_models":[{}],"roles":{{{}}},"role_options":[{}],"model_labels":{{{}}}}}"#,
                ids.join(","),
                roles_kv.join(","),
                role_options.join(","),
                labels.join(","),
            ),
        )
    }

    fn handle_platform_create(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let name = json.get_str("name").unwrap_or("");
        let provider = json.get_str("provider").unwrap_or("custom");
        let base_url = json.get_str("base_url").map(|s| s.trim()).filter(|s| !s.is_empty());
        let validated_url = if let Some(raw_url) = base_url {
            let norm = match normalize_provider_base_url(provider, Some(raw_url)) {
                Ok(u) => u,
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            };
            let allow_local = provider.eq_ignore_ascii_case("ollama");
            match validate_outbound_url(&norm, allow_local) {
                Ok(u) => Some(u),
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            }
        } else {
            None
        };
        let api_key = json.get_str("api_key");
        match self.model_catalog.create_platform(
            &principal.user_id,
            name,
            provider,
            validated_url.as_deref(),
            api_key,
        )
        {
            Ok(p) => HttpResponse::json(
                201,
                format!(
                    r#"{{"ok":true,"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_PLATFORM", &e),
        }
    }

    fn handle_platform_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        let name = json.get_str("name").unwrap_or("");
        let provider = json.get_str("provider").unwrap_or("custom");
        let base_url = json.get_str("base_url").map(|s| s.trim()).filter(|s| !s.is_empty());
        let validated_url = if let Some(raw_url) = base_url {
            let norm = match normalize_provider_base_url(provider, Some(raw_url)) {
                Ok(u) => u,
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            };
            let allow_local = provider.eq_ignore_ascii_case("ollama");
            match validate_outbound_url(&norm, allow_local) {
                Ok(u) => Some(u),
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            }
        } else {
            None
        };
        let api_key_update = match json.get("api_key") {
            None => None,
            Some(crate::json::JsonValue::Null) => Some(None),
            Some(v) => Some(v.as_str()),
        };
        match self.model_catalog.update_platform(
            &principal.user_id,
            id,
            name,
            provider,
            validated_url.as_deref(),
            api_key_update,
        ) {
            Ok(p) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":true,"reindex_documents":0,"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_PLATFORM", &e),
        }
    }

    fn handle_platform_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        match self.model_catalog.delete_platform(&principal.user_id, id) {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(404, "PLATFORM_NOT_FOUND", &e),
        }
    }

    fn handle_model_create(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let display_name = json.get_str("display_name").unwrap_or("");
        let upstream_name = json.get_str("upstream_name").unwrap_or("");
        let platform_id = json.get_str("platform_id").unwrap_or("");
        let kind = json.get_str("kind").unwrap_or("chat");
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let temperature = json.get("temperature").and_then(|v| v.as_f64());
        let max_tokens = json.get_u64("max_tokens").map(|v| v as u32);
        let disable_thinking = json.get_bool("disable_thinking").unwrap_or(false);
        let dimensions = json.get_u64("dimensions").map(|v| v as u32);
        match self.model_catalog.create_model(
            &principal.user_id,
            display_name,
            upstream_name,
            platform_id,
            kind,
            enabled,
            temperature,
            max_tokens,
            disable_thinking,
            dimensions,
        ) {
            Ok(m) => HttpResponse::json(
                201,
                format!(
                    r#"{{"ok":true,"id":{},"display_name":{},"upstream_name":{},"platform_id":{},"kind":{},"enabled":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    json_string(&m.upstream_name),
                    json_string(&m.platform_id),
                    json_string(&m.kind),
                    m.enabled,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
        }
    }

    fn handle_model_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        if id.is_empty() {
            return HttpResponse::error(400, "INVALID_MODEL", "model id is required");
        }
        let patch = ModelPatch {
            id: Some(id.to_string()),
            display_name: json.get_str("display_name").map(|s| s.to_string()),
            upstream_name: json.get_str("upstream_name").map(|s| s.to_string()),
            platform_id: json.get_str("platform_id").map(|s| s.to_string()),
            kind: json.get_str("kind").map(|s| s.to_string()),
            enabled: json.get_bool("enabled"),
            temperature: json.get("temperature").and_then(|v| v.as_f64()),
            max_tokens: json.get_u64("max_tokens").map(|v| v as u32),
            disable_thinking: json.get_bool("disable_thinking"),
            dimensions: json.get_u64("dimensions").map(|v| v as u32),
        };
        if let Some(ref pg) = self.pg {
            if patch.enabled == Some(false) {
                if let Err(err) =
                    ModelReferenceGuard::check_can_delete_or_disable(pg, &principal.user_id, id)
                {
                    if err.starts_with("MODEL_IN_USE") {
                        return HttpResponse::error(409, "MODEL_IN_USE", &err);
                    }
                    return HttpResponse::error(500, "DB_ERROR", &err);
                }
            }
            return match models_ext::patch_user_model(pg, &principal.user_id, &patch) {
                Ok(res) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"ok":true,"reindex_documents":0,"revision":{},"id":{},"display_name":{},"enabled":{}}}"#,
                        res.revision,
                        json_string(&res.model.id),
                        json_string(&res.model.display_name),
                        res.model.enabled,
                    ),
                ),
                Err(e) if e.contains("MODEL_NOT_FOUND") => {
                    HttpResponse::error(404, "MODEL_NOT_FOUND", &e)
                }
                Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
            };
        }

        // In-memory partial toggle support when display_name/upstream_name/platform_id are omitted
        if patch.display_name.is_none()
            && patch.upstream_name.is_none()
            && patch.platform_id.is_none()
        {
            if let Some(en) = patch.enabled {
                return match self
                    .model_catalog
                    .set_model_enabled(&principal.user_id, id, en)
                {
                    Ok(m) => HttpResponse::json(
                        200,
                        format!(
                            r#"{{"ok":true,"reindex_documents":0,"id":{},"display_name":{},"enabled":{}}}"#,
                            json_string(&m.id),
                            json_string(&m.display_name),
                            m.enabled,
                        ),
                    ),
                    Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
                };
            }
        }
        match self.model_catalog.update_model(
            &principal.user_id,
            id,
            patch.display_name.as_deref().unwrap_or(""),
            patch.upstream_name.as_deref().unwrap_or(""),
            patch.platform_id.as_deref().unwrap_or(""),
            patch.kind.as_deref().unwrap_or("chat"),
            patch.enabled.unwrap_or(true),
            patch.temperature,
            patch.max_tokens,
            patch.disable_thinking.unwrap_or(false),
            patch.dimensions,
        ) {
            Ok(m) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":true,"reindex_documents":0,"id":{},"display_name":{},"enabled":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    m.enabled,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
        }
    }

    fn handle_model_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        if let Some(ref pg) = self.pg {
            if let Err(err) =
                ModelReferenceGuard::check_can_delete_or_disable(pg, &principal.user_id, id)
            {
                if err.starts_with("MODEL_IN_USE") {
                    return HttpResponse::error(409, "MODEL_IN_USE", &err);
                }
                return HttpResponse::error(500, "DB_ERROR", &err);
            }
        }
        match self.model_catalog.delete_model(&principal.user_id, id) {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
        }
    }

    fn handle_model_set_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let role = json.get_str("role").unwrap_or("");
        let model_id = json.get_str("model_id").unwrap_or("");
        match self
            .model_catalog
            .set_role_binding(&principal.user_id, role, model_id)
        {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(400, "INVALID_ROLE", &e),
        }
    }

    fn handle_save_credential(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let provider = json.get_str("provider").unwrap_or("");
        let label = json.get_str("label").unwrap_or("");
        let secret = json.get_str("secret").unwrap_or("");
        match self
            .console
            .save_personal_credential(&principal, provider, label, secret)
        {
            Ok(c) => HttpResponse::json(
                201,
                format!(
                    r#"{{"id":{},"provider":{},"label":{},"updated_at":{}}}"#,
                    json_string(&c.id),
                    json_string(&c.provider),
                    json_string(&c.label),
                    c.updated_at
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_CREDENTIAL", &e.to_string()),
        }
    }

    fn handle_get_credentials(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        match self
            .console
            .get_personal_credentials(&principal, pubkey_hdr)
        {
            Ok(creds) => {
                let rows: Vec<String> = creds
                    .iter()
                    .map(|c| {
                        format!(
                            r#"{{"id":{},"provider":{},"label":{},"secret_encrypted":{},"updated_at":{}}}"#,
                            json_string(&c.id),
                            json_string(&c.provider),
                            json_string(&c.label),
                            json_opt_string(c.secret_encrypted.as_deref()),
                            c.updated_at
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!(r#"{{"credentials":[{}]}}"#, rows.join(",")))
            }
            Err(ConsoleError::InvalidClientPubkey(m)) => {
                HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &m)
            }
            Err(e) => HttpResponse::error(500, "CONSOLE_ERROR", &e.to_string()),
        }
    }

    fn handle_admin_list_users(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        let mut active_sessions_map: BTreeMap<String, i64> = BTreeMap::new();
        if let Some(ref pg) = self.pg {
            if let Ok(srows) = pg.query(
                "SELECT user_id::text AS uid, COUNT(*) AS cnt FROM identity.sessions                  WHERE revoked_at IS NULL AND expires_at > NOW() GROUP BY user_id",
            ) {
                for sr in &srows {
                    active_sessions_map.insert(sr.get_str("uid"), sr.get_i64("cnt").unwrap_or(0));
                }
            }
        }
        match self.console.admin_list_users(&principal, pubkey_hdr) {
            Ok(users) => {
                let rows: Vec<String> = users
                    .iter()
                    .map(|u| {
                        let role_str = match u.role {
                            Role::Admin => "admin",
                            Role::User => "user",
                        };
                        let status_str = if u.is_active { "active" } else { "disabled" };
                        let active_sess = active_sessions_map.get(&u.id).copied().unwrap_or(0);
                        format!(
                            r#"{{"id":{},"username":{},"display_name":{},"email":{},"status":{},"is_active":{},"role":{},"roles":[{}],"password_key_version":{},"password":{},"password_encrypted":{},"active_sessions":{},"created_at":{},"last_login_at":null}}"#,
                            json_user_id(&u.id),
                            json_string(&u.username),
                            json_string(&u.username),
                            json_string(&u.email),
                            json_string(status_str),
                            u.is_active,
                            json_string(role_str),
                            json_string(role_str),
                            json_string(&format!("v{}", u.password_key_version)),
                            json_opt_string(u.password_encrypted.as_deref()),
                            json_opt_string(u.password_encrypted.as_deref()),
                            active_sess,
                            json_string(&format_unix_iso(u.created_at)),
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(ConsoleError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "admin role required")
            }
            Err(ConsoleError::InvalidClientPubkey(m)) => {
                HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &m)
            }
            Err(e) => HttpResponse::error(500, "ADMIN_ERROR", &e.to_string()),
        }
    }


    fn handle_admin_reveal_password(&self, req: &HttpRequest, user_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        match self
            .console
            .admin_reveal_user_password(&principal, user_id, pubkey_hdr)
        {
            Ok((uid, envelope, key_ver)) => HttpResponse::json(
                200,
                format!(
                    r#"{{"user_id":{},"password_envelope":{},"key_version":{}}}"#,
                    json_string(&uid),
                    json_opt_string(envelope.as_deref()),
                    json_string(&format!("v{}", key_ver)),
                ),
            ),
            Err(ConsoleError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "admin role required")
            }
            Err(ConsoleError::InvalidClientPubkey(m)) => {
                HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &m)
            }
            Err(ConsoleError::NotFound(m)) => HttpResponse::error(404, "NOT_FOUND", &m),
            Err(e) => HttpResponse::error(500, "ADMIN_ERROR", &e.to_string()),
        }
    }

    fn handle_admin_reset_password(&self, req: &HttpRequest, user_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let new_password = json.get_str("new_password").unwrap_or("");
        match self
            .console
            .admin_reset_user_password(&principal, user_id, new_password)
        {
            Ok(revoked) => HttpResponse::json(
                200,
                format!(r#"{{"reset":true,"revoked_sessions":{}}}"#, revoked),
            ),
            Err(ConsoleError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "admin role required")
            }
            Err(e) => HttpResponse::error(400, "RESET_FAILED", &e.to_string()),
        }
    }

    pub(crate) fn handle_list_roles(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let all_users = self.auth.user_store().list_users();
        let roles: Vec<String> = self
            .console
            .list_roles()
            .iter()
            .map(|r| {
                let is_admin = r.name.eq_ignore_ascii_case("admin");
                let role_key = if is_admin { "admin" } else { "member" };
                let member_count = all_users
                    .iter()
                    .filter(|u| (u.role == Role::Admin) == is_admin)
                    .count();
                let perms: Vec<String> = r.permissions.iter().map(|p| json_string(p)).collect();
                format!(
                    r#"{{"role":{},"name":{},"display_name":{},"description":{},"permissions":[{}],"member_count":{}}}"#,
                    json_string(role_key),
                    json_string(&r.name),
                    json_string(&r.name),
                    json_string(&r.description),
                    perms.join(","),
                    member_count,
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", roles.join(",")))
    }

    pub(crate) fn announcement_dto_json(a: &crate::console::Announcement) -> String {
        let created_iso = format_unix_iso(a.created_at);
        format!(
            r#"{{"id":{},"title":{},"content":{},"body":{},"level":"info","published":{},"pinned":{},"created_at":{},"updated_at":{}}}"#,
            json_string(&a.id),
            json_string(&a.title),
            json_string(&a.body),
            json_string(&a.body),
            a.active,
            a.pinned,
            json_string(&created_iso),
            json_string(&created_iso),
        )
    }

    fn handle_stream_replay(&self, req: &HttpRequest, topic: &str) -> HttpResponse {
        let stream_key = match topic {
            "updates" => EventStreamHub::STREAM_SYSTEM_UPDATES.to_string(),
            "config" => {
                if let Err(resp) = self.authenticate(req) {
                    return resp;
                }
                EventStreamHub::STREAM_CONFIG_REFRESH.to_string()
            }
            conv_id => {
                let principal = match self.authenticate(req) {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                if let Err(e) = self.conversations.get_conversation_for_user(
                    conv_id,
                    &principal.user_id,
                    principal.role == Role::Admin,
                ) {
                    let code = if matches!(e, ConversationError::Forbidden) {
                        403
                    } else {
                        404
                    };
                    return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
                }
                EventStreamHub::chat_stream_key(conv_id)
            }
        };
        let last_event_id = req.header("last-event-id");
        match self.streams.replay_as_sse(&stream_key, last_event_id, 200) {
            Ok(sse) => HttpResponse::sse(200, sse),
            Err(e) => HttpResponse::error(400, "INVALID_LAST_EVENT_ID", &e.to_string()),
        }
    }
}

const MAX_CONCURRENT_CONNECTIONS: usize = 256;
const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
const HTTP_READ_TIMEOUT_SECS: u64 = 30;
const HTTP_WRITE_TIMEOUT_SECS: u64 = 600;

struct ConnectionGuard(Arc<AtomicUsize>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn write_http_chunk(stream: &mut TcpStream, data: &str) -> std::io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let header = format!("{:x}\r\n", data.len());
    stream.write_all(header.as_bytes())?;
    stream.write_all(data.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn resolve_live_chat_stream_conv_id(req: &HttpRequest) -> Option<String> {
    if req.method != "POST" {
        return None;
    }
    let path = req.path.split('?').next().unwrap_or(&req.path);
    if path == "/api/chat/stream" {
        let json = parse_json(&req.body).ok()?;
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("")
            .trim();
        if conv_id.is_empty() {
            return None;
        }
        return Some(conv_id.to_string());
    }
    if let Some(rest) = path.strip_prefix("/api/conversations/") {
        let segs: Vec<&str> = rest.split('/').collect();
        if matches!(segs.as_slice(), [conv_id, "messages" | "messages:stream"] if !conv_id.is_empty())
        {
            return Some(segs[0].to_string());
        }
    }
    None
}

fn write_http_response(stream: &mut TcpStream, resp: &HttpResponse) -> std::io::Result<()> {
    let mut extra_hdrs = String::new();
    for (k, v) in &resp.extra_headers {
        extra_hdrs.push_str(k);
        extra_hdrs.push_str(": ");
        extra_hdrs.push_str(v);
        extra_hdrs.push_str("\r\n");
    }
    let body_bytes: &[u8] = match resp.raw_body.as_deref() {
        Some(b) => b,
        None => resp.body.as_bytes(),
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        resp.status,
        HttpResponse::reason_phrase(resp.status),
        resp.content_type,
        body_bytes.len(),
        extra_hdrs,
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body_bytes)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

/// Minimal pure-std HTTP/1.1 blocking server loop for the standalone binary entry point.
pub fn serve_blocking(app: Arc<GatewayApp>) -> std::io::Result<()> {
    let listener = TcpListener::bind(&app.config.gateway_listen_addr)?;
    let active_conns = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        if let Ok(mut stream) = incoming {
            let prev = active_conns.fetch_add(1, Ordering::AcqRel);
            if prev >= MAX_CONCURRENT_CONNECTIONS {
                active_conns.fetch_sub(1, Ordering::AcqRel);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let resp = HttpResponse::error(
                    503,
                    "SERVER_BUSY",
                    "gateway concurrent connection limit reached",
                );
                let _ = write_http_response(&mut stream, &resp);
                continue;
            }
            let app_ref = app.clone();
            let guard = ConnectionGuard(active_conns.clone());
            std::thread::spawn(move || {
                let _guard = guard;
                let _ = handle_tcp_connection(stream, &app_ref);
            });
        }
    }
    Ok(())
}

/// Format a user ID as a JSON integer when numeric (PostgreSQL BIGSERIAL), falling back to JSON string.
pub(crate) fn json_user_id(id: &str) -> String {
    let trimmed = id.trim();
    if !trimmed.is_empty() && trimmed.parse::<i64>().is_ok() {
        trimmed.to_string()
    } else {
        json_string(trimmed)
    }
}

fn read_chunked_body<R: BufRead>(reader: &mut R, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line)? == 0 {
            break;
        }
        let hex = size_line
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex, 16).unwrap_or(0);
        if chunk_len == 0 {
            // Drain trailing headers until empty line
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer)? == 0 {
                    break;
                }
                if trailer.trim_end_matches(&['\r', '\n'][..]).is_empty() {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(chunk_len) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "PAYLOAD_TOO_LARGE",
            ));
        }
        let mut chunk = vec![0u8; chunk_len];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        let mut crlf = String::new();
        let _ = reader.read_line(&mut crlf);
    }
    Ok(out)
}

fn handle_tcp_connection(mut stream: TcpStream, app: &GatewayApp) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(HTTP_READ_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(HTTP_WRITE_TIMEOUT_SECS)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let mut req = HttpRequest::new(parts[0], parts[1]);

    let mut content_length: usize = 0;
    let mut is_chunked = false;
    let mut expect_continue = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key_lc = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key_lc == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key_lc == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            } else if key_lc == "expect" && val.eq_ignore_ascii_case("100-continue") {
                expect_continue = true;
            }
            req.headers.insert(key_lc, val);
        }
    }

    if expect_continue {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = stream.flush();
    }

    if is_chunked {
        match read_chunked_body(&mut reader, MAX_HTTP_BODY_BYTES) {
            Ok(buf) => {
                req.body = String::from_utf8_lossy(&buf).to_string();
            }
            Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
                let resp = HttpResponse::error(
                    413,
                    "PAYLOAD_TOO_LARGE",
                    "request body exceeds gateway limit",
                );
                return write_http_response(&mut stream, &resp);
            }
            Err(err) => return Err(err),
        }
    } else if content_length > MAX_HTTP_BODY_BYTES {
        let resp = HttpResponse::error(
            413,
            "PAYLOAD_TOO_LARGE",
            "request body exceeds gateway limit",
        );
        return write_http_response(&mut stream, &resp);
    } else if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf)?;
        req.body = String::from_utf8_lossy(&buf).to_string();
    }

    if let Some(conv_id) = resolve_live_chat_stream_conv_id(&req) {
        let live_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.handle_stream_message_live(&req, &conv_id, &mut stream)
        }));
        match live_res {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(resp)) => return write_http_response(&mut stream, &resp),
            Err(_) => {
                let resp =
                    HttpResponse::error(500, "INTERNAL_ERROR", "gateway stream handler panicked");
                return write_http_response(&mut stream, &resp);
            }
        }
    }

    let resp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.handle_request(&req)
    })) {
        Ok(r) => r,
        Err(_) => HttpResponse::error(500, "INTERNAL_ERROR", "gateway request handler panicked"),
    };
    if req.path.starts_with("/api/auth/") || resp.status >= 500 {
        eprintln!("[http] {} {} -> {}", req.method, req.path, resp.status);
    }
    write_http_response(&mut stream, &resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{InMemorySessionStore, InMemoryUserStore};
    use crate::console::InMemoryConsoleStore;
    use crate::conversations::InMemoryConversationStore;
    use crate::crypto::{make_test_spki_pubkey_b64, StdCipherEngine};
    use crate::models::InMemoryModelStore;
    use crate::mq::{InMemoryMilvusClient, InMemoryMinioClient};
    use crate::streams::InMemoryRedisStreamBackend;
    use crate::updates::InMemoryReleaseStore;

    fn build_test_app() -> (
        GatewayApp,
        Arc<InMemoryUserStore>,
        Arc<InMemoryRedisStreamBackend>,
        Arc<InMemoryMinioClient>,
        Arc<InMemoryMilvusClient>,
    ) {
        let cfg = GatewayConfig::for_test();
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(
            cfg.active_key_version,
            cfg.app_secret_key.as_bytes(),
        ));
        let redis_backend = Arc::new(InMemoryRedisStreamBackend::new());
        let streams = Arc::new(EventStreamHub::new(redis_backend.clone(), 200));
        let minio = Arc::new(InMemoryMinioClient::new());
        let milvus = Arc::new(InMemoryMilvusClient::new());

        let auth = Arc::new(AuthService::new(
            users.clone(),
            sessions.clone(),
            cipher.clone(),
            cfg.app_secret_key.as_bytes().to_vec(),
            cfg.jwt_ttl_secs,
        ));
        let conversations = Arc::new(ConversationService::new(
            Arc::new(InMemoryConversationStore::new()),
            streams.clone(),
        ));
        let models = Arc::new(ModelService::new(Arc::new(InMemoryModelStore::new())));
        let model_catalog = Arc::new(UserModelCatalogService::new(
            Arc::new(crate::pg_stores::InMemoryModelCatalogStore::new()),
            cipher.clone(),
        ));
        let console = Arc::new(ConsoleService::new(
            Arc::new(InMemoryConsoleStore::new()),
            users.clone(),
            sessions,
            cipher,
            streams.clone(),
        ));
        let updates = Arc::new(UpdateService::new(
            Arc::new(InMemoryReleaseStore::new()),
            streams.clone(),
            cfg.android_webhook_secret.clone(),
        ));

        let app = GatewayApp {
            config: cfg,
            pg: None,
            auth,
            conversations,
            models,
            model_catalog,
            console,
            updates,
            streams,
            minio: minio.clone(),
            milvus: milvus.clone(),
            dependency_probe: None,
            graph_checkpoints: Arc::new(ai_runtime::graph::InMemoryCheckpointStore::default()),
        };
        (app, users, redis_backend, minio, milvus)
    }

    #[test]
    fn health_and_ready_probes_match_deploy_contract() {
        let (app, _users, _redis, minio, _milvus) = build_test_app();

        // GET /health => 200 with status/git_sha/deployed_at
        let h = app.handle_request(&HttpRequest::new("GET", "/health"));
        assert_eq!(h.status, 200);
        let hj = parse_json(&h.body).unwrap();
        assert_eq!(hj.get_str("status"), Some("ok"));
        assert_eq!(hj.get_str("git_sha"), Some("deadbeef1234"));
        assert_eq!(hj.get_str("deployed_at"), Some("2026-12-12T12:00:00Z"));

        // GET /health/ready => 200 all ok
        let r = app.handle_request(&HttpRequest::new("GET", "/health/ready"));
        assert_eq!(r.status, 200);
        let rj = parse_json(&r.body).unwrap();
        assert_eq!(rj.get_str("status"), Some("ok"));
        let checks = rj.get("checks").unwrap();
        assert_eq!(checks.get_str("postgres"), Some("ok"));
        assert_eq!(checks.get_str("redis"), Some("ok"));
        assert_eq!(checks.get_str("minio"), Some("ok"));
        assert_eq!(checks.get_str("milvus"), Some("ok"));

        // Degrade MinIO => 503 degraded
        minio.set_health(Err("connection refused".to_string()));
        let r_deg = app.handle_request(&HttpRequest::new("GET", "/health/ready"));
        assert_eq!(r_deg.status, 503);
        let rj2 = parse_json(&r_deg.body).unwrap();
        assert_eq!(rj2.get_str("status"), Some("degraded"));
        assert!(rj2
            .get("checks")
            .unwrap()
            .get_str("minio")
            .unwrap()
            .contains("connection refused"));
    }

    #[test]
    fn end_to_end_http_auth_sec02_webhook_and_sse_replay() {
        let (app, _, _, _, _) = build_test_app();

        // Register & login admin
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"admin","email":"admin@a.io","password":"AdminPassword1","role":"Admin"}"#),
        );
        assert_eq!(reg.status, 201);

        let login = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPassword1"}"#),
        );
        assert_eq!(login.status, 200);
        let token = parse_json(&login.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer = format!("Bearer {}", token);

        // Save personal credential & verify SEC-02 Fail-Closed + 400 INVALID_CLIENT_PUBKEY
        let save = app.handle_request(
            &HttpRequest::new("POST", "/api/console/credentials")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"provider":"deepseek","label":"Prod","secret":"sk-prod-123"}"#),
        );
        assert_eq!(save.status, 201);

        let no_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer),
        );
        assert_eq!(no_pk.status, 200);
        assert!(no_pk.body.contains(r#""secret_encrypted":null"#));

        let bad_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer)
                .with_header("X-Client-Pubkey", "weak-key"),
        );
        assert_eq!(bad_pk.status, 400);
        assert!(bad_pk.body.contains("INVALID_CLIENT_PUBKEY"));

        let valid_pk = make_test_spki_pubkey_b64(b"http-client");
        let ok_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer)
                .with_header("X-Client-Pubkey", &valid_pk),
        );
        assert_eq!(ok_pk.status, 200);
        assert!(ok_pk.body.contains(r#""secret_encrypted":"enc:v1:"#));

        // Android webhook -> latest -> SSE replay
        let sha = "b".repeat(64);
        let wh = app.handle_request(
            &HttpRequest::new("POST", "/api/updates/android/webhook")
                .with_header("X-Webhook-Secret", "android-webhook-secret-token")
                .with_body(&format!(
                    r#"{{"version":"2.2.0","version_code":220,"download_url":"https://github.com/org/app/releases/download/v2.2.0/app.apk","sha256":"{}","release_notes":"v2.2"}}"#,
                    sha
                )),
        );
        assert_eq!(wh.status, 201);

        let latest = app.handle_request(&HttpRequest::new("GET", "/api/updates/android/latest"));
        assert_eq!(latest.status, 200);
        assert!(latest.body.contains("2.2.0"));

        let sse = app.handle_request(&HttpRequest::new("GET", "/api/streams/updates"));
        assert_eq!(sse.status, 200);
        assert!(sse.content_type.starts_with("text/event-stream"));
        assert!(sse.body.contains("event: android_release"));
    }

    #[test]
    fn p0_security_and_zero_fake_guards() {
        let (app, _, _, _, _) = build_test_app();

        // 1. Public register MUST ignore `"role":"admin"` and force Role::User
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"mallory","email":"m@a.io","password":"UserPassword1","role":"admin"}"#),
        );
        assert_eq!(reg.status, 201);
        let reg_json = parse_json(&reg.body).unwrap();
        assert_eq!(reg_json.get_str("role"), Some("User"));
        let token = reg_json.get_str("access_token").unwrap().to_string();
        let bearer = format!("Bearer {}", token);

        // 2. Non-admin cannot access /api/admin/models or /api/admin/settings
        let admin_models = app.handle_request(
            &HttpRequest::new("GET", "/api/admin/models").with_header("Authorization", &bearer),
        );
        assert_eq!(admin_models.status, 403);
        let admin_settings = app.handle_request(
            &HttpRequest::new("GET", "/api/admin/settings").with_header("Authorization", &bearer),
        );
        assert_eq!(admin_settings.status, 403);

        // 3. ZERO fake voices on /api/voice/voices and /api/voice/config
        let voices = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/voices").with_header("Authorization", &bearer),
        );
        assert_eq!(voices.status, 200);
        assert_eq!(voices.body, "[]");
        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config").with_header("Authorization", &bearer),
        );
        assert_eq!(vcfg.status, 200);
        assert!(!vcfg.body.contains("my_voice"));

        // 4. HITL approval decision must NOT return fake {"ok":true} for unknown approval_id
        let hitl = app.handle_request(
            &HttpRequest::new("POST", "/api/approvals/nonexistent/decision")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"decision":"approved"}"#),
        );
        assert_eq!(hitl.status, 404);

        // 5. SSRF blocked on platform creation (cloud metadata & loopback on non-ollama)
        let ssrf = app.handle_request(
            &HttpRequest::new("POST", "/api/models/platforms/create")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"name":"evil","provider":"custom","base_url":"http://169.254.169.254/latest/meta-data/"}"#),
        );
        assert_eq!(ssrf.status, 400);
        assert!(ssrf.body.contains("INVALID_BASE_URL"));

        // 6. Conversation SSE stream requires auth
        let unauth_stream = app.handle_request(&HttpRequest::new("GET", "/api/streams/conv_000001"));
        assert_eq!(unauth_stream.status, 401);

        // 7. Conversation rename via PATCH /api/conversations/{id}
        let created = app.handle_request(
            &HttpRequest::new("POST", "/api/conversations")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"title":"Old Title"}"#),
        );
        assert_eq!(created.status, 201);
        let cid = parse_json(&created.body).unwrap().get_str("id").unwrap().to_string();
        let renamed = app.handle_request(
            &HttpRequest::new("PATCH", &format!("/api/conversations/{}", cid))
                .with_header("Authorization", &bearer)
                .with_body(r#"{"title":"New Title"}"#),
        );
        assert_eq!(renamed.status, 200);
        assert!(renamed.body.contains("New Title"));
    }

    #[test]
    fn voice_config_includes_all_web_and_android_arrays_and_numeric_user_id() {
        let (app, _, _, _, _) = build_test_app();
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"vuser","email":"vuser@a.io","password":"Password123!"}"#),
        );
        assert_eq!(reg.status, 201);
        let token = parse_json(&reg.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer = format!("Bearer {}", token);

        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config").with_header("Authorization", &bearer),
        );
        assert_eq!(vcfg.status, 200);
        let vj = parse_json(&vcfg.body).unwrap();
        assert!(matches!(vj.get("asr_models"), Some(crate::json::JsonValue::Array(_))));
        assert!(matches!(vj.get("tts_models"), Some(crate::json::JsonValue::Array(_))));
        assert!(matches!(vj.get("system_voices"), Some(crate::json::JsonValue::Array(_))));
        assert!(matches!(vj.get("voices"), Some(crate::json::JsonValue::Array(_))));

        assert_eq!(json_user_id("1"), "1");
        assert_eq!(json_user_id("usr_001"), r#""usr_001""#);

        let mut cursor = std::io::Cursor::new(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n".as_slice());
        let decoded = read_chunked_body(&mut cursor, 1024).unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), "hello world");
    }
}
