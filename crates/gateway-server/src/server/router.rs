//! Control-plane route dispatcher (`GatewayApp`).
//! Wire types live in [`crate::http_wire`] and TCP/SSE serving lives in [`crate::http_server`].

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::config::GatewayConfig;
use crate::console::{ConsoleError, ConsoleService};
use crate::conversations::{ConversationError, ConversationService};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::mq::{MilvusClient, MinioClient};
use crate::pg_stores::UserModelCatalogService;
use crate::infra::health_probe::HttpDependencyProbe;
use crate::streams::EventStreamHub;

pub use crate::http_server::serve;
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
    pub model_catalog: Arc<UserModelCatalogService>,
    pub console: Arc<ConsoleService>,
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

        let knowledge_enabled = self.is_api_switch_enabled("knowledge_entry").await;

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
            let (milvus_ok, milvus_json) = if !knowledge_enabled {
                (true, json_string("disabled"))
            } else {
                let res = if probe.milvus_endpoint.is_some() {
                    probe.probe_milvus().await
                } else {
                    self.milvus.health_check().await
                };
                (res.is_ok(), fmt_check(res))
            };
            let rabbitmq = probe.probe_rabbitmq().await;

            let all_ok = pg.is_ok()
                && redis.is_ok()
                && minio.is_ok()
                && milvus_ok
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
                milvus_json,
                fmt_check(rabbitmq),
            );
            return HttpResponse::json(status_code, body);
        }

        let pg = self.auth.user_store().ping().await;
        let redis = self.streams.ping().await;
        let minio = self.minio.health_check().await;
        let (milvus_ok, milvus_json) = if !knowledge_enabled {
            (true, json_string("disabled"))
        } else {
            let res = self.milvus.health_check().await;
            (res.is_ok(), fmt_check(res))
        };

        let all_ok = pg.is_ok() && redis.is_ok() && minio.is_ok() && milvus_ok;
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
            milvus_json,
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

        if path.starts_with("/api/knowledge/") && path != "/api/knowledge/status" {
            if !self.is_api_switch_enabled("knowledge_entry").await {
                return HttpResponse::error(403, "KNOWLEDGE_DISABLED", "知识库功能已被管理员关闭");
            }
        }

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
            ("GET", "/api/knowledge/status") => self.handle_knowledge_status(req).await,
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
            ("GET", "/api/console/tts/engines") => self.handle_console_list_tts_engines(req).await,
            ("POST", "/api/console/tts/switch") => self.handle_console_switch_tts_engine(req).await,
            ("POST", "/api/console/tts/power") => self.handle_console_power_tts_engine(req).await,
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
        if path.starts_with("/api/pstn/") {
            return self.handle_pstn_route(method, path, req).await;
        }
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


