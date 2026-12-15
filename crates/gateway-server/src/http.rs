//! Control-plane route dispatcher (`GatewayApp`).
//! Wire types live in [`crate::http_wire`] and TCP/SSE serving lives in [`crate::http_server`].

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::config::GatewayConfig;
use crate::console::{ConsoleError, ConsoleService};
use crate::conversations::{ConversationError, ConversationService};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::models::ModelService;
use crate::mq::{MilvusClient, MinioClient};
use crate::pg_stores::UserModelCatalogService;
use crate::prod_adapters::HttpDependencyProbe;
use crate::streams::EventStreamHub;
use crate::updates::UpdateService;

pub use crate::http_server::serve;
#[cfg(test)]
use crate::http_server::read_chunked_body;
pub(crate) use crate::http_wire::{format_unix_iso, json_user_id, send_smtp_verification_email};
pub use crate::http_wire::{HttpRequest, HttpResponse};

/// Aggregated control-plane gateway application.
pub struct GatewayApp {
    pub config: GatewayConfig,
    pub pg: Option<crate::pg::PgClient>,
    pub outbox: Option<crate::infra::pg_outbox::PgOutboxStore>,
    pub redis_pool: Option<crate::infra::redis_pool::RedisPool>,
    pub redis_cache: Arc<crate::infra::redis_pool::RedisCache>,
    pub minio_s3: Option<crate::infra::minio_s3::MinioS3Client>,
    pub milvus_v2: Option<crate::infra::milvus_v2::MilvusV2Client>,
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
    pub graph_checkpoints: Arc<dyn ai_runtime::graph::GraphCheckpointStore>,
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
    pub async fn ready_response(&self) -> HttpResponse {
        let fmt_check = |res: Result<(), String>| -> String {
            match res {
                Ok(()) => json_string("ok"),
                Err(e) => json_string(&format!("error: {}", e)),
            }
        };

        if let Some(ref probe) = self.dependency_probe {
            let pg = if probe.postgres_addr.is_some() {
                probe.probe_postgres().await
            } else {
                self.auth.user_store().ping().await
            };
            let redis = if probe.redis_url.is_some() {
                probe.probe_redis().await
            } else {
                self.streams.ping().await
            };
            let minio = if probe.minio_endpoint.is_some() {
                probe.probe_minio().await
            } else {
                self.minio.health_check().await
            };
            let milvus = if probe.milvus_endpoint.is_some() {
                probe.probe_milvus().await
            } else {
                self.milvus.health_check().await
            };
            let rabbitmq = probe.probe_rabbitmq().await;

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

        let pg = self.auth.user_store().ping().await;
        let redis = self.streams.ping().await;
        let minio = self.minio.health_check().await;
        let milvus = self.milvus.health_check().await;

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

    pub(crate) async fn authenticate(&self, req: &HttpRequest) -> Result<AuthPrincipal, HttpResponse> {
        let token = req
            .bearer_token()
            .ok_or_else(|| HttpResponse::error(401, "UNAUTHORIZED", "missing bearer token"))?;
        self.auth
            .verify_token(token)
            .await
            .map_err(|e| HttpResponse::error(401, "UNAUTHORIZED", &e.to_string()))
    }

    /// Reads admin-configured API switches from PG `system.settings` (`managed_apis` / `api_switches`,
    /// plus `registration_enabled` for `auth_register`). Defaults to `true` when PG or key is absent.
    pub(crate) async fn is_api_switch_enabled(&self, key: &str) -> bool {
        let Some(ref pg) = self.pg else {
            return true;
        };
        let mut enabled = true;
        for setting_key in ["managed_apis", "api_switches"] {
            if let Ok(Some(rec)) = crate::modules::console_pg::get_setting(pg, setting_key).await {
                if let Ok(crate::json::JsonValue::Object(obj)) = parse_json(&rec.value_json) {
                    if let Some(val) = obj.get(key).and_then(|v| v.as_bool()) {
                        enabled = val;
                    }
                }
            }
        }
        if key == "auth_register" {
            if let Ok(false) = crate::modules::console_pg::is_registration_enabled(pg).await {
                enabled = false;
            }
        }
        enabled
    }

    fn api_disabled_response(key: &str) -> HttpResponse {
        HttpResponse::error(
            403,
            "API_DISABLED",
            &format!("接口 {key} 已被管理员关闭"),
        )
    }

    /// Central HTTP route dispatcher.
    pub async fn handle_request(&self, req: &HttpRequest) -> HttpResponse {
        let path = req.path.split('?').next().unwrap_or(req.path.as_str());
        let method = req.method.as_str();

        match (method, path) {
            ("GET", "/health") => self.health_response(),
            ("GET", "/health/ready") => self.ready_response().await,
            ("GET", "/api/auth/registration-status") => self.handle_registration_status().await,
            ("GET", "/api/auth/check-availability") => self.handle_check_availability(req).await,
            ("POST", "/api/auth/send-code")
            | ("POST", "/api/auth/send-email-code")
            | ("POST", "/api/auth/register/code") => {
                if !self.is_api_switch_enabled("auth_send_code").await {
                    return Self::api_disabled_response("auth_send_code");
                }
                self.handle_send_code(req).await
            }
            ("POST", "/api/auth/register") => {
                if !self.is_api_switch_enabled("auth_register").await {
                    return Self::api_disabled_response("auth_register");
                }
                self.handle_register(req).await
            }
            ("POST", "/api/auth/login") => self.handle_login(req).await,
            ("POST", "/api/auth/refresh") => self.handle_auth_refresh(req).await,
            ("GET", "/api/auth/me") => self.handle_me(req).await,
            ("PATCH", "/api/auth/me") => self.handle_update_profile(req).await,
            ("POST", "/api/auth/change-password") => self.handle_change_password(req).await,
            ("POST", "/api/auth/logout") => self.handle_logout(req).await,
            ("GET", "/api/conversations") => self.handle_list_conversations(req).await,
            ("POST", "/api/conversations") => self.handle_create_conversation(req).await,
            ("GET", "/api/models") => self.handle_list_models(req).await,
            ("GET", "/api/admin/models") => self.handle_admin_list_models(req).await,
            ("GET", "/api/models/list") => self.handle_models_console_list(req).await,
            ("GET", "/api/meta/models") => self.handle_meta_models(req).await,
            ("POST", "/api/models/test-connection") => self.handle_test_model_connection(req).await,
            ("POST", "/api/models/platforms/create") => self.handle_platform_create(req).await,
            ("POST", "/api/models/platforms/update") => self.handle_platform_update(req).await,
            ("POST", "/api/models/platforms/delete") => self.handle_platform_delete(req).await,
            ("POST", "/api/models/platforms/import-bailian") => {
                self.handle_import_bailian(req, false).await
            }
            ("POST", "/api/models/platforms/import-bailian-speech") => {
                self.handle_import_bailian(req, true).await
            }
            ("POST", "/api/models/platforms/quotas") => self.handle_bailian_quotas(req).await,
            ("POST", "/api/models/clear-local-voice-profiles") => {
                self.handle_clear_local_voice_profiles(req).await
            }
            ("POST", "/api/models/create") => self.handle_model_create(req).await,
            ("POST", "/api/models/update") => self.handle_model_update(req).await,
            ("POST", "/api/models/delete") => self.handle_model_delete(req).await,
            ("POST", "/api/models/set-role") => self.handle_model_set_role(req).await,
            ("GET", "/api/chat-thread/list") => self.handle_android_chat_thread_list(req).await,
            ("POST", "/api/chat-thread/create") => self.handle_create_conversation(req).await,
            ("POST", "/api/chat-thread/rename") => self.handle_chat_thread_rename(req).await,
            ("POST", "/api/chat-thread/pin") => self.handle_android_chat_thread_pin(req).await,
            ("POST", "/api/chat-thread/delete") => self.handle_android_chat_thread_delete(req).await,
            ("GET", "/api/chat-thread/messages") => self.handle_android_chat_thread_messages(req).await,
            ("GET", "/api/chat-thread/state") => self.handle_chat_thread_state(req).await,
            ("POST", "/api/chat/stream") => self.handle_chat_stream_alias(req).await,
            ("POST", "/api/chat/voice-prepare") => self.handle_voice_prepare(req).await,
            ("POST", "/api/chat/voice-commit") => self.handle_voice_commit(req).await,
            ("GET", "/api/chat/events") => self.handle_chat_events_sse(req).await,
            ("POST", "/api/chat/resume") => self.handle_chat_resume(req).await,
            ("GET", "/api/voice/voices") => self.handle_list_voices_real(req).await,
            ("POST", "/api/voice/sessions")
            | ("POST", "/api/voice/session")
            | ("POST", "/api/voice/webrtc/session") => {
                if !self.is_api_switch_enabled("voice_sessions").await {
                    return Self::api_disabled_response("voice_sessions");
                }
                self.handle_create_voice_session_real(req).await
            }
            ("POST", "/api/voice/delete") => self.handle_voice_delete(req).await,
            ("GET", "/api/voice/config") => self.handle_android_voice_config_real(req).await,
            ("POST", "/api/voice/preview") => self.handle_voice_preview(req).await,
            ("POST", "/api/voice/barge-in")
            | ("POST", "/api/voice/enroll")
            | ("POST", "/api/voice/import-onnx")
            | ("POST", "/api/voice/chat/stream") => self.handle_voice_compat_endpoint(req).await,
            ("GET", "/api/voice/asr-model/info")
            | ("GET", "/api/voice/asr-model/download")
            | ("GET", "/api/voice/asr-model/streaming-zipformer/download") => {
                self.handle_voice_asr_model(req).await
            }
            ("GET", "/api/knowledge/bases") => self.handle_knowledge_list_aligned(req).await,
            ("POST", "/api/knowledge/bases") | ("POST", "/api/knowledge/create") => {
                self.handle_knowledge_create_aligned(req).await
            }
            ("GET", "/api/knowledge/list") => self.handle_knowledge_list_aligned(req).await,
            ("POST", "/api/knowledge/update") => self.handle_knowledge_update(req).await,
            ("POST", "/api/knowledge/update-config") => self.handle_knowledge_update_config(req).await,
            ("POST", "/api/knowledge/delete") => self.handle_knowledge_delete_post(req).await,
            ("POST", "/api/knowledge/document-upload") => {
                if !self.is_api_switch_enabled("knowledge_upload").await {
                    return Self::api_disabled_response("knowledge_upload");
                }
                self.handle_knowledge_doc_upload(req).await
            }
            ("POST", "/api/knowledge/document-toggle") => self.handle_knowledge_doc_toggle(req).await,
            ("POST", "/api/knowledge/document-delete") => {
                self.handle_knowledge_doc_delete_post(req).await
            }
            ("POST", "/api/knowledge/document-ingest")
            | ("POST", "/api/knowledge/document-retry") => {
                self.handle_knowledge_doc_ingest_or_retry(req).await
            }
            ("POST", "/api/knowledge/document-recommend-chunking") => {
                self.handle_knowledge_recommend_chunking(req).await
            }
            ("POST", "/api/knowledge/retrieve") => self.handle_knowledge_retrieve(req).await,
            ("GET", "/api/knowledge/events") => self.handle_knowledge_events_sse(req).await,
            ("GET", "/api/knowledge/settings") => self.handle_get_knowledge_settings(req).await,
            ("POST", "/api/knowledge/settings") => self.handle_update_knowledge_settings(req).await,
            ("GET", "/api/console/credentials") => self.handle_get_credentials(req).await,
            ("POST", "/api/console/credentials") => self.handle_save_credential(req).await,
            ("GET", "/api/admin/users") | ("GET", "/api/console/users") => {
                self.handle_admin_list_users(req).await
            }
            ("POST", "/api/console/users/update") => self.handle_console_user_update(req).await,
            ("POST", "/api/console/users/set-status") => self.handle_console_user_set_status(req).await,
            ("POST", "/api/console/users/revoke-sessions") => {
                self.handle_console_user_revoke_sessions(req).await
            }
            ("POST", "/api/console/users/delete") => self.handle_console_user_delete(req).await,
            ("GET", "/api/admin/roles") | ("GET", "/api/console/roles") => {
                self.handle_console_list_roles_pg(req).await
            }
            ("GET", "/api/console/permissions") => self.handle_console_list_permissions(req).await,
            ("POST", "/api/console/roles/create") => self.handle_console_create_role(req).await,
            ("POST", "/api/console/roles/update") => self.handle_console_update_role(req).await,
            ("POST", "/api/console/roles/delete") => self.handle_console_delete_role(req).await,
            ("GET", "/api/announcements") | ("GET", "/api/announcements/active") => {
                self.handle_list_public_announcements().await
            }
            ("GET", "/api/admin/announcements") | ("GET", "/api/console/announcements") => {
                self.handle_admin_list_announcements(req).await
            }
            ("POST", "/api/admin/announcements") | ("POST", "/api/console/announcements/create") => {
                self.handle_admin_create_announcement_pg(req).await
            }
            ("POST", "/api/console/announcements/update")
            | ("POST", "/api/console/announcements/toggle") => {
                self.handle_console_announcement_update_post(req).await
            }
            ("POST", "/api/console/announcements/delete") => {
                self.handle_console_announcement_delete_post(req).await
            }
            ("GET", "/api/admin/settings") => self.handle_admin_get_settings(req).await,
            ("PATCH", "/api/admin/settings") => self.handle_admin_patch_settings(req).await,
            ("GET", "/api/admin/mail-accounts") | ("GET", "/api/console/mail-accounts") => {
                self.handle_console_list_mail_accounts_aligned(req).await
            }
            ("POST", "/api/admin/mail-accounts") | ("POST", "/api/console/mail-accounts/create") => {
                self.handle_admin_create_mail_account(req).await
            }
            ("POST", "/api/console/mail-accounts/update") => self.handle_console_mail_update(req).await,
            ("POST", "/api/console/mail-accounts/toggle") => self.handle_console_mail_toggle(req).await,
            ("POST", "/api/console/mail-accounts/delete") => {
                self.handle_console_mail_delete_post(req).await
            }
            ("POST", "/api/console/mail-accounts/test") => self.handle_console_mail_test(req).await,
            ("GET", "/api/console/prompts") => self.handle_console_list_prompts(req).await,
            ("POST", "/api/console/prompts/update") => self.handle_console_update_prompt(req).await,
            ("POST", "/api/console/prompts/reset") => self.handle_console_reset_prompt(req).await,
            ("GET", "/api/console/apis") => self.handle_console_list_apis(req).await,
            ("POST", "/api/console/apis/toggle") => self.handle_console_toggle_api(req).await,
            ("GET", "/api/console/analytics/overview") => {
                self.handle_console_analytics_overview(req).await
            }
            ("POST", "/api/updates/android/webhook")
            | ("POST", "/api/app/android-release/webhook") => self.handle_android_webhook_real(req).await,
            ("GET", "/api/updates/android/latest")
            | ("GET", "/api/app/android-release/latest") => self.handle_android_latest_real(req).await,
            _ => self.handle_dynamic_routes(method, path, req).await,
        }
    }

    async fn handle_dynamic_routes(&self, method: &str, path: &str, req: &HttpRequest) -> HttpResponse {
        if let Some(rest) = path.strip_prefix("/api/conversations/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", [conv_id, "messages"]) => self.handle_list_messages(req, conv_id).await,
                ("POST", [conv_id, "messages"]) | ("POST", [conv_id, "messages:stream"]) => {
                    self.handle_stream_message(req, conv_id).await
                }
                ("PATCH", [conv_id]) | ("PATCH", [conv_id, "pin"]) => {
                    self.handle_patch_conversation(req, conv_id).await
                }
                ("PATCH", [conv_id, "compliance"]) => self.handle_update_compliance(req, conv_id).await,
                ("DELETE", [conv_id]) => self.handle_delete_conversation(req, conv_id).await,
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(rest) = path.strip_prefix("/api/approvals/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("POST", [approval_id, "decision"]) => {
                    self.handle_approval_decision(req, approval_id).await
                }
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(rest) = path.strip_prefix("/api/admin/users/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", [user_id, "password"]) => self.handle_admin_reveal_password(req, user_id).await,
                ("POST", [user_id, "reset-password"]) => {
                    self.handle_admin_reset_password(req, user_id).await
                }
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(model_id) = path.strip_prefix("/api/admin/models/") {
            if method == "PATCH" && !model_id.is_empty() && !model_id.contains('/') {
                self.handle_admin_toggle_model(req, model_id).await
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(ann_id) = path.strip_prefix("/api/admin/announcements/") {
            if !ann_id.is_empty() && !ann_id.contains('/') {
                match method {
                    "PATCH" => self.handle_admin_update_announcement_pg(req, ann_id).await,
                    "DELETE" => self.handle_admin_delete_announcement_pg(req, ann_id).await,
                    _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
                }
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(acc_id) = path.strip_prefix("/api/admin/mail-accounts/") {
            if method == "DELETE" && !acc_id.is_empty() && !acc_id.contains('/') {
                self.handle_admin_delete_mail_account(req, acc_id).await
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else if let Some(rest) = path.strip_prefix("/api/knowledge/bases/") {
            let segs: Vec<&str> = rest.split('/').collect();
            match (method, segs.as_slice()) {
                ("DELETE", [kb_id]) => self.handle_delete_knowledge_base(req, kb_id).await,
                ("GET", [kb_id, "documents"]) => self.handle_list_knowledge_documents(req, kb_id).await,
                ("DELETE", [kb_id, "documents", doc_id]) => {
                    self.handle_delete_knowledge_document(req, kb_id, doc_id).await
                }
                ("POST", [kb_id, "search"]) => self.handle_knowledge_base_search(req, kb_id).await,
                _ => HttpResponse::error(404, "NOT_FOUND", "route not found"),
            }
        } else if let Some(topic) = path.strip_prefix("/api/streams/") {
            if method == "GET" && !topic.is_empty() {
                self.handle_stream_replay(req, topic).await
            } else {
                HttpResponse::error(404, "NOT_FOUND", "route not found")
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "route not found")
        }
    }

    async fn handle_admin_list_users(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        let mut active_sessions_map: BTreeMap<String, i64> = BTreeMap::new();
        if let Some(ref pg) = self.pg {
            if let Ok(srows) = pg.query_params(
                "SELECT user_id::text AS uid, COUNT(*) AS cnt FROM identity.sessions \
                 WHERE revoked_at IS NULL AND expires_at > NOW() GROUP BY user_id",
                &[],
            ).await {
                for sr in &srows {
                    active_sessions_map.insert(sr.get_str("uid"), sr.get_i64("cnt").unwrap_or(0));
                }
            }
        }
        match self.console.admin_list_users(&principal, pubkey_hdr).await {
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


    async fn handle_admin_reveal_password(&self, req: &HttpRequest, user_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        match self
            .console
            .admin_reveal_user_password(&principal, user_id, pubkey_hdr)
            .await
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

    async fn handle_admin_reset_password(&self, req: &HttpRequest, user_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
            .await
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

    pub(crate) async fn handle_list_roles(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let all_users = self.auth.user_store().list_users().await;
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

    async fn handle_stream_replay(&self, req: &HttpRequest, topic: &str) -> HttpResponse {
        let stream_key = match topic {
            "updates" => EventStreamHub::STREAM_SYSTEM_UPDATES.to_string(),
            "config" => {
                if let Err(resp) = self.authenticate(req).await {
                    return resp;
                }
                EventStreamHub::STREAM_CONFIG_REFRESH.to_string()
            }
            conv_id => {
                let principal = match self.authenticate(req).await {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                if let Err(e) = self.conversations.get_conversation_for_user(
                    conv_id,
                    &principal.user_id,
                    principal.role == Role::Admin,
                ).await {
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
        match self.streams.replay_as_sse(&stream_key, last_event_id, 200).await {
            Ok(sse) => HttpResponse::sse(200, sse),
            Err(e) => HttpResponse::error(400, "INVALID_LAST_EVENT_ID", &e.to_string()),
        }
    }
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
            outbox: None,
            redis_pool: None,
            redis_cache: Arc::new(crate::infra::redis_pool::RedisCache::new(None)),
            minio_s3: None,
            milvus_v2: None,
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

    #[tokio::test]
    async fn health_and_ready_probes_match_deploy_contract() {
        let (app, _users, _redis, minio, _milvus) = build_test_app();

        // GET /health => 200 with status/git_sha/deployed_at
        let h = app.handle_request(&HttpRequest::new("GET", "/health")).await;
        assert_eq!(h.status, 200);
        let hj = parse_json(&h.body).unwrap();
        assert_eq!(hj.get_str("status"), Some("ok"));
        assert_eq!(hj.get_str("git_sha"), Some("deadbeef1234"));
        assert_eq!(hj.get_str("deployed_at"), Some("2026-12-12T12:00:00Z"));

        // GET /health/ready => 200 all ok
        let r = app.handle_request(&HttpRequest::new("GET", "/health/ready")).await;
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
        let r_deg = app.handle_request(&HttpRequest::new("GET", "/health/ready")).await;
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

    #[tokio::test]
    async fn end_to_end_http_auth_sec02_webhook_and_sse_replay() {
        let (app, _, _, _, _) = build_test_app();

        // Register & login admin
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"admin","email":"admin@a.io","password":"AdminPassword1","role":"Admin"}"#),
        ).await;
        assert_eq!(reg.status, 201);

        let login = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPassword1"}"#),
        ).await;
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
        ).await;
        assert_eq!(save.status, 201);

        let no_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer),
        ).await;
        assert_eq!(no_pk.status, 200);
        assert!(no_pk.body.contains(r#""secret_encrypted":null"#));

        let bad_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer)
                .with_header("X-Client-Pubkey", "weak-key"),
        ).await;
        assert_eq!(bad_pk.status, 400);
        assert!(bad_pk.body.contains("INVALID_CLIENT_PUBKEY"));

        let valid_pk = make_test_spki_pubkey_b64(b"http-client");
        let ok_pk = app.handle_request(
            &HttpRequest::new("GET", "/api/console/credentials")
                .with_header("Authorization", &bearer)
                .with_header("X-Client-Pubkey", &valid_pk),
        ).await;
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
        ).await;
        assert_eq!(wh.status, 201);

        let latest = app.handle_request(&HttpRequest::new("GET", "/api/updates/android/latest")).await;
        assert_eq!(latest.status, 200);
        assert!(latest.body.contains("2.2.0"));

        let sse = app.handle_request(&HttpRequest::new("GET", "/api/streams/updates")).await;
        assert_eq!(sse.status, 200);
        assert!(sse.content_type.starts_with("text/event-stream"));
        assert!(sse.body.contains("event: android_release"));
    }

    #[tokio::test]
    async fn p0_security_and_zero_fake_guards() {
        let (app, _, _, _, _) = build_test_app();

        // 1. Public register MUST ignore `"role":"admin"` and force Role::User
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"mallory","email":"m@a.io","password":"UserPassword1","role":"admin"}"#),
        ).await;
        assert_eq!(reg.status, 201);
        let reg_json = parse_json(&reg.body).unwrap();
        assert_eq!(reg_json.get_str("role"), Some("User"));
        let token = reg_json.get_str("access_token").unwrap().to_string();
        let bearer = format!("Bearer {}", token);

        // 2. Non-admin cannot access /api/admin/models or /api/admin/settings
        let admin_models = app.handle_request(
            &HttpRequest::new("GET", "/api/admin/models").with_header("Authorization", &bearer),
        ).await;
        assert_eq!(admin_models.status, 403);
        let admin_settings = app.handle_request(
            &HttpRequest::new("GET", "/api/admin/settings").with_header("Authorization", &bearer),
        ).await;
        assert_eq!(admin_settings.status, 403);

        // 3. ZERO fake voices on /api/voice/voices and /api/voice/config
        let voices = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/voices").with_header("Authorization", &bearer),
        ).await;
        assert_eq!(voices.status, 200);
        assert_eq!(voices.body, "[]");
        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config").with_header("Authorization", &bearer),
        ).await;
        assert_eq!(vcfg.status, 200);
        assert!(!vcfg.body.contains("my_voice"));

        // 4. HITL approval decision must NOT return fake {"ok":true} for unknown approval_id
        let hitl = app.handle_request(
            &HttpRequest::new("POST", "/api/approvals/nonexistent/decision")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"decision":"approved"}"#),
        ).await;
        assert_eq!(hitl.status, 404);

        // 5. SSRF blocked on platform creation (cloud metadata & loopback on non-ollama)
        let ssrf = app.handle_request(
            &HttpRequest::new("POST", "/api/models/platforms/create")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"name":"evil","provider":"custom","base_url":"http://169.254.169.254/latest/meta-data/"}"#),
        ).await;
        assert_eq!(ssrf.status, 400);
        assert!(ssrf.body.contains("INVALID_BASE_URL"));

        // 6. Conversation SSE stream requires auth
        let unauth_stream = app.handle_request(&HttpRequest::new("GET", "/api/streams/conv_000001")).await;
        assert_eq!(unauth_stream.status, 401);

        // 7. Conversation rename via PATCH /api/conversations/{id}
        let created = app.handle_request(
            &HttpRequest::new("POST", "/api/conversations")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"title":"Old Title"}"#),
        ).await;
        assert_eq!(created.status, 201);
        let cid = parse_json(&created.body).unwrap().get_str("id").unwrap().to_string();
        let renamed = app.handle_request(
            &HttpRequest::new("PATCH", &format!("/api/conversations/{}", cid))
                .with_header("Authorization", &bearer)
                .with_body(r#"{"title":"New Title"}"#),
        ).await;
        assert_eq!(renamed.status, 200);
        assert!(renamed.body.contains("New Title"));
    }

    #[tokio::test]
    async fn voice_config_includes_all_web_and_android_arrays_and_numeric_user_id() {
        let (app, _, _, _, _) = build_test_app();
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"vuser","email":"vuser@a.io","password":"Password123!"}"#),
        ).await;
        assert_eq!(reg.status, 201);
        let token = parse_json(&reg.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer = format!("Bearer {}", token);

        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config").with_header("Authorization", &bearer),
        ).await;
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

    #[tokio::test]
    async fn change_password_requires_valid_old_password_and_revokes_sessions() {
        let (app, _, _, _, _) = build_test_app();
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"pwuser","email":"pw@a.io","password":"OldPassword1!"}"#),
        ).await;
        assert_eq!(reg.status, 201);
        let token = parse_json(&reg.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer = format!("Bearer {}", token);

        // Missing or empty old_password must be rejected with 400
        let empty_old = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/change-password")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"old_password":"","new_password":"NewPassword123!"}"#),
        ).await;
        assert_eq!(empty_old.status, 400);

        let missing_old = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/change-password")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"new_password":"NewPassword123!"}"#),
        ).await;
        assert_eq!(missing_old.status, 400);

        // Wrong old_password must be rejected with 401
        let wrong_old = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/change-password")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"old_password":"WrongPassword1!","new_password":"NewPassword123!"}"#),
        ).await;
        assert_eq!(wrong_old.status, 401);

        // Correct old_password succeeds and revokes existing session tokens
        let ok_change = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/change-password")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"old_password":"OldPassword1!","new_password":"NewPassword123!"}"#),
        ).await;
        assert_eq!(ok_change.status, 200);

        // Old token must now be rejected
        let me_after = app.handle_request(
            &HttpRequest::new("GET", "/api/auth/me").with_header("Authorization", &bearer),
        ).await;
        assert_eq!(me_after.status, 401);
    }

    #[tokio::test]
    async fn knowledge_base_search_requires_auth() {
        let (app, _, _, _, _) = build_test_app();

        // Unauthenticated search must return 401
        let unauth = app.handle_request(
            &HttpRequest::new("POST", "/api/knowledge/bases/kb_1/search")
                .with_body(r#"{"query":"secret"}"#),
        ).await;
        assert_eq!(unauth.status, 401);

        // Authenticated search succeeds
        let reg = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/register")
                .with_body(r#"{"username":"kbuser","email":"kb@a.io","password":"Password123!"}"#),
        ).await;
        assert_eq!(reg.status, 201);
        let token = parse_json(&reg.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer = format!("Bearer {}", token);

        let authed = app.handle_request(
            &HttpRequest::new("POST", "/api/knowledge/bases/kb_1/search")
                .with_header("Authorization", &bearer)
                .with_body(r#"{"query":"hello"}"#),
        ).await;
        assert_eq!(authed.status, 200);
    }
}
