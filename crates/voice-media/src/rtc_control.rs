//! Client DataChannel control frame parsing and session state mutations.
//!
//! Handles incoming JSON control frames from LiveKit participants:
//! - `session_start`: updates thread/voice/speed/asr_mode/models/kb_ids and replies `session_ready`
//! - `text_turn`: enqueues a client-driven text turn (bypassing server ASR)
//! - `interrupt`: immediately cancels playback & active turn and emits `hard_cancel`
//! - `speech_end`: triggers an immediate `TurnAsrPipeline::flush()` via `Notify`

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::AsrMode;
use crate::audio::OUTPUT_SAMPLE_RATE_HZ;
use crate::playback::PlaybackBuffer;
use crate::rtc::SignalingBus;
use crate::signaling::{ClientControlCommand, SignalingPayload};
use crate::tts_client::normalize_voice_id;

/// Mutable per-room session parameters shared across uplink, control, and turn tasks.
pub struct MutableSessionState {
    pub thread_id: String,
    pub voice_id: String,
    pub speed: f32,
    pub asr_mode: Option<AsrMode>,
    pub models: serde_json::Map<String, serde_json::Value>,
    pub kb_ids: Vec<String>,
    pub client_asr_active: bool,
    pub last_turn_text: String,
    pub last_turn_at: Instant,
}

impl MutableSessionState {
    pub fn new(
        thread_id: String,
        voice_id: &str,
        speed: f32,
        asr_mode: Option<AsrMode>,
    ) -> Self {
        Self {
            thread_id,
            voice_id: normalize_voice_id(voice_id),
            speed: speed.clamp(0.5, 2.0),
            asr_mode,
            models: serde_json::Map::new(),
            kb_ids: Vec::new(),
            client_asr_active: false,
            last_turn_text: String::new(),
            last_turn_at: Instant::now() - Duration::from_secs(60),
        }
    }

    pub fn apply_session_start(&mut self, update: SessionStartUpdate) {
        if let Some(tid) = update.thread_id {
            self.thread_id = tid;
        }
        if let Some(vid) = update.voice_id {
            self.voice_id = normalize_voice_id(&vid);
        }
        if let Some(spd) = update.speed {
            self.speed = spd.clamp(0.5, 2.0);
        }
        if let Some(mode) = update.asr_mode {
            self.asr_mode = Some(mode);
        }
        if let Some(models) = update.models {
            self.models = models;
        }
        if let Some(kb_ids) = update.kb_ids {
            self.kb_ids = kb_ids;
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionStartUpdate {
    pub thread_id: Option<String>,
    pub voice_id: Option<String>,
    pub speed: Option<f32>,
    pub asr_mode: Option<AsrMode>,
    pub models: Option<serde_json::Map<String, serde_json::Value>>,
    pub kb_ids: Option<Vec<String>>,
}

/// Typed client control event parsed from a DataChannel JSON payload.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientControlEvent {
    SessionStart(SessionStartUpdate),
    TextTurn(String),
    Interrupt,
    SpeechEnd,
}

/// Pure parser for incoming client DataChannel JSON control frames.
pub fn parse_client_control_frame(raw: &str) -> Option<ClientControlEvent> {
    let cmd = ClientControlCommand::from_json(raw).ok()?;
    match cmd {
        ClientControlCommand::SessionStart {
            thread_id,
            system_model_id,
            voice_id,
            speed,
            asr_mode,
            models,
            kb_ids,
        } => {
            let thread_id = thread_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            let voice_id = system_model_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    voice_id
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                });

            let asr_mode = asr_mode
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|s| AsrMode::parse(&s));

            let kb_ids = kb_ids.map(|list| {
                list.into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            });

            Some(ClientControlEvent::SessionStart(SessionStartUpdate {
                thread_id,
                voice_id,
                speed,
                asr_mode,
                models,
                kb_ids,
            }))
        }
        ClientControlCommand::TextTurn { text } => {
            let cleaned = text.trim().to_string();
            if cleaned.is_empty() {
                None
            } else {
                Some(ClientControlEvent::TextTurn(cleaned))
            }
        }
        ClientControlCommand::Interrupt => Some(ClientControlEvent::Interrupt),
        ClientControlCommand::SpeechEnd => Some(ClientControlEvent::SpeechEnd),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_client_control_frame(
    raw: &str,
    session_id: &str,
    signaling: &SignalingBus,
    playback: &Arc<PlaybackBuffer>,
    session_state: &Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: &Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: &mpsc::Sender<(String, bool)>,
    speech_end_notify: &Arc<Notify>,
) {
    let Some(event) = parse_client_control_frame(raw) else {
        return;
    };

    match event {
        ClientControlEvent::SessionStart(update) => {
            {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                st.apply_session_start(update);
            }
            signaling
                .publish(SignalingPayload::SessionReady {
                    session_id: session_id.to_string(),
                    output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                })
                .await;
        }
        ClientControlEvent::TextTurn(cleaned) => {
            let _ = turn_tx.send((cleaned, true)).await;
        }
        ClientControlEvent::Interrupt => {
            playback.clear_and_resume();
            let tid = {
                let mut g = active_turn_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some((id, tok)) = g.take() {
                    tok.cancel();
                    id
                } else {
                    String::new()
                }
            };
            signaling
                .publish(SignalingPayload::HardCancel {
                    turn_id: tid,
                    reason: "client_interrupt".to_string(),
                })
                .await;
        }
        ClientControlEvent::SpeechEnd => {
            speech_end_notify.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_start_with_system_model_id_precedence_kb_ids_and_speed_clamp() {
        let raw = r#"{
            "type": "session_start",
            "thread_id": " th-123 ",
            "system_model_id": "local:cosyvoice2:custom",
            "voice_id": "ignored_voice",
            "speed": 3.5,
            "asr_mode": "sensevoice",
            "models": {"chat": "deepseek"},
            "kb_ids": [" kb-1 ", "", "kb-2"]
        }"#;
        let ev = parse_client_control_frame(raw).expect("valid session_start");
        let ClientControlEvent::SessionStart(update) = ev else {
            panic!("expected SessionStart");
        };
        assert_eq!(update.thread_id.as_deref(), Some("th-123"));
        assert_eq!(update.voice_id.as_deref(), Some("local:cosyvoice2:custom"));
        assert_eq!(update.asr_mode, Some(AsrMode::SenseVoice));
        assert_eq!(
            update.kb_ids,
            Some(vec!["kb-1".to_string(), "kb-2".to_string()])
        );

        let mut st = MutableSessionState::new(String::new(), "", 1.0, None);
        st.apply_session_start(update);
        assert_eq!(st.thread_id, "th-123");
        assert_eq!(st.voice_id, "local:cosyvoice2:custom");
        assert!((st.speed - 2.0).abs() < f32::EPSILON);
        assert_eq!(st.asr_mode, Some(AsrMode::SenseVoice));
        assert_eq!(st.kb_ids, vec!["kb-1".to_string(), "kb-2".to_string()]);
        assert_eq!(
            st.models.get("chat").and_then(|v| v.as_str()),
            Some("deepseek")
        );
    }

    #[test]
    fn parses_text_turn_interrupt_and_speech_end_control_frames() {
        assert_eq!(
            parse_client_control_frame(r#"{"type":"text_turn","text":"  你好  "}"#),
            Some(ClientControlEvent::TextTurn("你好".to_string()))
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"interrupt"}"#),
            Some(ClientControlEvent::Interrupt)
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"speech_end"}"#),
            Some(ClientControlEvent::SpeechEnd)
        );
    }

    #[test]
    fn ignores_invalid_json_or_empty_text_turn() {
        assert!(parse_client_control_frame("{not-json").is_none());
        assert!(parse_client_control_frame(r#"{"type":"text_turn","text":"   "}"#).is_none());
        assert!(parse_client_control_frame(r#"{"type":"unknown_event"}"#).is_none());
    }
}
