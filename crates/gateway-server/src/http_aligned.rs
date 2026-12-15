//! Aligned business-domain HTTP handlers (auth, chat, voice) and shared alignment helpers.
//! Console admin and knowledge base handlers live in `http_console_admin` and `http_knowledge`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json, JsonValue};
use crate::modules::{auth_pg::PgRefreshSessionStore, console_pg, voice_pg};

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
            self.auth.rotate_mem_refresh_token(&old_hash, &new_hash, ttl).await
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
        ) {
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
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let interrupt_id = json
            .get_str("interrupt_id")
            .or_else(|| json.get_str("approval_id"))
            .unwrap_or("")
            .trim()
            .to_string();
        if interrupt_id.is_empty() {
            return HttpResponse::error(400, "INVALID_INTERRUPT_ID", "interrupt_id is required");
        }
        let resp = self.handle_approval_decision(req, &interrupt_id).await;
        if resp.status >= 400 {
            return resp;
        }
        let decision_json = parse_json(&resp.body).ok();
        let resolved_id = decision_json
            .as_ref()
            .and_then(|j| j.get_str("id"))
            .unwrap_or(&interrupt_id)
            .to_string();
        let status = decision_json
            .as_ref()
            .and_then(|j| j.get_str("status"))
            .unwrap_or("unknown")
            .to_string();
        let thread_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let resume_prompt = json
            .get_str("resume_prompt")
            .or_else(|| json.get_str("content"))
            .or_else(|| json.get_str("message"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let format_approval_event = |resumed: bool, detail: &str| -> String {
            let thread_json = match thread_id.as_deref() {
                Some(tid) => json_string(tid),
                None => "null".to_string(),
            };
            format!(
                "id: 1-0\nevent: approval_resolved\ndata: {{\"type\":\"approval_resolved\",\"interrupt_id\":{},\"approval_id\":{},\"status\":{},\"thread_id\":{},\"resumed\":{},\"detail\":{}}}\n\n",
                json_string(&interrupt_id),
                json_string(&resolved_id),
                json_string(&status),
                thread_json,
                resumed,
                json_string(detail),
            )
        };

        if status != "approved" {
            let detail = format!("approval recorded with status={}; run not resumed", status);
            return HttpResponse::sse(200, format_approval_event(false, &detail));
        }

        let (Some(tid), Some(prompt)) = (thread_id.as_deref(), resume_prompt.as_deref()) else {
            let detail = if thread_id.is_none() {
                "approval approved; no thread_id provided for continuation"
            } else {
                "approval approved; no continuation prompt provided"
            };
            return HttpResponse::sse(200, format_approval_event(false, detail));
        };

        if let Err(e) = self.conversations.get_conversation_for_user(
            tid,
            &principal.user_id,
            principal.role == Role::Admin,
        ).await {
            let mut sse =
                format_approval_event(false, "approval approved; conversation inaccessible");
            sse.push_str(&format!(
                "id: 2-0\nevent: error\ndata: {{\"type\":\"error\",\"code\":\"CONVERSATION_ACCESS_ERROR\",\"message\":{}}}\n\n",
                json_string(&e.to_string()),
            ));
            return HttpResponse::sse(200, sse);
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
            cont_body.push_str(&format!(
                r#","system_prompt":{}"#,
                json_string(sys_prompt)
            ));
        }
        cont_body.push('}');

        let mut cont_req = HttpRequest::new("POST", "/api/chat/stream").with_body(&cont_body);
        cont_req.headers = req.headers.clone();
        let cont_resp = self.handle_stream_message(&cont_req, tid).await;
        if cont_resp.status == 200 && cont_resp.content_type.contains("text/event-stream") {
            let mut sse =
                format_approval_event(true, "approval approved and continuation executed");
            sse.push_str(&cont_resp.body);
            HttpResponse::sse(200, sse)
        } else {
            let mut sse = format_approval_event(false, "approval approved; continuation failed");
            sse.push_str(&format!(
                "id: 2-0\nevent: error\ndata: {{\"type\":\"error\",\"status\":{},\"message\":{}}}\n\n",
                cont_resp.status,
                json_string(&cont_resp.body),
            ));
            HttpResponse::sse(200, sse)
        }
    }

    pub(crate) async fn handle_voice_preview(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let endpoint = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let base = match endpoint {
            Some(b) => b,
            None => {
                return HttpResponse::error(
                    503,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "本地语音合成服务未配置，无法生成音色试听",
                );
            }
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let raw_voice = json
            .get_str("system_model_id")
            .or_else(|| json.get_str("voice_id"))
            .or_else(|| json.get_str("voice"))
            .unwrap_or("")
            .trim();
        if raw_voice.is_empty() {
            return HttpResponse::error(400, "VOICE_NOT_FOUND", "必须指定试听音色");
        }
        let (tts_voice, default_text, content_type) =
            if let Some(spk) = raw_voice.strip_prefix("local:cosyvoice2:") {
                let text = match spk {
                    "my_voice_calm" => {
                        "你好，这是一段舒缓自然的音色试听，希望能带来更轻松的对话体验。"
                    }
                    "my_voice_bright" => {
                        "你好，这是一段明亮清晰的音色试听，节奏轻快有活力，随时准备开始对话。"
                    }
                    _ => "你好，我是你的专属语音助手，现在已经切换到 CosyVoice2 实时流式合成。",
                };
                (spk, text, "audio/wav")
            } else if let Some(edge_name) = raw_voice.strip_prefix("local:edge-tts:") {
                let text = match edge_name {
                    "zh-HK-HiuMaanNeural" => "你好，我系晓曼，你可以直接同我倾计。",
                    "zh-CN-YunxiNeural" => "你好，我是云希，你可以直接跟我说话。",
                    "zh-CN-XiaoxiaoNeural" => "你好，我是晓晓，你可以直接跟我说话。",
                    _ => {
                        return HttpResponse::error(
                            404,
                            "VOICE_NOT_FOUND",
                            "不支持的系统 Edge 音色",
                        );
                    }
                };
                (edge_name, text, "audio/mpeg")
            } else {
                return HttpResponse::error(404, "VOICE_NOT_FOUND", "不支持的音色标识");
            };
        let text = json
            .get_str("text")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_text);
        let speed = match Self::parse_voice_speed(&json) {
            Ok(s) => s,
            Err(resp) => return resp,
        };
        let tts_format = if raw_voice.starts_with("local:edge-tts:") {
            "mp3"
        } else {
            "wav"
        };
        let payload = format!(
            r#"{{"text":{},"voice":{},"format":{},"speed":{:.2}}}"#,
            json_string(text),
            json_string(tts_voice),
            json_string(tts_format),
            speed,
        );
        let url = format!("{}/tts", base.trim_end_matches('/'));
        let bearer = format!("Bearer {}", self.config.app_secret_key);
        let resp = crate::infra::internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("Authorization", &bearer),
            ],
            payload.as_bytes(),
            std::time::Duration::from_secs(90),
        ).await;
        match resp {
            Ok(r) if r.is_success() && !r.body.is_empty() => {
                HttpResponse::bytes(200, content_type, r.body)
            }
            Ok(r) if r.status == 404 => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_not_found voice={} url={} status=404 body={:?}",
                    raw_voice, url, snippet
                );
                HttpResponse::error(404, "VOICE_NOT_FOUND", "音色不存在或未在本地语音服务中注册")
            }
            Ok(r) if r.status == 401 || r.status == 403 => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_auth_error voice={} url={} status={} body={:?}",
                    raw_voice, url, r.status, snippet
                );
                HttpResponse::error(502, "UPSTREAM_TTS_AUTH_ERROR", "本地语音合成服务鉴权失败")
            }
            Ok(r) if (400..500).contains(&r.status) => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_client_error voice={} url={} status={} body={:?}",
                    raw_voice, url, r.status, snippet
                );
                HttpResponse::error(400, "VOICE_PREVIEW_INVALID", "语音试听请求参数无效")
            }
            Ok(r) => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_server_error voice={} url={} status={} body_len={} body={:?}",
                    raw_voice,
                    url,
                    r.status,
                    r.body.len(),
                    snippet
                );
                HttpResponse::error(
                    502,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "本地语音合成服务异常，请检查 CosyVoice 服务日志",
                )
            }
            Err(err) => {
                eprintln!(
                    "[gateway] voice_preview transport_error voice={} url={} err={}",
                    raw_voice, url, err
                );
                HttpResponse::error(
                    503,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "语音试听合成服务暂不可用，请检查本地 CosyVoice 服务状态",
                )
            }
        }
    }

    pub(crate) async fn handle_voice_compat_endpoint(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let path = req.path.split('?').next().unwrap_or(&req.path);
        if path == "/api/voice/barge-in" {
            return HttpResponse::json(
                200,
                r#"{"should_barge_in":false,"transcript":"","reason":"webrtc_vad_preferred"}"#
                    .to_string(),
            );
        }
        HttpResponse::error(
            501,
            "SPEECH_MODEL_UNAVAILABLE",
            "该语音接口尚未在 Rust 网关开放，请使用 LiveKit WebRTC 实时语音通话",
        )
    }

    pub(crate) async fn handle_voice_asr_model(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let path = req.path.split('?').next().unwrap_or(&req.path);
        if path == "/api/voice/asr-model/info" {
            let health_url = format!(
                "{}/health",
                self.config.voice.voice_media_http_url.trim_end_matches('/')
            );
            match crate::infra::internal_http::get_bytes(
                &health_url,
                &[],
                std::time::Duration::from_secs(3),
            ).await {
                Ok(r) if r.is_success() => match parse_json(&r.text_lossy()) {
                    Ok(health_json) => {
                        let sensevoice_ready =
                            health_json.get_bool("sensevoice_ready").unwrap_or(false);
                        let streaming_asr_ready =
                            health_json.get_bool("streaming_asr_ready").unwrap_or(false);
                        return HttpResponse::json(
                            200,
                            format!(
                                r#"{{"status":"ok","voice_media_reachable":true,"sensevoice_ready":{},"streaming_asr_ready":{},"zipformer_ready":{}}}"#,
                                sensevoice_ready, streaming_asr_ready, streaming_asr_ready
                            ),
                        );
                    }
                    Err(e) => {
                        eprintln!(
                            "[gateway] asr_model_info invalid_json url={} err={}",
                            health_url, e
                        );
                        return HttpResponse::json(
                            502,
                            format!(
                                r#"{{"status":"invalid_response","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                                json_string(&format!("invalid voice-media /health JSON: {}", e))
                            ),
                        );
                    }
                },
                Ok(r) => {
                    eprintln!(
                        "[gateway] asr_model_info upstream_error url={} status={}",
                        health_url, r.status
                    );
                    return HttpResponse::json(
                        502,
                        format!(
                            r#"{{"status":"upstream_error","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                            json_string(&format!("voice-media /health returned HTTP {}", r.status))
                        ),
                    );
                }
                Err(err) => {
                    eprintln!(
                        "[gateway] asr_model_info transport_error url={} err={}",
                        health_url, err
                    );
                    return HttpResponse::json(
                        503,
                        format!(
                            r#"{{"status":"unavailable","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                            json_string(&err)
                        ),
                    );
                }
            }
        }
        HttpResponse::error(
            503,
            "ASR_MODEL_NOT_PACKAGED",
            "离线 ASR 模型压缩包尚未在当前 Rust 网关提供直链下载，请使用服务端流式识别模式",
        )
    }

    // ========================================================================
    // 08-Voice Alignment: Delete Profile & WebRTC Session Alias
    // ========================================================================

    pub(crate) async fn handle_voice_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
        if voice_id.is_empty() {
            return HttpResponse::error(400, "INVALID_VOICE_ID", "voice_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match voice_pg::delete_voice_profile(pg, uid, voice_id).await {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
            Err(e) => HttpResponse::error(400, "VOICE_DELETE_FAILED", &e),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{InMemorySessionStore, InMemoryUserStore};
    use crate::config::GatewayConfig;
    use crate::console::{ConsoleService, InMemoryConsoleStore};
    use crate::conversations::{ConversationService, InMemoryConversationStore};
    use crate::crypto::StdCipherEngine;
    use crate::models::{InMemoryModelStore, ModelService};
    use crate::mq::{InMemoryMilvusClient, InMemoryMinioClient};
    use crate::pg_stores::{InMemoryModelCatalogStore, UserModelCatalogService};
    use crate::streams::{EventStreamHub, InMemoryRedisStreamBackend};
    use crate::updates::{InMemoryReleaseStore, UpdateService};
    use std::sync::Arc;

    async fn build_aligned_test_app() -> (GatewayApp, String) {
        let cfg = GatewayConfig::for_test();
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(
            cfg.active_key_version,
            cfg.app_secret_key.as_bytes(),
        ));
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            200,
        ));
        let auth = Arc::new(AuthService::new(
            users.clone(),
            sessions.clone(),
            cipher.clone(),
            cfg.app_secret_key.as_bytes().to_vec(),
            cfg.jwt_ttl_secs,
        ));
        auth.register("admin", "admin@example.com", "AdminPass!123", Role::Admin)
            .await
            .expect("register admin");
        let token = auth
            .login("admin", "AdminPass!123")
            .await
            .expect("login admin")
            .access_token;
        let app = GatewayApp {
            config: cfg.clone(),
            pg: None,
            outbox: None,
            redis_pool: None,
            redis_cache: Arc::new(crate::infra::redis_pool::RedisCache::new(None)),
            minio_s3: None,
            milvus_v2: None,
            auth,
            conversations: Arc::new(ConversationService::new(
                Arc::new(InMemoryConversationStore::new()),
                streams.clone(),
            )),
            models: Arc::new(ModelService::new(Arc::new(InMemoryModelStore::new()))),
            model_catalog: Arc::new(UserModelCatalogService::new(
                Arc::new(InMemoryModelCatalogStore::new()),
                cipher.clone(),
            )),
            console: Arc::new(ConsoleService::new(
                Arc::new(InMemoryConsoleStore::new()),
                users,
                sessions,
                cipher,
                streams.clone(),
            )),
            updates: Arc::new(UpdateService::new(
                Arc::new(InMemoryReleaseStore::new()),
                streams.clone(),
                cfg.android_webhook_secret,
            )),
            streams,
            minio: Arc::new(InMemoryMinioClient::new()),
            milvus: Arc::new(InMemoryMilvusClient::new()),
            dependency_probe: None,
            graph_checkpoints: Arc::new(ai_runtime::graph::InMemoryCheckpointStore::default()),
        };
        (app, token)
    }

    #[tokio::test]
    async fn auth_alignment_routes_work() {
        let (app, token) = build_aligned_test_app().await;
        let reg = app.handle_request(&HttpRequest::new("GET", "/api/auth/registration-status")).await;
        assert_eq!(reg.status, 200);
        assert!(reg.body.contains("\"registration_enabled\":true"));

        let avail = app.handle_request(&HttpRequest::new(
            "GET",
            "/api/auth/check-availability?username=admin&email=fresh@example.com",
        )).await;
        assert_eq!(avail.status, 200);
        assert!(avail.body.contains("\"username_available\":false"));
        assert!(avail.body.contains("\"email_available\":true"));

        let me = app.handle_request(
            &HttpRequest::new("GET", "/api/auth/me")
                .with_header("Authorization", &format!("Bearer {}", token)),
        ).await;
        assert_eq!(me.status, 200);
        assert!(me.body.contains("\"roles\":[\"admin\"]"));
        assert!(me.body.contains("console:analytics:read"));

        let refresh = app.handle_request(&HttpRequest::new("POST", "/api/auth/refresh")).await;
        assert_eq!(refresh.status, 401);
    }

    #[tokio::test]
    async fn console_prompts_apis_permissions_and_analytics_work() {
        let (app, token) = build_aligned_test_app().await;
        let auth_hdr = format!("Bearer {}", token);

        let perms = app.handle_request(
            &HttpRequest::new("GET", "/api/console/permissions")
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(perms.status, 200);
        assert!(perms.body.contains("console:users:write"));

        let prompts = app.handle_request(
            &HttpRequest::new("GET", "/api/console/prompts")
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(prompts.status, 200);
        assert!(prompts.body.contains("\"key\":\"normal\""));

        let apis = app.handle_request(
            &HttpRequest::new("GET", "/api/console/apis")
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(apis.status, 200);
        assert!(apis.body.contains("\"key\":\"auth_register\""));

        let overview = app.handle_request(
            &HttpRequest::new("GET", "/api/console/analytics/overview?days=14")
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(overview.status, 200);
        assert!(overview.body.contains("\"days\":14"));
        assert!(overview.body.contains("\"total_users\":1"));
    }

    #[tokio::test]
    async fn conversation_and_knowledge_alignment_routes_work() {
        let (app, token) = build_aligned_test_app().await;
        let auth_hdr = format!("Bearer {}", token);

        let created = app.handle_request(
            &HttpRequest::new("POST", "/api/chat-thread/create")
                .with_header("Authorization", &auth_hdr)
                .with_body(r#"{"title":"Init"}"#),
        ).await;
        assert_eq!(created.status, 201);
        assert!(created.body.contains("\"thread_id\":"));
        assert!(created.body.contains("\"is_pinned\":false"));
        let parsed = parse_json(&created.body).expect("json");
        let tid = parsed.get_str("thread_id").expect("thread_id");

        let renamed = app.handle_request(
            &HttpRequest::new("POST", "/api/chat-thread/rename")
                .with_header("Authorization", &auth_hdr)
                .with_body(&format!(r#"{{"thread_id":"{}","title":"Renamed"}}"#, tid)),
        ).await;
        assert_eq!(renamed.status, 200);
        assert!(renamed.body.contains("\"title\":\"Renamed\""));

        let state = app.handle_request(
            &HttpRequest::new("GET", &format!("/api/chat-thread/state?thread_id={}", tid))
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(state.status, 200);
        assert!(state.body.contains("\"next_nodes\":[]"));

        let kbs = app.handle_request(
            &HttpRequest::new("GET", "/api/knowledge/list")
                .with_header("Authorization", &auth_hdr),
        ).await;
        assert_eq!(kbs.status, 200);
        assert_eq!(kbs.body, "[]");

        let rec = app.handle_request(
            &HttpRequest::new("POST", "/api/knowledge/document-recommend-chunking")
                .with_header("Authorization", &auth_hdr)
                .with_body(r#"{"doc_id":"d1"}"#),
        ).await;
        assert_eq!(rec.status, 200);
        assert!(rec.body.contains("parent_child_markdown"));
    }

    #[tokio::test]
    async fn six_feature_alignment_regressions_pass() {
        let (app, _token) = build_aligned_test_app().await;

        // 1 & 2: Login issues Set-Cookie: agent_refresh=... and refresh rotates cleanly
        let login = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPass!123"}"#),
        ).await;
        assert_eq!(login.status, 200);
        let set_cookie = login
            .extra_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie"))
            .map(|(_, v)| v.clone())
            .expect("login must emit Set-Cookie");
        assert!(set_cookie.starts_with("agent_refresh="));
        assert!(set_cookie.contains("Path=/api/auth"));
        assert!(set_cookie.contains("HttpOnly"));
        let raw_rt1 = set_cookie
            .strip_prefix("agent_refresh=")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        // Refresh with cookie succeeds and rotates cookie
        let ref1 = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/refresh")
                .with_header("Cookie", &format!("agent_refresh={}", raw_rt1)),
        ).await;
        assert_eq!(ref1.status, 200);
        let ref1_json = parse_json(&ref1.body).unwrap();
        let fresh_access = ref1_json.get_str("access_token").unwrap().to_string();
        let bearer = format!("Bearer {}", fresh_access);
        let set_cookie2 = ref1
            .extra_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie"))
            .map(|(_, v)| v.clone())
            .expect("refresh must rotate Set-Cookie");
        let raw_rt2 = set_cookie2
            .strip_prefix("agent_refresh=")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        assert_ne!(raw_rt1, raw_rt2);

        // Reusing old refresh token triggers replay detection -> 401
        let replay = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/refresh")
                .with_header("Cookie", &format!("agent_refresh={}", raw_rt1)),
        ).await;
        assert_eq!(replay.status, 401);

        // Fresh login for remaining checks
        let login2 = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPass!123"}"#),
        ).await;
        let tok2 = parse_json(&login2.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer2 = format!("Bearer {}", tok2);
        let _ = bearer;

        // 3 & 4: Voice config includes SenseVoiceSmall and 3 Edge-TTS system_voices (incl. Cantonese HiuMaan)
        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config")
                .with_header("Authorization", &bearer2),
        ).await;
        assert_eq!(vcfg.status, 200);
        assert!(vcfg.body.contains("local:sensevoice-small"));
        assert!(vcfg.body.contains("SenseVoiceSmall"));
        assert!(vcfg.body.contains("local:edge-tts:zh-CN-XiaoxiaoNeural"));
        assert!(vcfg.body.contains("local:edge-tts:zh-HK-HiuMaanNeural"));
        assert!(!vcfg.body.contains("local:edge-tts:zh-CN-YunxiaNeural"));

        // 5: Console users returns SEC-02 wrapped "password" field when X-Client-Pubkey provided
        let pk = crate::crypto::make_test_spki_pubkey_b64(b"admin-ui");
        let users = app.handle_request(
            &HttpRequest::new("GET", "/api/console/users")
                .with_header("Authorization", &bearer2)
                .with_header("X-Client-Pubkey", &pk),
        ).await;
        assert_eq!(users.status, 200);
        assert!(users.body.contains(r#""password":"enc:v1:"#));
        assert!(users.body.contains(r#""status":"active""#));

        // 6: Prompts catalog has all 6 prompts including reviewer_rules
        let prompts = app.handle_request(
            &HttpRequest::new("GET", "/api/console/prompts")
                .with_header("Authorization", &bearer2),
        ).await;
        assert_eq!(prompts.status, 200);
        assert!(prompts.body.contains(r#""key":"reviewer_rules""#));
        assert!(prompts.body.contains("合规规则与使用条款"));
        assert!(prompts.body.contains("闲聊回复提示词"));

        // 7: /api/meta/models groups knowledge roles properly and excludes catalog-only roles
        let meta = app.handle_request(
            &HttpRequest::new("GET", "/api/meta/models")
                .with_header("Authorization", &bearer2),
        ).await;
        assert_eq!(meta.status, 200);
        assert!(meta.body.contains(r#""role":"query_expansion","label":"检索查询扩展","kind":"chat","group":"knowledge""#));
        assert!(!meta.body.contains(r#""role":"document_repair""#));
    }
}
