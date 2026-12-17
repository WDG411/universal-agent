//! Lightweight structured JSONL event timeline logger for `voice-media`.
//!
//! Emits one compact JSON object per completed/interrupted turn and per barge-in
//! episode to `stderr` (`[voice-timeline] {...}`), and optionally appends raw
//! JSONL lines to `VOICE_TIMELINE_JSONL_PATH` when configured for offline P95
//! analysis.

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Per-turn end-to-end voice latency & settlement summary.
#[derive(Debug, Clone, Serialize)]
pub struct TurnTimelineRecord {
    pub ts_ms: i64,
    pub kind: &'static str,
    pub room: String,
    pub turn_id: String,
    pub mode: &'static str,
    pub is_pstn: bool,
    pub barge_in_outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vad_speech_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_pred_prob: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_pred_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_pred_lat_ms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensevoice_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_ttft_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_ttfa_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttfa_ms: Option<u32>,
    pub e2e_ms: u32,
    pub played_ms: u64,
    pub effective_played_ms: u64,
    pub synthesized_ms: u64,
    pub tts_completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncation_method: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_chars: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_chars: Option<usize>,
    pub committed: bool,
}

/// Per-episode barge-in / backchannel decision telemetry emitted from `uplink`.
#[derive(Debug, Clone, Serialize)]
pub struct BargeInTimelineRecord {
    pub ts_ms: i64,
    pub kind: &'static str,
    pub room: String,
    pub turn_id: String,
    pub is_pstn: bool,
    pub barge_in_outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft_pause_to_first_partial_ms: Option<u32>,
    pub soft_pause_duration_ms: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub partial: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_text: Option<String>,
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn serialize_timeline_line<T: Serialize>(record: &T) -> Option<String> {
    serde_json::to_string(record).ok()
}

fn jsonl_sink() -> &'static Option<Mutex<std::fs::File>> {
    static SINK: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = env::var("VOICE_TIMELINE_JSONL_PATH").ok()?;
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return None;
        }
        match OpenOptions::new().create(true).append(true).open(trimmed) {
            Ok(f) => Some(Mutex::new(f)),
            Err(err) => {
                eprintln!(
                    "[voice-media] failed to open VOICE_TIMELINE_JSONL_PATH={}: {}",
                    trimmed, err
                );
                None
            }
        }
    })
}

/// Emits one JSONL record to stderr and (if configured) appends to `VOICE_TIMELINE_JSONL_PATH`.
pub fn emit_timeline_jsonl<T: Serialize>(record: &T) {
    let Some(line) = serialize_timeline_line(record) else {
        return;
    };
    eprintln!("[voice-timeline] {}", line);
    if let Some(lock) = jsonl_sink() {
        if let Ok(mut file) = lock.lock() {
            let _ = writeln!(file, "{}", line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_and_barge_in_records_serialize_as_single_line_jsonl_with_key_fields() {
        let turn_rec = TurnTimelineRecord {
            ts_ms: 1_700_000_000_000,
            kind: "turn_summary",
            room: "room-1".to_string(),
            turn_id: "t-1".to_string(),
            mode: "chat",
            is_pstn: false,
            barge_in_outcome: "hard_cancel_truncated",
            vad_speech_ms: Some(640),
            turn_pred_prob: Some(0.84),
            turn_pred_mode: Some("dual".to_string()),
            turn_pred_lat_ms: Some(24.5),
            sensevoice_ms: Some(48),
            llm_ttft_ms: Some(280),
            tts_ttfa_ms: Some(190),
            ttfa_ms: Some(470),
            e2e_ms: 2100,
            played_ms: 1950,
            effective_played_ms: 1800,
            synthesized_ms: 6000,
            tts_completed: true,
            truncation_method: Some("ratio"),
            kept_chars: Some(11),
            total_chars: Some(30),
            committed: true,
        };
        let line = serialize_timeline_line(&turn_rec).expect("valid json");
        assert!(!line.contains('\n'));
        let val: serde_json::Value = serde_json::from_str(&line).expect("parseable");
        assert_eq!(val["barge_in_outcome"], "hard_cancel_truncated");
        assert_eq!(val["played_ms"], 1950);
        assert_eq!(val["effective_played_ms"], 1800);

        let bi_rec = BargeInTimelineRecord {
            ts_ms: 1_700_000_000_500,
            kind: "barge_in",
            room: "room-1".to_string(),
            turn_id: "t-1".to_string(),
            is_pstn: true,
            barge_in_outcome: "backchannel_resumed",
            soft_pause_to_first_partial_ms: Some(185),
            soft_pause_duration_ms: 320,
            partial: "好的".to_string(),
            final_text: None,
        };
        let bi_line = serialize_timeline_line(&bi_rec).expect("valid json");
        assert!(!bi_line.contains('\n'));
        let bi_val: serde_json::Value = serde_json::from_str(&bi_line).expect("parseable");
        assert_eq!(bi_val["soft_pause_to_first_partial_ms"], 185);
        assert_eq!(bi_val["barge_in_outcome"], "backchannel_resumed");
    }
}
