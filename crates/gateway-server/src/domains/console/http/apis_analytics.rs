use std::collections::BTreeMap;

use super::pg_count;
use crate::crypto::unix_now_secs;
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::{extract_query_param, require_admin};
use crate::json::{json_opt_string, json_string, parse_json, JsonValue};
use crate::modules::console_pg;

struct ManagedApiSpec {
    key: &'static str,
    method: &'static str,
    path: &'static str,
    name: &'static str,
    description: &'static str,
    default_enabled: bool,
}

const DEFAULT_MANAGED_APIS: &[ManagedApiSpec] = &[
    ManagedApiSpec {
        key: "auth_register",
        method: "POST",
        path: "/api/auth/register",
        name: "公开用户注册",
        description: "控制是否允许新用户自助注册账号（与系统 registration_enabled 设置同步）。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "auth_send_code",
        method: "POST",
        path: "/api/auth/send-code",
        name: "注册邮箱验证码发送",
        description: "控制是否允许发送注册邮箱验证码。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "knowledge_entry",
        method: "ALL",
        path: "/api/knowledge/*",
        name: "知识库功能入口",
        description: "总控开关：关闭后所有用户无法使用知识库管理与对话检索，并停止本机 Milvus 服务；开启后恢复入口并启动 Milvus。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "knowledge_upload",
        method: "POST",
        path: "/api/knowledge/document-upload",
        name: "知识库文档上传",
        description: "控制是否允许用户上传新的知识库文档。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "voice_sessions",
        method: "POST",
        path: "/api/voice/sessions",
        name: "实时语音通话会话",
        description: "控制是否允许建立 LiveKit 实时语音通话会话。",
        default_enabled: true,
    },
];

impl GatewayApp {
    // ========================================================================
    // 05-Console Managed APIs
    // ========================================================================

    async fn load_managed_api_states(&self) -> (BTreeMap<String, bool>, Option<String>) {
        let mut map = BTreeMap::new();
        let mut updated_iso = None;
        if let Some(ref pg) = self.pg {
            if let Ok(Some(rec)) = console_pg::get_setting(pg, "managed_apis").await {
                if rec.updated_at > 0 {
                    updated_iso = Some(format_unix_iso(rec.updated_at));
                }
                if let Ok(JsonValue::Object(obj)) = parse_json(&rec.value_json) {
                    for (k, v) in obj {
                        if let Some(b) = v.as_bool() {
                            map.insert(k, b);
                        }
                    }
                }
            }
            if let Ok(reg_enabled) = console_pg::is_registration_enabled(pg).await {
                map.insert("auth_register".to_string(), reg_enabled);
            }
        }
        (map, updated_iso)
    }

    pub(crate) async fn handle_console_list_apis(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let (overrides, updated_iso) = self.load_managed_api_states().await;
        let rows: Vec<String> = DEFAULT_MANAGED_APIS
            .iter()
            .map(|spec| {
                let enabled = overrides.get(spec.key).copied().unwrap_or(spec.default_enabled);
                format!(
                    r#"{{"key":{},"method":{},"path":{},"name":{},"description":{},"enabled":{},"updated_at":{}}}"#,
                    json_string(spec.key),
                    json_string(spec.method),
                    json_string(spec.path),
                    json_string(spec.name),
                    json_string(spec.description),
                    enabled,
                    json_opt_string(updated_iso.as_deref()),
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) async fn handle_knowledge_status(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let enabled = self.is_api_switch_enabled("knowledge_entry").await;
        HttpResponse::json(200, format!(r#"{{"enabled":{}}}"#, enabled))
    }

    async fn persist_managed_api_states(
        &self,
        states: &BTreeMap<String, bool>,
        actor_uid: Option<i64>,
    ) -> Option<String> {
        let pg = self.pg.as_ref()?;
        let pairs: Vec<String> = states
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), if *v { "true" } else { "false" }))
            .collect();
        let val_json = format!("{{{}}}", pairs.join(","));
        console_pg::upsert_setting(pg, "managed_apis", &val_json, actor_uid)
            .await
            .ok()
            .map(|rec| format_unix_iso(rec.updated_at))
    }

    pub(crate) async fn handle_console_toggle_api(&self, req: &HttpRequest) -> HttpResponse {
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
        let key = json.get_str("key").unwrap_or("").trim();
        let enabled = match json.get_bool("enabled") {
            Some(b) => b,
            None => return HttpResponse::error(400, "INVALID_REQUEST", "enabled boolean is required"),
        };
        let spec = match DEFAULT_MANAGED_APIS.iter().find(|s| s.key == key) {
            Some(s) => s,
            None => return HttpResponse::error(404, "API_NOT_FOUND", "unknown managed api key"),
        };
        let (prev_states, _) = self.load_managed_api_states().await;
        let mut states = prev_states.clone();
        states.insert(spec.key.to_string(), enabled);
        let actor_uid = principal.user_id.trim().parse::<i64>().ok();
        let milvus_configured = self.config.milvus_endpoint.is_some() || self.milvus_v2.is_some();

        if spec.key == "knowledge_entry" && enabled && milvus_configured {
            if let Err(err) = super::milvus_control::start_milvus_service().await {
                eprintln!("[console-kb] failed to start milvus: {err}");
                return HttpResponse::error(
                    500,
                    "MILVUS_START_FAILED",
                    &format!("启动 Milvus 服务失败: {err}"),
                );
            }
            eprintln!("[console-kb] started milvus service");
        }

        let mut updated_iso = Some(format_unix_iso(unix_now_secs()));
        if let Some(ts) = self.persist_managed_api_states(&states, actor_uid).await {
            updated_iso = Some(ts);
        }

        if spec.key == "knowledge_entry" && !enabled && milvus_configured {
            if let Err(err) = super::milvus_control::stop_milvus_service().await {
                eprintln!("[console-kb] failed to stop milvus: {err}");
                let _ = self.persist_managed_api_states(&prev_states, actor_uid).await;
                return HttpResponse::error(
                    500,
                    "MILVUS_STOP_FAILED",
                    &format!("停止 Milvus 服务失败，已回滚开关状态: {err}"),
                );
            }
            eprintln!("[console-kb] stopped milvus service");
        }

        if spec.key == "auth_register" {
            if let Some(ref pg) = self.pg {
                let _ = console_pg::upsert_setting(
                    pg,
                    "registration_enabled",
                    if enabled { "true" } else { "false" },
                    actor_uid,
                )
                .await;
            }
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"key":{},"method":{},"path":{},"name":{},"description":{},"enabled":{},"updated_at":{}}}"#,
                json_string(spec.key),
                json_string(spec.method),
                json_string(spec.path),
                json_string(spec.name),
                json_string(spec.description),
                enabled,
                json_opt_string(updated_iso.as_deref()),
            ),
        )
    }

    // ========================================================================
    // 06-Console Analytics Dashboard (Real PG Aggregates)
    // ========================================================================

    pub(crate) async fn handle_console_analytics_overview(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let days = extract_query_param(&req.path, "days")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|d| *d == 7 || *d == 14 || *d == 30)
            .unwrap_or(7);
        let generated_at = format_unix_iso(unix_now_secs());
        let redis_connected = self.streams.ping().await.is_ok();

        let (
            total_users,
            active_users,
            active_sessions,
            total_threads,
            total_runs,
            total_kbs,
            total_docs,
            ready_docs,
            processing_docs,
            uploaded_docs,
            failed_docs,
            enabled_mail,
            published_ann,
            total_parent_chunks,
            total_child_chunks,
            total_storage_bytes,
            total_models,
            total_platforms,
            runs_completed,
            runs_interrupted,
            runs_cancelled,
            runs_error,
            runs_running,
            model_kinds_json,
            providers_json,
            top_users_json,
            daily_series_json,
        ) = if let Some(ref pg) = self.pg {
            let tu = pg_count(pg, "SELECT COUNT(*) AS cnt FROM identity.users").await;
            let au = pg_count(pg, "SELECT COUNT(*) AS cnt FROM identity.users WHERE status = 'active'").await;
            let asess = pg_count(
                pg,
                "SELECT COUNT(*) AS cnt FROM identity.sessions WHERE revoked_at IS NULL AND expires_at > NOW()",
            ).await;
            let tth = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.threads").await;
            let truns = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts").await;
            let tkbs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.bases").await;
            let tdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents").await;
            let rdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'ready'").await;
            let pdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'processing'").await;
            let udocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'uploaded'").await;
            let fdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'failed'").await;
            let email = pg_count(pg, "SELECT COUNT(*) AS cnt FROM system.mail_accounts WHERE enabled = true").await;
            let pann = pg_count(pg, "SELECT COUNT(*) AS cnt FROM system.announcements WHERE published = true").await;
            let pchunks = pg_count(pg, "SELECT COALESCE(SUM(parent_chunks), 0)::bigint AS cnt FROM knowledge.documents").await;
            let cchunks = pg_count(pg, "SELECT COALESCE(SUM(child_chunks), 0)::bigint AS cnt FROM knowledge.documents").await;
            let sbytes = pg_count(pg, "SELECT COALESCE(SUM(size_bytes), 0)::bigint AS cnt FROM knowledge.documents").await;
            let tmodels = pg_count(pg, "SELECT COUNT(*) AS cnt FROM model_catalog.models").await;
            let tplats = pg_count(pg, "SELECT COUNT(*) AS cnt FROM model_catalog.platforms").await;
            let rcomp = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts WHERE status = 'completed'").await;
            let rint = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts WHERE status = 'interrupted'").await;
            let rcan = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts WHERE status = 'cancelled'").await;
            let rerr = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts WHERE status = 'error'").await;
            let rrun = pg_count(pg, "SELECT COUNT(*) AS cnt FROM conversation.run_attempts WHERE status = 'running'").await;

            let mk_rows = pg
                .query_params("SELECT kind AS key, COUNT(*) AS cnt FROM model_catalog.models GROUP BY kind ORDER BY cnt DESC", &[])
                .await
                .unwrap_or_default();
            let mk_json: Vec<String> = mk_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"key":{},"count":{}}}"#,
                        json_string(&r.get_str("key")),
                        r.get_i64("cnt").unwrap_or(0)
                    )
                })
                .collect();

            let pr_rows = pg
                .query_params("SELECT provider AS key, COUNT(*) AS cnt FROM model_catalog.platforms GROUP BY provider ORDER BY cnt DESC", &[])
                .await
                .unwrap_or_default();
            let pr_json: Vec<String> = pr_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"key":{},"count":{}}}"#,
                        json_string(&r.get_str("key")),
                        r.get_i64("cnt").unwrap_or(0)
                    )
                })
                .collect();

            let top_rows = pg
                .query_params(
                    "SELECT u.id AS user_id, u.username, \
                     (SELECT COUNT(*) FROM conversation.run_attempts r WHERE r.user_id = u.id) AS run_count, \
                     (SELECT COUNT(*) FROM conversation.threads t WHERE t.user_id = u.id) AS thread_count, \
                     (SELECT COUNT(*) FROM knowledge.bases kb WHERE kb.user_id = u.id) AS kb_count \
                     FROM identity.users u ORDER BY run_count DESC, thread_count DESC LIMIT 10",
                    &[],
                )
                .await
                .unwrap_or_default();
            let top_json: Vec<String> = top_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"user_id":{},"username":{},"run_count":{},"thread_count":{},"kb_count":{}}}"#,
                        r.get_i64("user_id").unwrap_or(0),
                        json_string(&r.get_str("username")),
                        r.get_i64("run_count").unwrap_or(0),
                        r.get_i64("thread_count").unwrap_or(0),
                        r.get_i64("kb_count").unwrap_or(0),
                    )
                })
                .collect();

            let mut metrics = console_pg::list_daily_metrics(pg, days).await.unwrap_or_default();
            metrics.reverse();
            let daily_json: Vec<String> = metrics
                .iter()
                .map(|m| {
                    format!(
                        r#"{{"date":{},"active_users":{},"new_users":{},"chat_runs":{},"chat_runs_completed":{},"chat_runs_failed":{},"documents_uploaded":{},"mail_sent":{},"mail_failed":{},"api_requests":{}}}"#,
                        json_string(&m.metric_date),
                        m.active_users,
                        m.new_users,
                        m.chat_runs,
                        m.chat_runs_completed,
                        m.chat_runs_failed,
                        m.documents_uploaded,
                        m.mail_sent,
                        m.mail_failed,
                        m.api_requests,
                    )
                })
                .collect();

            (
                tu, au, asess, tth, truns, tkbs, tdocs, rdocs, pdocs, udocs, fdocs, email, pann,
                pchunks, cchunks, sbytes, tmodels, tplats, rcomp, rint, rcan, rerr, rrun,
                mk_json.join(","),
                pr_json.join(","),
                top_json.join(","),
                daily_json.join(","),
            )
        } else {
            let users = self.auth.user_store().list_users().await;
            let tu = users.len() as i64;
            let au = users.iter().filter(|u| u.is_active).count() as i64;
            (
                tu, au, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            )
        };

        HttpResponse::json(
            200,
            format!(
                r#"{{"days":{},"generated_at":{},"realtime":{{"online_users_5m":{},"today_dau":{},"today_chat_runs":0,"today_api_requests":0,"active_sessions":{},"redis_connected":{}}},"totals":{{"total_users":{},"active_users":{},"total_threads":{},"total_runs":{},"total_knowledge_bases":{},"total_documents":{},"ready_documents":{},"enabled_mail_accounts":{},"published_announcements":{},"total_parent_chunks":{},"total_child_chunks":{},"total_storage_bytes":{},"total_models":{},"total_platforms":{},"avg_run_duration_ms":0}},"run_status_breakdown":{{"completed":{},"interrupted":{},"cancelled":{},"error":{},"running":{}}},"document_status_breakdown":{{"ready":{},"processing":{},"uploaded":{},"failed":{}}},"model_kind_distribution":[{}],"provider_distribution":[{}],"top_active_users":[{}],"daily_series":[{}]}}"#,
                days,
                json_string(&generated_at),
                active_sessions.min(active_users),
                active_users.min(total_users),
                active_sessions,
                redis_connected,
                total_users,
                active_users,
                total_threads,
                total_runs,
                total_kbs,
                total_docs,
                ready_docs,
                enabled_mail,
                published_ann,
                total_parent_chunks,
                total_child_chunks,
                total_storage_bytes,
                total_models,
                total_platforms,
                runs_completed,
                runs_interrupted,
                runs_cancelled,
                runs_error,
                runs_running,
                ready_docs,
                processing_docs,
                uploaded_docs,
                failed_docs,
                model_kinds_json,
                providers_json,
                top_users_json,
                daily_series_json,
            ),
        )
    }
}
