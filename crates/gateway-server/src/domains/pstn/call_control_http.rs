//! HTTP handlers for active PSTN call control (`takeover`, `dtmf`, `hangup`) and internal
//! post-call archival callbacks (`/api/pstn/internal/call-ended`).

use std::time::Duration;

use crate::auth::Role;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};

use super::policy::{claim_call_for_summary, verify_call_owner, ActivePstnCallRecord};
use super::store::{
    append_call_dtmf, append_call_event, find_call_by_call_id, mark_call_ended, mark_call_takeover,
};
use super::summary::{format_call_archive_summary, KICKOFF_NOTE_PREFIX};

impl GatewayApp {
    async fn resolve_call_owner(
        &self,
        call_id: Option<&str>,
        user_id: &str,
        is_admin: bool,
    ) -> Result<Option<ActivePstnCallRecord>, (u16, &'static str, String)> {
        if let Some(rec) = verify_call_owner(call_id, user_id, is_admin)? {
            return Ok(Some(rec));
        }
        if let (Some(ref pg), Some(cid)) = (
            self.pg.as_ref(),
            call_id.map(str::trim).filter(|s| !s.is_empty()),
        ) {
            if let Ok(Some(rec)) = find_call_by_call_id(pg, cid).await {
                if !is_admin && rec.user_id != user_id {
                    return Err((403, "FORBIDDEN", "无权操控他人的通话".to_string()));
                }
                return Ok(Some(rec));
            }
        }
        Ok(None)
    }

    pub(super) async fn handle_pstn_call_takeover(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let rec_opt = match self
            .resolve_call_owner(
                json.get_str("call_id"),
                &principal.user_id,
                principal.role == Role::Admin,
            )
            .await
        {
            Ok(r) => r,
            Err((c, code, msg)) => return HttpResponse::error(c, code, &msg),
        };
        let active = json.get_bool("active").unwrap_or(true);
        let body = format!(r#"{{"active":{}}}"#, active);
        let resp = self
            .pstn_client()
            .proxy_bridge_action("/v1/calls/takeover", &body)
            .await;
        if resp.status < 300 {
            if let (Some(ref pg), Some(rec)) = (self.pg.as_ref(), rec_opt) {
                let _ = mark_call_takeover(pg, &rec.call_id, active).await;
            }
        }
        resp
    }

    pub(super) async fn handle_pstn_call_dtmf(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let rec_opt = match self
            .resolve_call_owner(
                json.get_str("call_id"),
                &principal.user_id,
                principal.role == Role::Admin,
            )
            .await
        {
            Ok(r) => r,
            Err((c, code, msg)) => return HttpResponse::error(c, code, &msg),
        };
        let digits = json.get_str("digits").unwrap_or("").trim();
        let body = format!(r#"{{"digits":{}}}"#, json_string(digits));
        let resp = self
            .pstn_client()
            .proxy_bridge_action("/v1/calls/dtmf", &body)
            .await;
        if resp.status < 300 {
            if let (Some(ref pg), Some(rec)) = (self.pg.as_ref(), rec_opt) {
                let _ = append_call_dtmf(pg, &rec.call_id, digits).await;
            }
        }
        resp
    }

    pub(super) async fn handle_pstn_call_whisper(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let rec_opt = match self
            .resolve_call_owner(
                json.get_str("call_id"),
                &principal.user_id,
                principal.role == Role::Admin,
            )
            .await
        {
            Ok(r) => r,
            Err((c, code, msg)) => return HttpResponse::error(c, code, &msg),
        };
        let text: String = json
            .get_str("text")
            .unwrap_or("")
            .trim()
            .chars()
            .take(240)
            .collect();
        if text.is_empty() {
            return HttpResponse::error(400, "EMPTY_WHISPER", "提词内容不能为空");
        }
        let speak_now = json.get_bool("speak_now").unwrap_or(false);
        let body = format!(r#"{{"text":{},"speak_now":{}}}"#, json_string(&text), speak_now);
        let resp = self
            .pstn_client()
            .proxy_bridge_action("/v1/calls/whisper", &body)
            .await;
        if resp.status < 300 {
            if let (Some(ref pg), Some(rec)) = (self.pg.as_ref(), rec_opt) {
                let meta = serde_json::json!({ "speak_now": speak_now }).to_string();
                let _ = append_call_event(pg, &rec.call_id, "whisper_hint", "owner", &text, &meta)
                    .await;
            }
        }
        resp
    }

    pub(super) async fn handle_pstn_call_hangup(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let rec_opt = match self
            .resolve_call_owner(
                json.get_str("call_id"),
                &principal.user_id,
                principal.role == Role::Admin,
            )
            .await
        {
            Ok(r) => r,
            Err((c, code, msg)) => return HttpResponse::error(c, code, &msg),
        };
        let client = self.pstn_client();
        let bridge_res = client
            .post_bridge_raw(
                "/v1/calls/hangup",
                r#"{"reason":"user_hangup"}"#,
                Duration::from_secs(4),
            )
            .await;

        let (resp, bridge_succeeded) = match bridge_res {
            Ok(r) if r.is_success() => (HttpResponse::json(200, r.text_lossy()), true),
            Ok(r) => (
                HttpResponse::error(400, "PSTN_ACTION_FAILED", &r.text_lossy()),
                false,
            ),
            Err(e) => (HttpResponse::error(503, "PSTN_BRIDGE_UNAVAILABLE", &e), false),
        };

        if let Some(rec) = rec_opt {
            client.leave_voice_media(&rec.room_name).await;
            if !bridge_succeeded {
                self.archive_call_summary_once(&rec.call_id, "ended", "user_hangup", 0)
                    .await;
            }
        }
        resp
    }

    pub(super) async fn handle_pstn_internal_call_ended(&self, req: &HttpRequest) -> HttpResponse {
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
            self.pstn_client().leave_voice_media(room_name).await;
        }
        if !call_id.is_empty() {
            self.archive_call_summary_once(call_id, state, reason, duration_ms)
                .await;
        }
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }

    async fn archive_call_summary_once(
        &self,
        call_id: &str,
        state: &str,
        reason: &str,
        duration_ms: u64,
    ) {
        let rec = match claim_call_for_summary(call_id) {
            Some(r) => r,
            None => {
                let Some(ref pg) = self.pg else {
                    return;
                };
                match find_call_by_call_id(pg, call_id).await {
                    Ok(Some(r)) if !r.summary_archived && !r.thread_id.is_empty() => r,
                    _ => return,
                }
            }
        };
        let recent = self
            .conversations
            .get_recent_messages(&rec.thread_id, 16)
            .await;
        let turns = recent
            .iter()
            .filter(|m| !m.content.starts_with(KICKOFF_NOTE_PREFIX))
            .count();
        let summary = format_call_archive_summary(&rec, state, reason, duration_ms, turns);
        if let Some(ref pg) = self.pg {
            match mark_call_ended(pg, call_id, state, reason, duration_ms, turns, &summary).await {
                Ok(false) => return, // Already atomically archived by another path/worker.
                Ok(true) | Err(_) => {}
            }
        }
        let _ = self
            .conversations
            .add_message(&rec.thread_id, "assistant", &summary)
            .await;
    }
}
