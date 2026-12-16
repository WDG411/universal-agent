//! HTTP handlers for `/api/pstn/*` outbound AI calling and Bluetooth pairing endpoints.

use std::time::Duration;

use crate::auth::Role;
use crate::crypto::unix_now_secs;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::voice_pg;

use super::policy::{
    build_default_opening_line, build_pstn_system_prompt, claim_call_for_summary,
    consume_proposal_and_record_call, create_proposal, mask_phone_for_log, preview_rate_limit,
    register_active_call, validate_and_normalize_pstn_number, verify_call_owner,
    ActivePstnCallRecord,
};

impl GatewayApp {
    pub(crate) async fn handle_pstn_route(
        &self,
        method: &str,
        path: &str,
        req: &HttpRequest,
    ) -> HttpResponse {
        match (method, path) {
            ("GET", "/api/pstn/status") => self.handle_pstn_status(req).await,
            ("POST", "/api/pstn/bluetooth/pair") => self.handle_pstn_bluetooth_pair(req).await,
            ("POST", "/api/pstn/calls/prepare") => self.handle_pstn_call_prepare(req).await,
            ("POST", "/api/pstn/calls/start") => self.handle_pstn_call_start(req).await,
            ("POST", "/api/pstn/calls/takeover") => self.handle_pstn_call_takeover(req).await,
            ("POST", "/api/pstn/calls/dtmf") => self.handle_pstn_call_dtmf(req).await,
            ("POST", "/api/pstn/calls/hangup") => self.handle_pstn_call_hangup(req).await,
            ("POST", "/api/pstn/internal/call-ended") => {
                self.handle_pstn_internal_call_ended(req).await
            }
            _ => HttpResponse::error(404, "NOT_FOUND", "pstn route not found"),
        }
    }

    async fn handle_pstn_status(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let url = format!(
            "{}/v1/status",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        match crate::infra::internal_http::get_bytes(
            &url,
            &[("X-Internal-Secret", &self.config.app_secret_key)],
            Duration::from_secs(2),
        )
        .await
        {
            Ok(resp) if resp.is_success() => {
                let raw = resp.text_lossy();
                if let Ok(parsed) = parse_json(&raw) {
                    let drv_json = parsed
                        .get("driver")
                        .map(crate::json::serialize_json_value)
                        .unwrap_or_else(|| "null".to_string());
                    let call_json = parsed
                        .get("active_call")
                        .map(crate::json::serialize_json_value)
                        .unwrap_or_else(|| "null".to_string());
                    return HttpResponse::json(
                        200,
                        format!(
                            r#"{{"available":true,"driver":{},"active_call":{}}}"#,
                            drv_json, call_json
                        ),
                    );
                }
                HttpResponse::json(200, raw)
            }
            _ => HttpResponse::json(
                200,
                r#"{"available":false,"driver":null,"active_call":null,"detail":"电话网关服务未启动或暂不可达"}"#
                    .to_string(),
            ),
        }
    }

    async fn handle_pstn_bluetooth_pair(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let duration_secs = json.get_u64("duration_secs").unwrap_or(60).clamp(15, 300);
        let payload = format!(
            r#"{{"enabled":{},"duration_secs":{}}}"#,
            enabled, duration_secs
        );
        let url = format!(
            "{}/v1/bluetooth/pair",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        match crate::infra::internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", &self.config.app_secret_key),
            ],
            payload.as_bytes(),
            Duration::from_secs(4),
        )
        .await
        {
            Ok(resp) if resp.is_success() => HttpResponse::json(200, resp.text_lossy()),
            Ok(resp) => HttpResponse::error(
                502,
                "PSTN_BRIDGE_ERROR",
                &format!("蓝牙配对操作失败: {}", resp.text_lossy()),
            ),
            Err(err) => HttpResponse::error(
                503,
                "PSTN_BRIDGE_UNAVAILABLE",
                &format!("电话桥接服务不可达: {}", err),
            ),
        }
    }

    async fn handle_pstn_call_prepare(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };

        let raw_phone = json.get_str("phone_number").unwrap_or("").trim();
        let phone_number = match validate_and_normalize_pstn_number(raw_phone) {
            Ok(n) => n,
            Err((code, err_code, msg)) => return HttpResponse::error(code, err_code, &msg),
        };
        if let Err(msg) = preview_rate_limit(&principal.user_id) {
            return HttpResponse::error(429, "PSTN_RATE_LIMITED", &msg);
        }

        let objective = json
            .get_str("objective")
            .or_else(|| json.get_str("task"))
            .unwrap_or("")
            .trim();
        if objective.is_empty() {
            return HttpResponse::error(
                400,
                "MISSING_OBJECTIVE",
                "请填写本次代打电话要沟通的具体事项",
            );
        }
        if objective.chars().count() > 500 {
            return HttpResponse::error(400, "OBJECTIVE_TOO_LONG", "通话目标说明不能超过 500 字");
        }

        let contact_name = json
            .get_str("contact_name")
            .unwrap_or("")
            .trim()
            .chars()
            .take(64)
            .collect::<String>();
        let opening_line = json
            .get_str("opening_line")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(200).collect::<String>())
            .unwrap_or_else(|| build_default_opening_line(&contact_name, objective));
        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("system_model_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("local:cosyvoice2:my_voice")
            .to_string();
        let speed = match Self::parse_voice_speed(&json) {
            Ok(s) => s,
            Err(resp) => return resp,
        };
        let thread_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let prop = create_proposal(
            &principal.user_id,
            thread_id,
            phone_number,
            contact_name,
            objective.to_string(),
            opening_line,
            voice_id,
            speed,
        );

        HttpResponse::json(
            200,
            format!(
                r#"{{"proposal_id":{},"phone_number":{},"contact_name":{},"objective":{},"opening_line":{},"voice_id":{},"speed":{:.2},"thread_id":{},"expires_in_secs":600}}"#,
                json_string(&prop.proposal_id),
                json_string(&prop.phone_number),
                json_string(&prop.contact_name),
                json_string(&prop.objective),
                json_string(&prop.opening_line),
                json_string(&prop.voice_id),
                prop.speed,
                json_opt_string(prop.thread_id.as_deref()),
            ),
        )
    }

    async fn handle_pstn_call_start(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let proposal_id = json.get_str("proposal_id").unwrap_or("").trim();
        if proposal_id.is_empty() {
            return HttpResponse::error(
                400,
                "MISSING_PROPOSAL_ID",
                "缺少外呼确认单 proposal_id（必须经过人工确认后方可拨号）",
            );
        }

        let mut prop = match consume_proposal_and_record_call(proposal_id, &principal.user_id) {
            Ok(p) => p,
            Err((code, err_code, msg)) => return HttpResponse::error(code, err_code, &msg),
        };
        // Allow user edits on the HITL confirmation card right before dialing.
        if let Some(edited_opening) = json
            .get_str("opening_line")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            prop.opening_line = edited_opening.chars().take(200).collect();
        }
        if let Some(edited_obj) = json
            .get_str("objective")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            prop.objective = edited_obj.chars().take(500).collect();
        }

        let voice_cfg = &self.config.voice;
        let (api_key, api_secret) = match (
            voice_cfg.livekit_api_key.as_deref(),
            voice_cfg.livekit_api_secret.as_deref(),
        ) {
            (Some(k), Some(s)) if !k.trim().is_empty() && !s.trim().is_empty() => (k, s),
            _ => {
                return HttpResponse::error(
                    503,
                    "VOICE_NOT_CONFIGURED",
                    "LIVEKIT_API_KEY / LIVEKIT_API_SECRET 未配置",
                );
            }
        };

        let is_admin = principal.role == Role::Admin;
        let thread_id = if let Some(ref tid) = prop.thread_id {
            match self
                .conversations
                .get_conversation_for_user(tid, &principal.user_id, is_admin)
                .await
            {
                Ok(c) => c.id,
                Err(_) => {
                    let title = build_call_thread_title(&prop.contact_name, &prop.phone_number);
                    self.conversations
                        .create_conversation(&principal.user_id, &title, "default", None)
                        .await
                        .id
                }
            }
        } else {
            let title = build_call_thread_title(&prop.contact_name, &prop.phone_number);
            self.conversations
                .create_conversation(&principal.user_id, &title, "default", None)
                .await
                .id
        };

        let kickoff_note = if prop.contact_name.is_empty() {
            format!(
                "📞 【发起 AI 代打电话】\n- 号码：{}\n- 沟通目标：{}",
                prop.phone_number, prop.objective
            )
        } else {
            format!(
                "📞 【发起 AI 代打电话】\n- 联系人：{}（{}）\n- 沟通目标：{}",
                prop.contact_name, prop.phone_number, prop.objective
            )
        };
        let _ = self
            .conversations
            .add_message(&thread_id, "user", &kickoff_note)
            .await;

        let now = unix_now_secs();
        let call_id = format!("call_{}_{}", principal.user_id, now);
        let room_name = format!("pstn_{}_{}", principal.user_id, now);
        let user_identity = format!("user_{}", principal.user_id);

        let user_token =
            match voice_pg::mint_livekit_jwt(api_key, api_secret, &room_name, &user_identity, 3600)
            {
                Ok(t) => t,
                Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
            };
        let agent_token =
            match voice_pg::mint_livekit_jwt(api_key, api_secret, &room_name, "agent_voice", 3600) {
                Ok(t) => t,
                Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
            };
        let pstn_token =
            match voice_pg::mint_livekit_jwt(api_key, api_secret, &room_name, "pstn-gateway", 3600)
            {
                Ok(t) => t,
                Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
            };

        let user_jwt = req
            .header("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .unwrap_or("")
            .trim();
        let sys_prompt = build_pstn_system_prompt(
            &prop.contact_name,
            &prop.phone_number,
            &prop.objective,
            &prop.opening_line,
        );

        let vm_join_body = format!(
            r#"{{"session_id":{},"room_name":{},"livekit_url":{},"agent_token":{},"user_jwt":{},"conversation_id":{},"voice_id":{},"speed":{:.2},"asr_mode":"dual","call_mode":"pstn_outbound","target_audio_identity":"pstn-gateway","system_prompt_override":{},"opening_line":{},"call_id":{},"phone_number":{},"contact_name":{}}}"#,
            json_string(&call_id),
            json_string(&room_name),
            json_string(&voice_cfg.livekit_internal_url),
            json_string(&agent_token),
            json_string(user_jwt),
            json_string(&thread_id),
            json_string(&prop.voice_id),
            prop.speed,
            json_string(&sys_prompt),
            json_string(&prop.opening_line),
            json_string(&call_id),
            json_string(&prop.phone_number),
            json_string(&prop.contact_name),
        );

        let vm_join_url = format!(
            "{}/v1/sessions/join",
            voice_cfg.voice_media_http_url.trim_end_matches('/')
        );
        match crate::infra::internal_http::post_bytes(
            &vm_join_url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", &self.config.app_secret_key),
            ],
            vm_join_body.as_bytes(),
            Duration::from_secs(4),
        )
        .await
        {
            Ok(r) if r.status == 200 || r.status == 202 => {}
            Ok(r) => {
                return HttpResponse::error(
                    502,
                    "VOICE_MEDIA_ERROR",
                    &format!("语音引擎进房失败 (HTTP {})", r.status),
                );
            }
            Err(e) => {
                return HttpResponse::error(
                    503,
                    "VOICE_MEDIA_UNAVAILABLE",
                    &format!("语音引擎不可达: {}", e),
                );
            }
        }

        let bridge_start_body = format!(
            r#"{{"call_id":{},"thread_id":{},"room_name":{},"livekit_url":{},"pstn_token":{},"phone_number":{},"contact_name":{},"opening_line":{}}}"#,
            json_string(&call_id),
            json_string(&thread_id),
            json_string(&room_name),
            json_string(&voice_cfg.livekit_internal_url),
            json_string(&pstn_token),
            json_string(&prop.phone_number),
            json_string(&prop.contact_name),
            json_string(&prop.opening_line),
        );
        let bridge_start_url = format!(
            "{}/v1/calls/start",
            voice_cfg.pstn_bridge_http_url.trim_end_matches('/')
        );
        match crate::infra::internal_http::post_bytes(
            &bridge_start_url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", &self.config.app_secret_key),
            ],
            bridge_start_body.as_bytes(),
            Duration::from_secs(8),
        )
        .await
        {
            Ok(r) if r.is_success() => {}
            Ok(r) => {
                self.leave_voice_media_room(&room_name).await;
                let msg = parse_json(&r.text_lossy())
                    .ok()
                    .and_then(|v| v.get_str("message").map(ToString::to_string))
                    .unwrap_or_else(|| r.text_lossy());
                return HttpResponse::error(400, "PSTN_DIAL_FAILED", &msg);
            }
            Err(err) => {
                self.leave_voice_media_room(&room_name).await;
                return HttpResponse::error(
                    503,
                    "PSTN_BRIDGE_UNAVAILABLE",
                    &format!("电话桥接服务不可达，请确认蓝牙服务已启动: {}", err),
                );
            }
        }

        let driver_kind = self.detect_bridge_driver_kind().await;
        register_active_call(ActivePstnCallRecord {
            call_id: call_id.clone(),
            user_id: principal.user_id.clone(),
            thread_id: thread_id.clone(),
            room_name: room_name.clone(),
            phone_number: prop.phone_number.clone(),
            contact_name: prop.contact_name.clone(),
            objective: prop.objective.clone(),
            summary_archived: false,
        });

        HttpResponse::json(
            200,
            format!(
                r#"{{"call_id":{},"thread_id":{},"room_name":{},"livekit_url":{},"token":{},"identity":{},"driver":{},"phone_number":{},"contact_name":{},"objective":{},"opening_line":{},"voice_id":{}}}"#,
                json_string(&call_id),
                json_string(&thread_id),
                json_string(&room_name),
                json_string(&voice_cfg.livekit_public_url),
                json_string(&user_token),
                json_string(&user_identity),
                json_string(&driver_kind),
                json_string(&prop.phone_number),
                json_string(&prop.contact_name),
                json_string(&prop.objective),
                json_string(&prop.opening_line),
                json_string(&prop.voice_id),
            ),
        )
    }

    async fn handle_pstn_call_takeover(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        if let Err((c, code, msg)) = verify_call_owner(
            json.get_str("call_id"),
            &principal.user_id,
            principal.role == Role::Admin,
        ) {
            return HttpResponse::error(c, code, &msg);
        }
        let active = json.get_bool("active").unwrap_or(true);
        let url = format!(
            "{}/v1/calls/takeover",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        let body = format!(r#"{{"active":{}}}"#, active);
        self.proxy_pstn_post(&url, &body).await
    }

    async fn handle_pstn_call_dtmf(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        if let Err((c, code, msg)) = verify_call_owner(
            json.get_str("call_id"),
            &principal.user_id,
            principal.role == Role::Admin,
        ) {
            return HttpResponse::error(c, code, &msg);
        }
        let digits = json.get_str("digits").unwrap_or("").trim();
        let url = format!(
            "{}/v1/calls/dtmf",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        let body = format!(r#"{{"digits":{}}}"#, json_string(digits));
        self.proxy_pstn_post(&url, &body).await
    }

    async fn handle_pstn_call_hangup(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let rec_opt = match verify_call_owner(
            json.get_str("call_id"),
            &principal.user_id,
            principal.role == Role::Admin,
        ) {
            Ok(r) => r,
            Err((c, code, msg)) => return HttpResponse::error(c, code, &msg),
        };
        let url = format!(
            "{}/v1/calls/hangup",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        let resp = self
            .proxy_pstn_post(&url, r#"{"reason":"user_hangup"}"#)
            .await;
        if let Some(rec) = rec_opt {
            self.leave_voice_media_room(&rec.room_name).await;
            self.archive_call_summary_once(&rec.call_id, "ended", "user_hangup", 0)
                .await;
        }
        resp
    }

    async fn handle_pstn_internal_call_ended(&self, req: &HttpRequest) -> HttpResponse {
        let provided = req.header("x-internal-secret").unwrap_or("").trim();
        if self.config.app_secret_key.is_empty()
            || !crate::crypto::constant_time_eq(
                provided.as_bytes(),
                self.config.app_secret_key.as_bytes(),
            )
        {
            return HttpResponse::error(403, "FORBIDDEN", "invalid internal secret");
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let call_id = json.get_str("call_id").unwrap_or("").trim();
        let room_name = json.get_str("room_name").unwrap_or("").trim();
        let state = json.get_str("state").unwrap_or("ended");
        let reason = json.get_str("reason").unwrap_or("");
        let duration_ms = json.get_u64("duration_ms").unwrap_or(0);

        if !room_name.is_empty() {
            self.leave_voice_media_room(room_name).await;
        }
        if !call_id.is_empty() {
            self.archive_call_summary_once(call_id, state, reason, duration_ms)
                .await;
        }
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }

    async fn proxy_pstn_post(&self, url: &str, body: &str) -> HttpResponse {
        match crate::infra::internal_http::post_bytes(
            url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", &self.config.app_secret_key),
            ],
            body.as_bytes(),
            Duration::from_secs(4),
        )
        .await
        {
            Ok(r) if r.is_success() => HttpResponse::json(200, r.text_lossy()),
            Ok(r) => HttpResponse::error(400, "PSTN_ACTION_FAILED", &r.text_lossy()),
            Err(e) => HttpResponse::error(503, "PSTN_BRIDGE_UNAVAILABLE", &e),
        }
    }

    async fn leave_voice_media_room(&self, room_name: &str) {
        let url = format!(
            "{}/v1/sessions/leave",
            self.config.voice.voice_media_http_url.trim_end_matches('/')
        );
        let body = format!(r#"{{"room_name":{}}}"#, json_string(room_name));
        let _ = crate::infra::internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", &self.config.app_secret_key),
            ],
            body.as_bytes(),
            Duration::from_secs(3),
        )
        .await;
    }

    async fn detect_bridge_driver_kind(&self) -> String {
        let url = format!(
            "{}/healthz",
            self.config.voice.pstn_bridge_http_url.trim_end_matches('/')
        );
        if let Ok(r) = crate::infra::internal_http::get_bytes(&url, &[], Duration::from_secs(2)).await
        {
            if let Ok(v) = parse_json(&r.text_lossy()) {
                if let Some(d) = v.get_str("driver") {
                    return d.to_string();
                }
            }
        }
        "bluez_hfp".to_string()
    }

    async fn archive_call_summary_once(
        &self,
        call_id: &str,
        state: &str,
        reason: &str,
        duration_ms: u64,
    ) {
        let Some(rec) = claim_call_for_summary(call_id) else {
            return;
        };
        let recent = self
            .conversations
            .get_recent_messages(&rec.thread_id, 16)
            .await;
        let turns = recent
            .iter()
            .filter(|m| !m.content.starts_with("📞 【发起 AI 代打电话】"))
            .count();
        let dur_secs = duration_ms / 1000;
        let target = if rec.contact_name.is_empty() {
            mask_phone_for_log(&rec.phone_number)
        } else {
            format!("{}（{}）", rec.contact_name, mask_phone_for_log(&rec.phone_number))
        };
        let status_label = if state == "failed" {
            "呼叫未接通/失败"
        } else if dur_secs == 0 && turns == 0 {
            "未接通即结束"
        } else {
            "通话已完成"
        };
        let summary = format!(
            "📋 【代打电话归档】\n- 状态：{status_label}（{reason_label}）\n- 对象：{target}\n- 接通时长：{dur_secs} 秒（共记录 {turns} 条对话轮次）\n- 任务目标：{obj}",
            reason_label = humanize_end_reason(reason),
            obj = rec.objective,
        );
        let _ = self
            .conversations
            .add_message(&rec.thread_id, "assistant", &summary)
            .await;
    }
}

fn build_call_thread_title(contact_name: &str, phone_number: &str) -> String {
    if contact_name.trim().is_empty() {
        format!("📞 代打电话 · {}", mask_phone_for_log(phone_number))
    } else {
        format!("📞 代打电话 · {}", contact_name.trim())
    }
}

fn humanize_end_reason(reason: &str) -> &'static str {
    match reason {
        "ai_completed" => "AI 沟通完毕自动礼貌挂机",
        "user_hangup" => "机主主动挂断",
        "no_answer_or_rejected" => "对方未接听或拒接",
        "remote_or_local_hangup" => "通话正常挂断",
        "max_duration_exceeded" => "达到 15 分钟安全时长上限",
        "bluetooth_disconnected" | "rfcomm_closed" => "蓝牙连接断开",
        _ => "通话结束",
    }
}
