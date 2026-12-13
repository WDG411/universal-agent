//! HTTP request/response types, `deploy-contract.md` health & readiness probes,
//! control-plane route dispatcher, and zero-dependency HTTP/1.1 server runner.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use crate::auth::{AuthError, AuthPrincipal, AuthService, Role};
use crate::config::GatewayConfig;
use crate::console::{ConsoleError, ConsoleService};
use crate::conversations::{ComplianceStatus, ConversationError, ConversationService};
use crate::json::{json_opt_string, json_opt_u64, json_string, parse_json};
use crate::models::ModelService;
use crate::mq::{MilvusClient, MinioClient};
use crate::prod_adapters::HttpDependencyProbe;
use crate::streams::EventStreamHub;
use crate::updates::{UpdateError, UpdateService};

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

impl HttpResponse {
    pub fn json(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8".to_string(),
            body,
        }
    }

    pub fn sse(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "text/event-stream; charset=utf-8".to_string(),
            body,
        }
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
            503 => "Service Unavailable",
            _ => "Internal Server Error",
        }
    }
}

/// Aggregated control-plane gateway application.
pub struct GatewayApp {
    pub config: GatewayConfig,
    pub auth: Arc<AuthService>,
    pub conversations: Arc<ConversationService>,
    pub models: Arc<ModelService>,
    pub console: Arc<ConsoleService>,
    pub updates: Arc<UpdateService>,
    pub streams: Arc<EventStreamHub>,
    pub minio: Arc<dyn MinioClient>,
    pub milvus: Arc<dyn MilvusClient>,
    pub dependency_probe: Option<Arc<HttpDependencyProbe>>,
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

    fn authenticate(&self, req: &HttpRequest) -> Result<AuthPrincipal, HttpResponse> {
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
            ("POST", "/api/auth/register") => self.handle_register(req),
            ("POST", "/api/auth/login") => self.handle_login(req),
            ("GET", "/api/auth/me") => self.handle_me(req),
            ("POST", "/api/auth/logout") => self.handle_logout(req),
            ("GET", "/api/conversations") => self.handle_list_conversations(req),
            ("POST", "/api/conversations") => self.handle_create_conversation(req),
            ("GET", "/api/models") | ("GET", "/api/admin/models") => self.handle_list_models(),
            ("GET", "/api/voice/voices") => self.handle_list_voices(),
            ("GET", "/api/knowledge/bases") => HttpResponse::json(200, "[]".to_string()),
            ("GET", "/api/console/credentials") => self.handle_get_credentials(req),
            ("POST", "/api/console/credentials") => self.handle_save_credential(req),
            ("GET", "/api/admin/users") => self.handle_admin_list_users(req),
            ("GET", "/api/admin/roles") => self.handle_list_roles(req),
            ("GET", "/api/announcements") | ("GET", "/api/admin/announcements") => {
                self.handle_list_announcements()
            }
            ("POST", "/api/admin/announcements") => self.handle_create_announcement(req),
            ("POST", "/api/updates/android/webhook")
            | ("POST", "/api/app/android-release/webhook") => self.handle_android_webhook(req),
            ("GET", "/api/updates/android/latest")
            | ("GET", "/api/app/android-release/latest") => self.handle_android_latest(),
            _ => self.handle_dynamic_routes(method, path, req),
        }
    }

    fn handle_dynamic_routes(&self, method: &str, path: &str, req: &HttpRequest) -> HttpResponse {
        if let Some(rest) = path.strip_prefix("/api/conversations/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", [conv_id, "messages"]) => self.handle_list_messages(req, conv_id),
                ("PATCH", [conv_id, "pin"]) => self.handle_pin_conversation(req, conv_id),
                ("PATCH", [conv_id, "compliance"]) => self.handle_update_compliance(req, conv_id),
                ("DELETE", [conv_id]) => self.handle_delete_conversation(req, conv_id),
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(rest) = path.strip_prefix("/api/admin/users/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("POST", [user_id, "reset-password"]) => {
                    self.handle_admin_reset_password(req, user_id)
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

    fn handle_register(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let username = json.get_str("username").unwrap_or("");
        let email = json.get_str("email").unwrap_or("");
        let password = json.get_str("password").unwrap_or("");
        let role = json
            .get_str("role")
            .and_then(Role::parse)
            .unwrap_or(Role::User);

        match self.auth.register(username, email, password, role) {
            Ok(u) => {
                let user_json = Self::user_dto_json(&u);
                if let Ok(resp) = self.auth.login(username, password) {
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

    fn user_dto_json(u: &crate::auth::UserRecord) -> String {
        let role_str = match u.role {
            Role::Admin => "admin",
            Role::User => "member",
        };
        format!(
            r#"{{"id":{},"username":{},"display_name":{},"email":{},"role":{},"is_active":{},"created_at":{}}}"#,
            json_string(&u.id),
            json_string(&u.username),
            json_string(&u.username),
            json_string(&u.email),
            json_string(role_str),
            u.is_active,
            json_string(&u.created_at.to_string())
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
                            json_string(&resp.user_id),
                            json_string(&resp.username),
                            json_string(&resp.username),
                            json_string(resp.role.as_str())
                        )
                    });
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

    fn handle_list_voices(&self) -> HttpResponse {
        HttpResponse::json(
            200,
            r#"[{"id":"my_voice","name":"默认音色 (CosyVoice2)","language":"zh","provider":"cosyvoice2"},{"id":"my_voice_calm","name":"沉稳音色 (CosyVoice2)","language":"zh","provider":"cosyvoice2"}]"#.to_string(),
        )
    }

    fn handle_logout(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        self.auth.logout(&principal.session_id);
        HttpResponse::json(200, r#"{"revoked":true}"#.to_string())
    }

    fn handle_list_conversations(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id);
        let serialized: Vec<String> = items
            .iter()
            .map(|c| {
                format!(
                    r#"{{"id":{},"title":{},"model_id":{},"pinned_at":{},"compliance_status":{},"compliance_version":{},"updated_at":{}}}"#,
                    json_string(&c.id),
                    json_string(&c.title),
                    json_string(&c.model_id),
                    json_opt_u64(c.pinned_at),
                    json_string(c.compliance_status.as_str()),
                    c.compliance_version,
                    c.updated_at
                )
            })
            .collect();
        HttpResponse::json(200, format!(r#"{{"items":[{}]}}"#, serialized.join(",")))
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
        let title = json.get_str("title").unwrap_or("New Conversation");
        let model_id = json.get_str("model_id").unwrap_or("deepseek-v3");
        let c = self
            .conversations
            .create_conversation(&principal.user_id, title, model_id, None);
        HttpResponse::json(
            201,
            format!(
                r#"{{"id":{},"title":{},"model_id":{},"compliance_status":{}}}"#,
                json_string(&c.id),
                json_string(&c.title),
                json_string(&c.model_id),
                json_string(c.compliance_status.as_str())
            ),
        )
    }

    fn handle_pin_conversation(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let pinned = json.get_bool("pinned").unwrap_or(true);
        match self
            .conversations
            .pin_conversation(conv_id, &principal.user_id, pinned, None)
        {
            Ok(c) => HttpResponse::json(
                200,
                format!(
                    r#"{{"id":{},"pinned_at":{}}}"#,
                    json_string(&c.id),
                    json_opt_u64(c.pinned_at)
                ),
            ),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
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
                    r#"{{"id":{},"role":{},"content":{},"created_at":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.role),
                    json_string(&m.content),
                    m.created_at
                )
            })
            .collect();
        HttpResponse::json(200, format!(r#"{{"messages":[{}]}}"#, msgs.join(",")))
    }

    fn handle_list_models(&self) -> HttpResponse {
        let items: Vec<String> = self
            .models
            .list_models(false)
            .iter()
            .map(|m| {
                format!(
                    r#"{{"id":{},"provider":{},"display_name":{},"context_window":{},"daily_token_quota":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.provider),
                    json_string(&m.display_name),
                    m.context_window,
                    m.daily_token_quota
                )
            })
            .collect();
        HttpResponse::json(200, format!(r#"{{"models":[{}]}}"#, items.join(",")))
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
        match self.console.admin_list_users(&principal, pubkey_hdr) {
            Ok(users) => {
                let rows: Vec<String> = users
                    .iter()
                    .map(|u| {
                        format!(
                            r#"{{"id":{},"username":{},"email":{},"role":{},"password_key_version":{},"password_encrypted":{}}}"#,
                            json_string(&u.id),
                            json_string(&u.username),
                            json_string(&u.email),
                            json_string(u.role.as_str()),
                            u.password_key_version,
                            json_opt_string(u.password_encrypted.as_deref()),
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!(r#"{{"users":[{}]}}"#, rows.join(",")))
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

    fn handle_list_roles(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let roles: Vec<String> = self
            .console
            .list_roles()
            .iter()
            .map(|r| {
                format!(
                    r#"{{"name":{},"description":{}}}"#,
                    json_string(&r.name),
                    json_string(&r.description)
                )
            })
            .collect();
        HttpResponse::json(200, format!(r#"{{"roles":[{}]}}"#, roles.join(",")))
    }

    fn handle_list_announcements(&self) -> HttpResponse {
        let anns: Vec<String> = self
            .console
            .list_announcements(true)
            .iter()
            .map(|a| {
                format!(
                    r#"{{"id":{},"title":{},"body":{},"pinned":{}}}"#,
                    json_string(&a.id),
                    json_string(&a.title),
                    json_string(&a.body),
                    a.pinned
                )
            })
            .collect();
        HttpResponse::json(200, format!(r#"{{"announcements":[{}]}}"#, anns.join(",")))
    }

    fn handle_create_announcement(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let title = json.get_str("title").unwrap_or("");
        let body = json.get_str("body").unwrap_or("");
        let pinned = json.get_bool("pinned").unwrap_or(false);
        match self
            .console
            .admin_create_announcement(&principal, title, body, pinned)
        {
            Ok(a) => HttpResponse::json(
                201,
                format!(
                    r#"{{"id":{},"title":{},"pinned":{}}}"#,
                    json_string(&a.id),
                    json_string(&a.title),
                    a.pinned
                ),
            ),
            Err(ConsoleError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "admin role required")
            }
            Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e.to_string()),
        }
    }

    fn handle_android_webhook(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let secret = req.header("x-webhook-secret");
        let version = json.get_str("version").unwrap_or("");
        let version_code = json.get_u64("version_code").unwrap_or(0);
        let download_url = json.get_str("download_url").unwrap_or("");
        let sha256 = json.get_str("sha256").unwrap_or("");
        let release_notes = json.get_str("release_notes").unwrap_or("");

        match self.updates.ingest_android_webhook(
            secret,
            version,
            version_code,
            download_url,
            sha256,
            release_notes,
        ) {
            Ok(rel) => HttpResponse::json(
                201,
                format!(
                    r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{}}}"#,
                    json_string(&rel.version),
                    rel.version_code,
                    json_string(&rel.download_url),
                    json_string(&rel.sha256),
                ),
            ),
            Err(UpdateError::UnauthorizedSecret) => {
                HttpResponse::error(401, "INVALID_WEBHOOK_SECRET", "unauthorized webhook secret")
            }
            Err(UpdateError::UntrustedDownloadUrl(u)) => {
                HttpResponse::error(400, "UNTRUSTED_DOWNLOAD_URL", &u)
            }
            Err(e) => HttpResponse::error(400, "WEBHOOK_ERROR", &e.to_string()),
        }
    }

    fn handle_android_latest(&self) -> HttpResponse {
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

    fn handle_stream_replay(&self, req: &HttpRequest, topic: &str) -> HttpResponse {
        let stream_key = match topic {
            "updates" => EventStreamHub::STREAM_SYSTEM_UPDATES.to_string(),
            "config" => EventStreamHub::STREAM_CONFIG_REFRESH.to_string(),
            conv_id => EventStreamHub::chat_stream_key(conv_id),
        };
        let last_event_id = req.header("last-event-id");
        match self.streams.replay_as_sse(&stream_key, last_event_id, 200) {
            Ok(sse) => HttpResponse::sse(200, sse),
            Err(e) => HttpResponse::error(400, "INVALID_LAST_EVENT_ID", &e.to_string()),
        }
    }
}

/// Minimal pure-std HTTP/1.1 blocking server loop for the standalone binary entry point.
pub fn serve_blocking(app: Arc<GatewayApp>) -> std::io::Result<()> {
    let listener = TcpListener::bind(&app.config.gateway_listen_addr)?;
    for incoming in listener.incoming() {
        if let Ok(stream) = incoming {
            let app_ref = app.clone();
            std::thread::spawn(move || {
                let _ = handle_tcp_connection(stream, &app_ref);
            });
        }
    }
    Ok(())
}

fn handle_tcp_connection(mut stream: TcpStream, app: &GatewayApp) -> std::io::Result<()> {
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
            }
            req.headers.insert(key_lc, val);
        }
    }

    if content_length > 0 && content_length <= 2 * 1024 * 1024 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf)?;
        req.body = String::from_utf8_lossy(&buf).to_string();
    }

    let resp = app.handle_request(&req);
    let raw = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        resp.status,
        HttpResponse::reason_phrase(resp.status),
        resp.content_type,
        resp.body.len(),
        resp.body
    );
    stream.write_all(raw.as_bytes())?;
    stream.flush()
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
            auth,
            conversations,
            models,
            console,
            updates,
            streams,
            minio: minio.clone(),
            milvus: milvus.clone(),
            dependency_probe: None,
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
}
