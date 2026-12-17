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
        let release_sco = json.get_bool("release_sco").unwrap_or(true);
        let body = format!(r#"{{"active":{},"release_sco":{}}}"#, active, release_sco);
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

    pub(crate) async fn handle_voice_transcribe(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        if req.body.trim().is_empty() {
            return HttpResponse::error(400, "EMPTY_BODY", "音频数据不能为空");
        }
        if req.body.len() > 2 * 1024 * 1024 {
            return HttpResponse::error(413, "AUDIO_TOO_LARGE", "单次语音输入不能超过 30 秒");
        }
        match self.pstn_client().transcribe_pcm_16k(&req.body).await {
            Ok(r) if r.is_success() => HttpResponse::json(200, r.text_lossy()),
            Ok(r) => HttpResponse::error(r.status.max(400), "ASR_TRANSCRIBE_FAILED", &r.text_lossy()),
            Err(e) => HttpResponse::error(503, "VOICE_MEDIA_UNAVAILABLE", &e),
        }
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
        let recording_wav_path = json
            .get_str("recording_wav_path")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let recording_duration_ms = json
            .get_u64("recording_duration_ms")
            .filter(|&d| d > 0)
            .unwrap_or(duration_ms);

        if !room_name.is_empty() {
            self.pstn_client().leave_voice_media(room_name).await;
        }
        if !call_id.is_empty() {
            let archived_rec = self
                .archive_call_summary_once(call_id, state, reason, duration_ms)
                .await;
            if let Some(wav_path) = recording_wav_path {
                self.enqueue_pstn_recording_archive(
                    call_id,
                    archived_rec.as_ref(),
                    wav_path,
                    recording_duration_ms,
                )
                .await;
            }
        }
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }

    async fn enqueue_pstn_recording_archive(
        &self,
        call_id: &str,
        rec_opt: Option<&super::policy::ActivePstnCallRecord>,
        wav_path: &str,
        duration_ms: u64,
    ) {
        let (user_id, thread_id) = if let Some(rec) = rec_opt {
            (rec.user_id.clone(), rec.thread_id.clone())
        } else if let Some(ref pg) = self.pg {
            match find_call_by_call_id(pg, call_id).await {
                Ok(Some(r)) => (r.user_id, r.thread_id),
                _ => (String::new(), String::new()),
            }
        } else {
            (String::new(), String::new())
        };
        if let Some(ref pg) = self.pg {
            let _ = super::recording_store::mark_call_recording_processing(pg, call_id, duration_ms)
                .await;
        }
        let payload = crate::infra::rabbitmq_worker::PstnRecordingArchivePayload {
            event_key: format!("pstn_rec:{call_id}"),
            call_id: call_id.to_string(),
            user_id,
            thread_id,
            local_wav_path: wav_path.to_string(),
            duration_ms,
        };
        if self.config.rabbitmq_url.is_some() {
            if let Some(ref outbox) = self.outbox {
                match serde_json::to_string(&payload) {
                    Ok(json_str) => match outbox
                        .enqueue_event(
                            &payload.event_key,
                            crate::infra::rabbitmq_worker::QUEUE_PSTN_RECORDING,
                            &json_str,
                        )
                        .await
                    {
                        Ok(_) => return,
                        Err(err) => {
                            eprintln!(
                                "[pstn-recording] outbox enqueue failed for call_id={call_id}: {err}; falling back to direct archive"
                            );
                        }
                    },
                    Err(err) => {
                        eprintln!(
                            "[pstn-recording] payload serialize failed for call_id={call_id}: {err}; falling back to direct archive"
                        );
                    }
                }
            }
        }
        // Fallback when RabbitMQ is disabled or outbox enqueue fails: archive directly in background.
        if let (Some(pg), Some(outbox)) = (self.pg.clone(), self.outbox.clone()) {
            let deps = crate::infra::rabbitmq_worker::WorkerDeps {
                config: self.config.clone(),
                pg,
                outbox,
                redis_pool: self.redis_pool.clone(),
                redis_cache: self.redis_cache.clone(),
                minio: self.minio_s3.clone(),
                milvus: self.milvus_v2.clone(),
            };
            tokio::spawn(async move {
                if let Err(err) =
                    crate::infra::rabbitmq_worker::process_pstn_recording_job(&deps, &payload).await
                {
                    eprintln!("[pstn-recording] direct fallback archive failed: {err}");
                }
            });
        }
    }

    async fn archive_call_summary_once(
        &self,
        call_id: &str,
        state: &str,
        reason: &str,
        duration_ms: u64,
    ) -> Option<super::policy::ActivePstnCallRecord> {
        let rec = match claim_call_for_summary(call_id) {
            Some(r) => r,
            None => {
                let pg = self.pg.as_ref()?;
                match find_call_by_call_id(pg, call_id).await {
                    Ok(Some(r)) if !r.summary_archived && !r.thread_id.is_empty() => r,
                    Ok(Some(r)) => return Some(r),
                    _ => return None,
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
                Ok(false) => return Some(rec),
                Ok(true) | Err(_) => {}
            }
        }
        let _ = self
            .conversations
            .add_message(&rec.thread_id, "assistant", &summary)
            .await;
        Some(rec)
    }
}
