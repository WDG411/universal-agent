//! HTTP endpoints for PSTN call recordings, Range streaming playback, replay timelines,
//! and internal `call-answered` callbacks.

use crate::auth::Role;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};

use super::recording_store::{
    get_call_detail_for_user, get_latest_call_by_thread_for_user, get_recording_location,
    list_call_events, mark_call_answered, PersistedCallEvent,
};
use super::store::PersistedCallItem;
use super::summary::KICKOFF_NOTE_PREFIX;

pub(super) fn format_call_item_json(c: &PersistedCallItem) -> String {
    format!(
        r#"{{"id":{},"proposal_id":{},"call_id":{},"thread_id":{},"phone_number":{},"contact_name":{},"objective":{},"opening_line":{},"opening_line_source":{},"driver_kind":{},"status":{},"end_reason":{},"summary":{},"dtmf_history":{},"human_takeover_used":{},"turn_count":{},"duration_ms":{},"recording_status":{},"recording_duration_ms":{},"recording_size_bytes":{},"created_at":{},"ended_at":{}}}"#,
        json_string(&c.id),
        json_string(&c.proposal_id),
        json_opt_string(c.call_id.as_deref()),
        json_opt_string(c.thread_id.as_deref()),
        json_string(&c.phone_number),
        json_string(&c.contact_name),
        json_string(&c.objective),
        json_string(&c.opening_line),
        json_string(&c.opening_line_source),
        json_string(&c.driver_kind),
        json_string(&c.status),
        json_string(&c.end_reason),
        json_string(&c.summary),
        json_string(&c.dtmf_history),
        c.human_takeover_used,
        c.turn_count,
        c.duration_ms,
        json_string(&c.recording_status),
        c.recording_duration_ms,
        c.recording_size_bytes,
        json_string(&c.created_at),
        json_opt_string(c.ended_at.as_deref()),
    )
}

fn parse_single_byte_range(header: &str, total_len: usize) -> Option<(usize, usize)> {
    if total_len == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        let suffix: usize = end_s.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: usize = start_s.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.trim().is_empty() {
        total_len - 1
    } else {
        end_s.trim().parse::<usize>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

impl GatewayApp {
    pub(super) async fn handle_pstn_internal_call_answered(
        &self,
        req: &HttpRequest,
    ) -> HttpResponse {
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
        if !call_id.is_empty() {
            if let Some(ref pg) = self.pg {
                let _ = mark_call_answered(pg, call_id).await;
            }
        }
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }

    pub(super) async fn handle_pstn_call_by_thread(
        &self,
        req: &HttpRequest,
        thread_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::error(404, "PSTN_CALL_NOT_FOUND", "未找到对应通话记录");
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        let is_admin = principal.role == Role::Admin;
        match get_latest_call_by_thread_for_user(pg, uid, is_admin, thread_id).await {
            Ok(Some(item)) => HttpResponse::json(200, format_call_item_json(&item)),
            Ok(None) => HttpResponse::error(404, "PSTN_CALL_NOT_FOUND", "该会话无代打电话记录"),
            Err(err) => HttpResponse::error(500, "PSTN_CALL_QUERY_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_call_replay(
        &self,
        req: &HttpRequest,
        call_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::error(503, "PG_UNAVAILABLE", "数据库不可用");
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        let is_admin = principal.role == Role::Admin;
        let call = match get_call_detail_for_user(pg, uid, is_admin, call_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return HttpResponse::error(404, "PSTN_CALL_NOT_FOUND", "未找到通话记录"),
            Err(err) => return HttpResponse::error(500, "PSTN_CALL_QUERY_FAILED", &err),
        };

        let mut events = list_call_events(pg, &call.id).await.unwrap_or_default();
        let has_dialogue_events = events
            .iter()
            .any(|e| matches!(e.event_type.as_str(), "remote_asr" | "ai_utterance"));

        // Fallback for historical calls before utterance event logging: synthesize timeline from thread messages.
        if !has_dialogue_events {
            if let Some(ref tid) = call.thread_id {
                let msgs = self.conversations.get_messages(tid).await;
                let dialogue: Vec<_> = msgs
                    .into_iter()
                    .filter(|m| {
                        let c = m.content.trim();
                        !c.is_empty()
                            && !c.starts_with(KICKOFF_NOTE_PREFIX)
                            && !c.starts_with("📋 【代打电话归档】")
                            && (m.role == "user" || m.role == "assistant")
                    })
                    .collect();
                let base_ts = dialogue.first().map(|m| m.created_at).unwrap_or(0);
                let mut synthesized: Vec<PersistedCallEvent> = Vec::with_capacity(dialogue.len());
                for (idx, m) in dialogue.iter().enumerate() {
                    let offset_ms = m.created_at.saturating_sub(base_ts).saturating_mul(1000) as i64;
                    let (ev_type, speaker) = if m.role == "user" {
                        ("remote_asr", "remote")
                    } else {
                        ("ai_utterance", "ai")
                    };
                    synthesized.push(PersistedCallEvent {
                        seq: (idx + 1) as i64,
                        event_type: ev_type.to_string(),
                        speaker: speaker.to_string(),
                        content: m.content.clone(),
                        offset_ms,
                        created_at: m.created_at.to_string(),
                    });
                }
                if !synthesized.is_empty() {
                    events = synthesized;
                }
            }
        }

        let events_json: Vec<String> = events
            .iter()
            .filter(|e| e.event_type != "state_change" || !e.content.is_empty())
            .map(|e| {
                format!(
                    r#"{{"seq":{},"event_type":{},"speaker":{},"content":{},"offset_ms":{},"created_at":{}}}"#,
                    e.seq,
                    json_string(&e.event_type),
                    json_string(&e.speaker),
                    json_string(&e.content),
                    e.offset_ms,
                    json_string(&e.created_at),
                )
            })
            .collect();

        HttpResponse::json(
            200,
            format!(
                r#"{{"call":{},"events":[{}]}}"#,
                format_call_item_json(&call),
                events_json.join(","),
            ),
        )
    }

    pub(super) async fn handle_pstn_call_recording(
        &self,
        req: &HttpRequest,
        call_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::error(503, "PG_UNAVAILABLE", "数据库不可用");
        };
        let Some(ref minio) = self.minio_s3 else {
            return HttpResponse::error(503, "MINIO_UNAVAILABLE", "对象存储未配置");
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        let loc = match get_recording_location(pg, call_id).await {
            Ok(Some(l)) => l,
            Ok(None) => return HttpResponse::error(404, "RECORDING_NOT_FOUND", "未找到通话记录"),
            Err(err) => return HttpResponse::error(500, "RECORDING_QUERY_FAILED", &err),
        };
        if principal.role != Role::Admin && loc.user_id != uid {
            return HttpResponse::error(403, "FORBIDDEN", "无权访问他人通话录音");
        }
        if loc.status == "processing" {
            return HttpResponse::error(202, "RECORDING_PROCESSING", "通话录音正在转码归档中，请稍候");
        }
        if loc.status != "ready" || loc.object_key.trim().is_empty() {
            return HttpResponse::error(404, "RECORDING_NOT_READY", "该通话无可用录音");
        }

        let bucket = self.config.minio_voice_bucket.trim();
        let bytes = match minio.get_object(bucket, &loc.object_key).await {
            Ok(b) => b,
            Err(err) => {
                eprintln!("[pstn-recording] MinIO get_object {} failed: {}", loc.object_key, err);
                return HttpResponse::error(502, "RECORDING_FETCH_FAILED", "读取录音文件失败");
            }
        };
        let total = bytes.len();
        let mime = if loc.mime.trim().is_empty() {
            "audio/mp4"
        } else {
            loc.mime.trim()
        };

        if let Some(range_hdr) = req.header("range") {
            if let Some((start, end)) = parse_single_byte_range(range_hdr, total) {
                let slice = bytes[start..=end].to_vec();
                return HttpResponse::bytes(206, mime, slice)
                    .with_header("Accept-Ranges", "bytes".to_string())
                    .with_header("Content-Range", format!("bytes {start}-{end}/{total}"))
                    .with_header("Cache-Control", "private, max-age=3600".to_string());
            }
            return HttpResponse::error(416, "RANGE_NOT_SATISFIABLE", "无效的音频 Range 请求")
                .with_header("Content-Range", format!("bytes */{total}"));
        }

        HttpResponse::bytes(200, mime, bytes)
            .with_header("Accept-Ranges", "bytes".to_string())
            .with_header("Cache-Control", "private, max-age=3600".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::parse_single_byte_range;

    #[test]
    fn parses_standard_and_suffix_http_byte_ranges() {
        assert_eq!(parse_single_byte_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_single_byte_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_single_byte_range("bytes=-200", 1000), Some((800, 999)));
        assert_eq!(parse_single_byte_range("bytes=0-5000", 1000), Some((0, 999)));
        assert_eq!(parse_single_byte_range("bytes=1000-1010", 1000), None);
        assert_eq!(parse_single_byte_range("bytes=50-10", 1000), None);
    }
}
