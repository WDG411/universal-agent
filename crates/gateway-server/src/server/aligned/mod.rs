//! Aligned business-domain HTTP handlers (auth, chat, voice) and shared alignment helpers.
//! Console admin and knowledge base handlers live in `http_console_admin` and `http_knowledge`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json, JsonValue};
use crate::modules::{auth_pg::PgRefreshSessionStore, console_pg};

pub use crate::http_console_admin::ALL_ADMIN_PERMISSIONS;
use crate::http_console_admin::pg_count_params;

pub(crate) fn parse_pg_uid(user_id: &str) -> Result<i64, HttpResponse> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id"))
}

pub(crate) fn require_admin(principal: &AuthPrincipal) -> Result<(), HttpResponse> {
    if AuthService::require_role(principal, Role::Admin).is_err() {
        return Err(HttpResponse::error(403, "FORBIDDEN", "admin role required"));
    }
    Ok(())
}

pub(crate) fn extract_query_param(path: &str, key: &str) -> Option<String> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub(crate) fn serialize_json_value(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        JsonValue::Number(n) => {
            if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                format!("{}", *n as i64)
            } else {
                format!("{}", n)
            }
        }
        JsonValue::String(s) => json_string(s),
        JsonValue::Array(arr) => {
            let items: Vec<String> = arr.iter().map(serialize_json_value).collect();
            format!("[{}]", items.join(","))
        }
        JsonValue::Object(map) => {
            let pairs: Vec<String> = map
                .iter()
                .map(|(k, val)| format!("{}:{}", json_string(k), serialize_json_value(val)))
                .collect();
            format!("{{{}}}", pairs.join(","))
        }
    }
}


impl GatewayApp {
    // ========================================================================
    // 01-Auth Alignment: Registration Status, Availability Check, Refresh
    // ========================================================================

    pub(crate) async fn handle_registration_status(&self) -> HttpResponse {
        let enabled = if let Some(ref pg) = self.pg {
            console_pg::is_registration_enabled(pg).await.unwrap_or(true)
        } else {
            true
        };
        HttpResponse::json(200, format!(r#"{{"registration_enabled":{}}}"#, enabled))
    }

    pub(crate) async fn handle_check_availability(&self, req: &HttpRequest) -> HttpResponse {
        let username = extract_query_param(&req.path, "username")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let email = extract_query_param(&req.path, "email")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let username_available: Option<bool> = if let Some(u) = username.as_deref() {
            Some(if let Some(ref pg) = self.pg {
                pg_count_params(
                    pg,
                    "SELECT COUNT(*) AS cnt FROM identity.users WHERE LOWER(username) = LOWER($1)",
                    &[&u],
                ).await == 0
            } else {
                self.auth.user_store().find_by_identifier(u).await.is_none()
            })
        } else {
            None
        };

        let email_available: Option<bool> = if let Some(e) = email.as_deref() {
            Some(if let Some(ref pg) = self.pg {
                pg_count_params(
                    pg,
                    "SELECT COUNT(*) AS cnt FROM identity.users WHERE LOWER(email) = LOWER($1)",
                    &[&e],
                ).await == 0
            } else {
                self.auth.user_store().find_by_identifier(e).await.is_none()
            })
        } else {
            None
        };

        let fmt_opt_bool = |v: Option<bool>| match v {
            Some(true) => "true",
            Some(false) => "false",
            None => "null",
        };
        HttpResponse::json(
            200,
            format!(
                r#"{{"username_available":{},"email_available":{}}}"#,
                fmt_opt_bool(username_available),
                fmt_opt_bool(email_available),
            ),
        )
    }

    pub(crate) async fn handle_auth_refresh(&self, req: &HttpRequest) -> HttpResponse {
        let raw_cookie = req.extract_cookie("agent_refresh").or_else(|| {
            parse_json(&req.body)
                .ok()
                .and_then(|j| j.get_str("refresh_token").map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
        });
        let old_raw = match raw_cookie {
            Some(v) => v,
            None => {
                return HttpResponse::error(401, "REFRESH_REQUIRED", "session expired, please sign in again")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };
        let ttl = Self::refresh_cookie_ttl_secs();
        let old_hash = crate::modules::auth_pg::hash_refresh_token(&old_raw);
        let new_raw = self.auth.generate_refresh_token();
        let new_hash = crate::modules::auth_pg::hash_refresh_token(&new_raw);

        let rotated: Result<(String, String), String> = if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            store
                .rotate_refresh_token(&old_hash, &new_hash, ttl)
                .await
                .map(|r| (r.session_id, r.user_id))
        } else {
            self.auth.rotate_redis_refresh_token(&old_hash, &new_hash, ttl).await
        };

        let (session_id, user_id) = match rotated {
            Ok(pair) => pair,
            Err(code) => {
                return HttpResponse::error(401, &code, "refresh session invalid or expired")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };

        let user = match self.auth.user_store().find_by_id(&user_id).await {
            Some(u) if u.is_active => u,
            _ => {
                return HttpResponse::error(401, "USER_DISABLED", "account is inactive or missing")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };

        let resp = self
            .auth
            .issue_access_token_for_user(&user, Some(&session_id))
            .await;
        let user_json = Self::user_dto_json(&user);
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
                user_json,
            ),
        )
        .with_header("Set-Cookie", Self::format_refresh_set_cookie(&new_raw, ttl))
        .with_header("Cache-Control", "no-store".to_string())
    }

    // ========================================================================
    // 02-Conversations Alignment: Rename, State, /api/chat/stream
    // ========================================================================

    pub(crate) async fn handle_chat_thread_rename(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_patch_conversation(req, conv_id).await
    }

    pub(crate) async fn handle_chat_thread_state(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let thread_id = extract_query_param(&req.path, "thread_id").unwrap_or_default();
        if thread_id.is_empty() {
            return HttpResponse::error(400, "INVALID_THREAD_ID", "thread_id is required");
        }
        let is_admin = principal.role == Role::Admin;
        if let Err(e) = self.conversations.get_conversation_for_user(
            &thread_id,
            &principal.user_id,
            is_admin,
        ).await {
            let code = if matches!(e, crate::conversations::ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
        }
        if let Some(snap) = ai_runtime::graph::GraphCheckpointStore::get_latest(
            self.graph_checkpoints.as_ref(),
            &thread_id,
        )
        .await {
            return HttpResponse::json(200, snap.to_state_response_json());
        }
        let messages = self.conversations.get_messages(&thread_id).await;
        let last_role = messages.last().map(|m| m.role.as_str()).unwrap_or("none");
        HttpResponse::json(
            200,
            format!(
                r#"{{"thread_id":{},"next_nodes":[],"checkpoint_id":null,"values":{{"status":"idle","message_count":{},"last_role":{},"visited_nodes":[]}}}}"#,
                json_string(&thread_id),
                messages.len(),
                json_string(last_role),
            ),
        )
    }

    pub(crate) async fn handle_chat_stream_alias(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("");
        if conv_id.is_empty() {
            return HttpResponse::error(400, "INVALID_THREAD_ID", "thread_id is required");
        }
        self.handle_stream_message(req, conv_id).await
    }

    pub(crate) async fn handle_chat_events_sse(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        HttpResponse::sse(200, "event: ready\ndata: {\"status\":\"connected\"}\n\n".to_string())
    }

    pub(crate) async fn handle_chat_resume(&self, req: &HttpRequest) -> HttpResponse {
        let (tx, mut rx) =
            tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(64);
        let producer = self.handle_chat_resume_live(req, tx);
        let collector = async move {
            let mut out = String::new();
            while let Some(item) = rx.recv().await {
                if let Ok(chunk) = item {
                    out.push_str(&String::from_utf8_lossy(&chunk));
                }
            }
            out
        };
        let (res, sse_body) = tokio::join!(producer, collector);
        match res {
            Ok(()) => HttpResponse::sse(200, sse_body),
            Err(err_resp) => err_resp,
        }
    }

    /// True live SSE streaming handler for `POST /api/chat/resume`.
    /// Accepts both the Web/Android object format (`decision: { action, data, reason }`) and the
    /// legacy flat string format (`decision: "approved" | "rejected"`), updates
    /// `conversation.hitl_requests` atomically, emits `approval_resolved`, and streams the
    /// continuation turn via `handle_stream_message_live`.
    pub(crate) async fn handle_chat_resume_live(
        &self,
        req: &HttpRequest,
        tx: tokio::sync::mpsc::Sender<Result<axum::body::Bytes, std::io::Error>>,
    ) -> Result<(), HttpResponse> {
        use crate::modules::conversations_pg::{
            HitlDecisionStatus, PgRunTrackingStore, PgStoreError,
        };

        let principal = self.authenticate(req).await?;
        let json = parse_json(&req.body)
            .map_err(|e| HttpResponse::error(400, "INVALID_JSON", &e.to_string()))?;
        let interrupt_id = json
            .get_str("interrupt_id")
            .or_else(|| json.get_str("approval_id"))
            .unwrap_or("")
            .trim()
            .to_string();
        if interrupt_id.is_empty() {
            return Err(HttpResponse::error(
                400,
                "MISSING_INTERRUPT_ID",
                "interrupt_id is required",
            ));
        }

        // Parse either `decision: { action, data, reason }` or flat `decision: "approved"|"rejected"`.
        let mut action_str = String::new();
        let mut comment: Option<String> = json
            .get_str("comment")
            .or_else(|| json.get_str("reason"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mut data_summary: Option<String> = None;

        if let Some(dec_val) = json.get("decision") {
            if let Some(s) = dec_val.as_str() {
                action_str = s.trim().to_ascii_lowercase();
            } else if let Some(obj) = dec_val.as_object() {
                action_str = obj
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if comment.is_none() {
                    comment = obj
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                }
                if let Some(data_v) = obj.get("data") {
                    let extracted = if let Some(dmap) = data_v.as_object() {
                        ["input", "value", "text", "option", "draft", "content"]
                            .iter()
                            .find_map(|k| dmap.get(*k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()))
                            .map(ToString::to_string)
                            .or_else(|| {
                                let serialized = serialize_json_value(data_v);
                                (!serialized.is_empty() && serialized != "{}").then_some(serialized)
                            })
                    } else {
                        data_v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string)
                    };
                    data_summary = extracted;
                }
            }
        }

        let db_decision = match action_str.as_str() {
            "approve" | "approved" | "confirm" | "input" | "edit" => HitlDecisionStatus::Approved,
            "reject" | "rejected" | "cancel" => HitlDecisionStatus::Rejected,
            "expired" => HitlDecisionStatus::Expired,
            _ => {
                return Err(HttpResponse::error(
                    400,
                    "INVALID_DECISION",
                    "decision must be approve/reject/edit/input or approved/rejected/expired",
                ));
            }
        };

        let pg = self
            .pg
            .as_ref()
            .ok_or_else(|| HttpResponse::error(503, "DB_UNAVAILABLE", "PostgreSQL is required"))?;
        let uid = principal
            .user_id
            .trim()
            .parse::<i64>()
            .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid user id"))?;
        let effective_comment = comment.as_deref().or(data_summary.as_deref());
        let store = PgRunTrackingStore::new(pg.clone());
        let rec = store
            .decide_hitl_request(uid, &interrupt_id, db_decision, effective_comment)
            .await
            .map_err(|err| match err {
                PgStoreError::NotFound(m) => HttpResponse::error(404, "APPROVAL_NOT_FOUND", &m),
                PgStoreError::Forbidden(m) => HttpResponse::error(403, "FORBIDDEN", &m),
                PgStoreError::InvalidStateTransition { current, target } => HttpResponse::error(
                    409,
                    "APPROVAL_ALREADY_DECIDED",
                    &format!("cannot transition approval from {} to {}", current, target),
                ),
                other => HttpResponse::error(400, "APPROVAL_ERROR", &other.to_string()),
            })?;

        let status = rec.status.as_str().to_string();
        let thread_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| (!rec.thread_id.trim().is_empty()).then(|| rec.thread_id.clone()));

        let format_approval_event = |resumed: bool, detail: &str| -> String {
            let thread_json = match thread_id.as_deref() {
                Some(tid) => json_string(tid),
                None => "null".to_string(),
            };
            format!(
                "id: 1-0\nevent: approval_resolved\ndata: {{\"type\":\"approval_resolved\",\"interrupt_id\":{},\"approval_id\":{},\"status\":{},\"thread_id\":{},\"resumed\":{},\"detail\":{}}}\n\n",
                json_string(&interrupt_id),
                json_string(&rec.id),
                json_string(&status),
                thread_json,
                resumed,
                json_string(detail),
            )
        };

        let explicit_prompt = json
            .get_str("resume_prompt")
            .or_else(|| json.get_str("content"))
            .or_else(|| json.get_str("message"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let synthesized_prompt = explicit_prompt.or_else(|| match action_str.as_str() {
            "input" => Some(match data_summary.as_deref().or(comment.as_deref()) {
                Some(v) => format!("用户补充确认：{v}"),
                None => "用户已确认上述输入请求，请继续回答。".to_string(),
            }),
            "edit" => Some(match data_summary.as_deref().or(comment.as_deref()) {
                Some(v) => format!("用户已修改并确认内容：\n{v}"),
                None => "用户已完成编辑确认，请继续回答。".to_string(),
            }),
            "approve" | "approved" | "confirm" => {
                Some(match data_summary.as_deref().or(comment.as_deref()) {
                    Some(v) => format!("用户已批准确认（{v}），请继续执行并给出完整答复。"),
                    None => "用户已批准上述确认请求，请继续执行并给出完整答复。".to_string(),
                })
            }
            "reject" | "rejected" | "cancel" => comment
                .as_deref()
                .map(|r| format!("用户拒绝了上述确认请求，原因：{r}。请据此调整方案或简短回复。"))
                .or_else(|| Some("用户拒绝了上述确认请求，请停止该操作并给出替代建议。".to_string())),
            _ => None,
        });

        let (Some(tid), Some(prompt)) = (thread_id.as_deref(), synthesized_prompt.as_deref()) else {
            let _ = tx
                .send(Ok(axum::body::Bytes::from(format_approval_event(
                    false,
                    "approval recorded; no thread_id or continuation prompt",
                ))))
                .await;
            return Ok(());
        };

        if let Err(e) = self
            .conversations
            .get_conversation_for_user(tid, &principal.user_id, principal.role == Role::Admin)
            .await
        {
            let _ = tx
                .send(Ok(axum::body::Bytes::from(format_approval_event(
                    false,
                    "approval recorded; conversation inaccessible",
                ))))
                .await;
            let err_frame = Self::format_sse_error(2, &format!("run_resume_{}", rec.id), "CONVERSATION_ACCESS_ERROR", &e.to_string());
            let _ = tx.send(Ok(axum::body::Bytes::from(err_frame))).await;
            return Ok(());
        }

        let mut cont_body = format!(r#"{{"content":{}"#, json_string(prompt));
        if let Some(model_id) = json.get_str("model_id").filter(|s| !s.trim().is_empty()) {
            cont_body.push_str(&format!(r#","model_id":{}"#, json_string(model_id)));
        }
        if let Some(models) = json.get("models") {
            cont_body.push_str(&format!(r#","models":{}"#, serialize_json_value(models)));
        }
        if let Some(kb_ids) = json.get("kb_ids") {
            cont_body.push_str(&format!(r#","kb_ids":{}"#, serialize_json_value(kb_ids)));
        }
        if let Some(sys_prompt) = json.get_str("system_prompt") {
            cont_body.push_str(&format!(r#","system_prompt":{}"#, json_string(sys_prompt)));
        }
        cont_body.push('}');

        let mut cont_req = HttpRequest::new("POST", "/api/chat/stream").with_body(&cont_body);
        cont_req.headers = req.headers.clone();

        let approval_frame = format_approval_event(true, "approval recorded; streaming continuation");
        if tx.send(Ok(axum::body::Bytes::from(approval_frame))).await.is_err() {
            return Ok(());
        }
        if let Err(err_resp) = self.handle_stream_message_live(&cont_req, tid, tx.clone()).await {
            let err_frame = Self::format_sse_error(
                2,
                &format!("run_resume_{}", rec.id),
                "RESUME_STREAM_FAILED",
                &err_resp.body,
            );
            let _ = tx.send(Ok(axum::body::Bytes::from(err_frame))).await;
        }
        Ok(())
    }

}

mod voice;
