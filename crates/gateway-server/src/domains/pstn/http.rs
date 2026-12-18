//! HTTP handlers for `/api/pstn/*` outbound AI calling and Bluetooth pairing endpoints.
//!
//! Internal loopback HTTP calls are delegated to [`super::bridge_client::PstnInternalClient`],
//! active call control (`takeover`, `dtmf`, `hangup`, `call-ended`) lives in
//! [`super::call_control_http`], persona/history endpoints live in [`super::persona_http`],
//! 4-layer prompt assembly lives in [`super::prompt`], PostgreSQL persistence lives in
//! [`super::store`], and post-call summary formatting lives in [`super::summary`].

use std::time::Duration;

use crate::auth::Role;
use crate::crypto::unix_now_secs;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::voice_pg;

use super::assets_store::find_contact_by_phone;
use super::bridge_client::PstnInternalClient;
use super::policy::{
    consume_proposal_and_record_call, create_proposal, preview_rate_limit, record_rate_limit_slot,
    register_active_call, validate_and_normalize_pstn_number, ActivePstnCallRecord,
    CreateProposalInput,
};
use super::prompt::{
    assemble_pstn_system_prompt, generate_opening_line, resolve_pstn_outbound_prompt,
    resolve_pstn_protocol_prompt,
};
use super::store::{
    append_call_event, count_recent_calls_for_rate_limit, insert_prepared_call,
    load_prepared_proposal, mark_call_started, touch_contact_call_stats,
};
use super::summary::{build_call_thread_title, build_kickoff_note};

impl GatewayApp {
    pub(crate) fn pstn_client(&self) -> PstnInternalClient<'_> {
        PstnInternalClient::new(
            &self.config.voice.pstn_bridge_http_url,
            &self.config.voice.voice_media_http_url,
            &self.config.app_secret_key,
        )
    }

    pub(crate) async fn handle_pstn_route(
        &self,
        method: &str,
        path: &str,
        req: &HttpRequest,
    ) -> HttpResponse {
        match (method, path) {
            ("GET", "/api/pstn/status") => self.handle_pstn_status(req).await,
            ("GET", "/api/pstn/persona") => self.handle_pstn_get_persona(req).await,
            ("POST", "/api/pstn/persona") => self.handle_pstn_save_persona(req).await,
            ("GET", "/api/pstn/personas") => self.handle_pstn_list_personas(req).await,
            ("POST", "/api/pstn/personas") => self.handle_pstn_upsert_persona(req).await,
            ("POST", "/api/pstn/personas/delete") => self.handle_pstn_delete_persona(req).await,
            ("GET", "/api/pstn/templates") => self.handle_pstn_list_templates(req).await,
            ("POST", "/api/pstn/templates") => self.handle_pstn_save_template(req).await,
            ("POST", "/api/pstn/templates/delete") => self.handle_pstn_delete_template(req).await,
            ("GET", "/api/pstn/contacts") => self.handle_pstn_list_contacts(req).await,
            ("POST", "/api/pstn/contacts") => self.handle_pstn_save_contact(req).await,
            ("POST", "/api/pstn/contacts/delete") => self.handle_pstn_delete_contact(req).await,
            ("GET", "/api/pstn/calls") => self.handle_pstn_list_calls(req).await,
            ("POST", "/api/pstn/bluetooth/pair") => self.handle_pstn_bluetooth_pair(req).await,
            ("POST", "/api/pstn/calls/prepare") => self.handle_pstn_call_prepare(req).await,
            ("POST", "/api/pstn/calls/start") => self.handle_pstn_call_start(req).await,
            ("POST", "/api/pstn/calls/takeover") => self.handle_pstn_call_takeover(req).await,
            ("POST", "/api/pstn/calls/dtmf") => self.handle_pstn_call_dtmf(req).await,
            ("POST", "/api/pstn/calls/whisper") => self.handle_pstn_call_whisper(req).await,
            ("POST", "/api/pstn/calls/hangup") => self.handle_pstn_call_hangup(req).await,
            ("POST", "/api/pstn/internal/call-answered") => {
                self.handle_pstn_internal_call_answered(req).await
            }
            ("POST", "/api/pstn/internal/call-ended") => {
                self.handle_pstn_internal_call_ended(req).await
            }
            ("GET", p) => {
                if let Some(tid) = p.strip_prefix("/api/pstn/calls/by-thread/") {
                    if !tid.is_empty() && !tid.contains('/') {
                        return self.handle_pstn_call_by_thread(req, tid).await;
                    }
                }
                if let Some(rest) = p.strip_prefix("/api/pstn/calls/") {
                    if let Some(cid) = rest.strip_suffix("/recording") {
                        if !cid.is_empty() && !cid.contains('/') {
                            return self.handle_pstn_call_recording(req, cid).await;
                        }
                    }
                    if let Some(cid) = rest.strip_suffix("/replay") {
                        if !cid.is_empty() && !cid.contains('/') {
                            return self.handle_pstn_call_replay(req, cid).await;
                        }
                    }
                }
                HttpResponse::error(404, "NOT_FOUND", "pstn route not found")
            }
            _ => HttpResponse::error(404, "NOT_FOUND", "pstn route not found"),
        }
    }

    async fn handle_pstn_status(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        match self.pstn_client().get_bridge_status().await {
            Ok(resp) if resp.is_success() => {
                let raw = resp.text_lossy();
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let out = serde_json::json!({
                        "available": true,
                        "driver": parsed.get("driver").cloned().unwrap_or(serde_json::Value::Null),
                        "active_call": parsed.get("active_call").cloned().unwrap_or(serde_json::Value::Null),
                    });
                    return HttpResponse::json(200, out.to_string());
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
        match self
            .pstn_client()
            .post_bridge_raw("/v1/bluetooth/pair", &payload, Duration::from_secs(4))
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
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        {
            if let Ok((per_min, per_hour)) = count_recent_calls_for_rate_limit(pg, uid).await {
                if per_min >= 2 {
                    return HttpResponse::error(
                        429,
                        "PSTN_RATE_LIMITED",
                        "外呼过于频繁（保号限制：每分钟最多 2 通），请稍候再试",
                    );
                }
                if per_hour >= 12 {
                    return HttpResponse::error(
                        429,
                        "PSTN_RATE_LIMITED",
                        "已触发每小时外呼上限（保号限制：每小时最多 12 通），请稍后再试",
                    );
                }
            }
        } else if let Err(msg) = preview_rate_limit(&principal.user_id) {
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
        let extra_context = json
            .get_str("extra_context")
            .unwrap_or("")
            .trim()
            .chars()
            .take(500)
            .collect::<String>();

        let requested_persona_id = json
            .get_str("persona_id")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let saved_contact = match (self.pg.as_ref(), principal.user_id.trim().parse::<i64>()) {
            (Some(pg), Ok(uid)) => find_contact_by_phone(pg, uid, &phone_number)
                .await
                .ok()
                .flatten(),
            _ => None,
        };
        let effective_persona_id = requested_persona_id.or_else(|| {
            saved_contact
                .as_ref()
                .and_then(|c| c.preferred_persona_id.as_deref())
        });
        let persona = self
            .load_user_pstn_persona(&principal.user_id, effective_persona_id)
            .await;

        let (opening_line, opening_line_source) = match json
            .get_str("opening_line")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(user_line) => (user_line.chars().take(200).collect::<String>(), "user"),
            None => {
                generate_opening_line(
                    self,
                    &principal.user_id,
                    &contact_name,
                    objective,
                    &extra_context,
                    &persona,
                    saved_contact.as_ref(),
                )
                .await
            }
        };

        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("system_model_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                let pv = persona.default_voice_id.trim();
                (!pv.is_empty()).then(|| pv.to_string())
            })
            .unwrap_or_else(|| "local:cosyvoice2:my_voice".to_string());
        let speed = if json.get("speed").is_some() {
            match Self::parse_voice_speed(&json) {
                Ok(s) => s,
                Err(resp) => return resp,
            }
        } else {
            persona.default_speed.clamp(0.5, 2.0)
        };
        let thread_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let prop = create_proposal(CreateProposalInput {
            user_id: principal.user_id.clone(),
            thread_id,
            persona_id: persona.id.clone(),
            phone_number,
            contact_name,
            objective: objective.to_string(),
            extra_context,
            opening_line,
            opening_line_source: opening_line_source.to_string(),
            voice_id,
            speed,
        });

        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        {
            if let Err(err) = insert_prepared_call(pg, uid, &prop).await {
                eprintln!("[pstn] persist prepared call {} failed: {}", prop.proposal_id, err);
            }
        }

        HttpResponse::json(
            200,
            format!(
                r#"{{"proposal_id":{},"phone_number":{},"contact_name":{},"objective":{},"extra_context":{},"opening_line":{},"opening_line_source":{},"voice_id":{},"speed":{:.2},"thread_id":{},"expires_in_secs":600}}"#,
                json_string(&prop.proposal_id),
                json_string(&prop.phone_number),
                json_string(&prop.contact_name),
                json_string(&prop.objective),
                json_string(&prop.extra_context),
                json_string(&prop.opening_line),
                json_string(&prop.opening_line_source),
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

        // Persistent PG rate-limit check so restarting gateway-server cannot bypass carrier limits.
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        {
            if let Ok((per_min, per_hour)) = count_recent_calls_for_rate_limit(pg, uid).await {
                if per_min >= 2 || per_hour >= 12 {
                    return HttpResponse::error(
                        429,
                        "PSTN_RATE_LIMITED",
                        "外呼触发频控保护（每分钟最多 2 通 / 每小时最多 12 通）",
                    );
                }
            }
        }

        let mut prop = match consume_proposal_and_record_call(proposal_id, &principal.user_id) {
            Ok(p) => p,
            Err((404, "PROPOSAL_EXPIRED_OR_USED", orig_msg)) => {
                let db_prop = match (self.pg.as_ref(), principal.user_id.trim().parse::<i64>()) {
                    (Some(pg), Ok(uid)) => load_prepared_proposal(pg, proposal_id, uid)
                        .await
                        .ok()
                        .flatten(),
                    _ => None,
                };
                let Some(loaded) = db_prop else {
                    return HttpResponse::error(404, "PROPOSAL_EXPIRED_OR_USED", &orig_msg);
                };
                if let Err((code, err_code, msg)) = record_rate_limit_slot(&principal.user_id) {
                    return HttpResponse::error(code, err_code, &msg);
                }
                loaded
            }
            Err((code, err_code, msg)) => return HttpResponse::error(code, err_code, &msg),
        };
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
        if let Some(edited_extra) = json.get_str("extra_context").map(str::trim) {
            prop.extra_context = edited_extra.chars().take(500).collect();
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

        let thread_id = self
            .resolve_or_create_pstn_thread(
                prop.thread_id.as_deref(),
                &principal.user_id,
                principal.role == Role::Admin,
                &prop.contact_name,
                &prop.phone_number,
            )
            .await;

        let kickoff_note = build_kickoff_note(&prop.contact_name, &prop.phone_number, &prop.objective);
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

        let (l2_template, l1_protocol, persona, contact_opt) = tokio::join!(
            resolve_pstn_outbound_prompt(self.pg.as_ref()),
            resolve_pstn_protocol_prompt(self.pg.as_ref()),
            self.load_user_pstn_persona(&principal.user_id, prop.persona_id.as_deref()),
            async {
                match (self.pg.as_ref(), principal.user_id.trim().parse::<i64>()) {
                    (Some(pg), Ok(uid)) => find_contact_by_phone(pg, uid, &prop.phone_number)
                        .await
                        .ok()
                        .flatten(),
                    _ => None,
                }
            }
        );
        let sys_prompt = assemble_pstn_system_prompt(
            l2_template.as_deref(),
            l1_protocol.as_deref(),
            &persona,
            &prop.contact_name,
            &prop.phone_number,
            &prop.objective,
            &prop.extra_context,
            &prop.opening_line,
            contact_opt.as_ref(),
        );

        let client = self.pstn_client();
        let resolved_pstn_voice = self
            .resolve_user_voice_target(&principal.user_id, &prop.voice_id)
            .await;
        let vm_join_body = format!(
            r#"{{"session_id":{},"room_name":{},"livekit_url":{},"agent_token":{},"user_jwt":{},"conversation_id":{},"voice_id":{},"speed":{:.2},"asr_mode":"dual","call_mode":"pstn_outbound","target_audio_identity":"pstn-gateway","system_prompt_override":{},"opening_line":{},"call_id":{},"phone_number":{},"contact_name":{}}}"#,
            json_string(&call_id),
            json_string(&room_name),
            json_string(&voice_cfg.livekit_internal_url),
            json_string(&agent_token),
            json_string(user_jwt),
            json_string(&thread_id),
            json_string(&resolved_pstn_voice),
            prop.speed,
            json_string(&sys_prompt),
            json_string(&prop.opening_line),
            json_string(&call_id),
            json_string(&prop.phone_number),
            json_string(&prop.contact_name),
        );
        match client.join_voice_media(&vm_join_body).await {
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
        match client
            .post_bridge_raw("/v1/calls/start", &bridge_start_body, Duration::from_secs(8))
            .await
        {
            Ok(r) if r.is_success() => {}
            Ok(r) => {
                client.leave_voice_media(&room_name).await;
                let msg = parse_json(&r.text_lossy())
                    .ok()
                    .and_then(|v| v.get_str("message").map(ToString::to_string))
                    .unwrap_or_else(|| r.text_lossy());
                return HttpResponse::error(400, "PSTN_DIAL_FAILED", &msg);
            }
            Err(err) => {
                client.leave_voice_media(&room_name).await;
                return HttpResponse::error(
                    503,
                    "PSTN_BRIDGE_UNAVAILABLE",
                    &format!("电话桥接服务不可达，请确认电话网关已启动: {}", err),
                );
            }
        }

        let driver_kind = client.detect_driver_kind().await;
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

        if let Some(ref pg) = self.pg {
            if let Err(err) = mark_call_started(
                pg,
                &prop.proposal_id,
                &call_id,
                &thread_id,
                &room_name,
                &driver_kind,
                &prop.objective,
                &prop.extra_context,
                &prop.opening_line,
                &sys_prompt,
            )
            .await
            {
                eprintln!("[pstn] mark_call_started {} failed: {}", call_id, err);
            }
            let _ = append_call_event(pg, &call_id, "state_change", "system", "dialing", "{}").await;
            if let Ok(uid) = principal.user_id.trim().parse::<i64>() {
                let _ = touch_contact_call_stats(pg, uid, &prop.phone_number).await;
            }
        }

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

    async fn resolve_or_create_pstn_thread(
        &self,
        requested_tid: Option<&str>,
        user_id: &str,
        is_admin: bool,
        contact_name: &str,
        phone_number: &str,
    ) -> String {
        if let Some(tid) = requested_tid {
            if let Ok(c) = self
                .conversations
                .get_conversation_for_user(tid, user_id, is_admin)
                .await
            {
                return c.id;
            }
        }
        let title = build_call_thread_title(contact_name, phone_number);
        self.conversations
            .create_conversation(user_id, &title, "default", None)
            .await
            .id
    }
}
