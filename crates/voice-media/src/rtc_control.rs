//! Client DataChannel control frame parsing and session state mutations.
//!
//! Handles incoming JSON control frames from LiveKit participants (`user-*` and `pstn-gateway`):
//! - `session_start`: updates thread/voice/speed/asr_mode/models/kb_ids and replies `session_ready`
//! - `text_turn`: enqueues a client-driven text turn (bypassing server ASR)
//! - `interrupt`: immediately cancels playback & active turn and emits `hard_cancel`
//! - `speech_end`: triggers an immediate `TurnAsrPipeline::flush()` via `Notify`
//! - `call_active`: notifies that remote PSTN party answered and schedules opening speech
//! - `human_takeover`: pauses/resumes AI responses while preserving live ASR subtitles

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::AsrMode;
use crate::audio::OUTPUT_SAMPLE_RATE_HZ;
use crate::playback::PlaybackBuffer;
use crate::pstn_policy::PstnCallLifecycleGate;
use crate::rtc::SignalingBus;
use crate::signaling::{ClientControlCommand, SignalingPayload};
use crate::tts_client::normalize_voice_id;

/// Per-utterance ASR & turn-detection telemetry attached to a triggered voice turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UtteranceMetrics {
    pub vad_speech_ms: Option<u32>,
    pub sensevoice_ms: Option<u32>,
    pub turn_pred_prob: Option<f32>,
    pub turn_pred_mode: Option<String>,
    pub turn_pred_lat_ms: Option<f32>,
}

/// Trigger dispatched into the serialized turn executor queue.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnTrigger {
    UserUtterance {
        text: String,
        from_client_text_turn: bool,
        metrics: Option<UtteranceMetrics>,
    },
    OpeningLine {
        text: String,
    },
    WhisperSpeakNow {
        hint: String,
    },
}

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
    pub call_mode: String,
    pub system_prompt_override: Option<String>,
    pub opening_line: Option<String>,
    pub human_takeover: bool,
    pub pstn_gate: PstnCallLifecycleGate,
    pub opening_fired: bool,
    pub remote_speech_started: bool,
    pub asr_utterance_count: u64,
    pub pending_whisper_hints: Vec<String>,
    pub call_id: String,
    pub phone_number: String,
    pub contact_name: String,
    /// Most recent assistant spoken text (full or barge-in truncated) fed as prior context
    /// into LiveKit turn-detector v0.4.1-intl for structured dictation / multi-part answers.
    pub last_assistant_text: String,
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
            call_mode: "standard".to_string(),
            system_prompt_override: None,
            opening_line: None,
            human_takeover: false,
            pstn_gate: PstnCallLifecycleGate::default(),
            opening_fired: false,
            remote_speech_started: false,
            asr_utterance_count: 0,
            pending_whisper_hints: Vec::new(),
            call_id: String::new(),
            phone_number: String::new(),
            contact_name: String::new(),
            last_assistant_text: String::new(),
        }
    }

    pub fn is_pstn_call(&self) -> bool {
        matches!(self.call_mode.as_str(), "pstn_outbound" | "pstn_inbound")
    }

    /// Returns true when a PSTN session is unanswered or already ended, so uplink
    /// ringback/early-media and post-hangup turns are strictly gated.
    pub fn is_pstn_audio_gated(&self) -> bool {
        self.pstn_gate.is_audio_gated(self.is_pstn_call())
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
    CallActive { opening_line: Option<String> },
    HumanTakeover { active: bool },
    SendDtmf { digits: String },
    WhisperHint { text: String, speak_now: bool },
    HangupCall { reason: Option<String> },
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
        ClientControlCommand::CallActive { opening_line } => {
            let opening_line = opening_line
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(ClientControlEvent::CallActive { opening_line })
        }
        ClientControlCommand::HumanTakeover { active } => {
            Some(ClientControlEvent::HumanTakeover { active })
        }
        ClientControlCommand::SendDtmf { digits } => {
            let cleaned: String = digits
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '*' || *c == '#')
                .collect();
            if cleaned.is_empty() {
                None
            } else {
                Some(ClientControlEvent::SendDtmf { digits: cleaned })
            }
        }
        ClientControlCommand::WhisperHint { text, speak_now } => {
            let cleaned: String = text.trim().chars().take(240).collect();
            if cleaned.is_empty() {
                None
            } else {
                Some(ClientControlEvent::WhisperHint {
                    text: cleaned,
                    speak_now,
                })
            }
        }
        ClientControlCommand::HangupCall { reason } => {
            Some(ClientControlEvent::HangupCall { reason })
        }
    }
}

fn cancel_active_turn(
    playback: &Arc<PlaybackBuffer>,
    active_turn_cancel: &Arc<Mutex<Option<(String, CancellationToken)>>>,
) -> String {
    playback.clear_and_resume();
    let mut g = active_turn_cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((id, tok)) = g.take() {
        tok.cancel();
        id
    } else {
        String::new()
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
    turn_tx: &mpsc::Sender<TurnTrigger>,
    speech_end_notify: &Arc<Notify>,
    session_cancel: &CancellationToken,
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
            let _ = turn_tx
                .send(TurnTrigger::UserUtterance {
                    text: cleaned,
                    from_client_text_turn: true,
                    metrics: None,
                })
                .await;
        }
        ClientControlEvent::Interrupt => {
            let tid = cancel_active_turn(playback, active_turn_cancel);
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
        ClientControlEvent::CallActive { opening_line } => {
            let scheduled_opening = {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                if !st.pstn_gate.mark_active() {
                    None
                } else if st.opening_fired || st.human_takeover {
                    None
                } else {
                    let resolved = opening_line.or_else(|| st.opening_line.clone());
                    if resolved.is_some() {
                        st.opening_fired = true;
                    }
                    resolved
                }
            };
            if let Some(line) = scheduled_opening {
                let st_ref = session_state.clone();
                let tx = turn_tx.clone();
                let cancel = session_cancel.clone();
                tokio::spawn(async move {
                    // Pure VAD silence window (zero keyword wordlists):
                    // If the remote party remains silent for 1200ms after answer, deliver the
                    // prepared opening line directly; if they speak first, let the full LLM reply
                    // naturally with the opening intent in L4 context.
                    tokio::select! {
                        _ = cancel.cancelled() => return,
                        _ = tokio::time::sleep(Duration::from_millis(1200)) => {}
                    }
                    let should_speak = {
                        let st = st_ref.lock().unwrap_or_else(|e| e.into_inner());
                        st.pstn_gate.is_active()
                            && !st.human_takeover
                            && !st.remote_speech_started
                            && st.asr_utterance_count == 0
                    };
                    if should_speak {
                        let _ = tx.send(TurnTrigger::OpeningLine { text: line }).await;
                    }
                });
            }
        }
        ClientControlEvent::HumanTakeover { active } => {
            let (call_id, phone_number, contact_name) = {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                st.human_takeover = active;
                (
                    st.call_id.clone(),
                    st.phone_number.clone(),
                    st.contact_name.clone(),
                )
            };
            if active {
                let tid = cancel_active_turn(playback, active_turn_cancel);
                signaling
                    .publish(SignalingPayload::HardCancel {
                        turn_id: tid,
                        reason: "human_takeover".to_string(),
                    })
                    .await;
            }
            signaling
                .publish(SignalingPayload::CallState {
                    call_id,
                    state: if active {
                        "human_takeover".to_string()
                    } else {
                        "active".to_string()
                    },
                    phone_number,
                    contact_name,
                    driver: String::new(),
                    reason: if active {
                        "user_takeover".to_string()
                    } else {
                        "ai_resumed".to_string()
                    },
                    duration_ms: 0,
                })
                .await;
        }
        // `SendDtmf` frames are consumed directly by `pstn-bridge` in the room.
        ClientControlEvent::SendDtmf { .. } => {}
        ClientControlEvent::WhisperHint { text, speak_now } => {
            let can_trigger_now = {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                if st.pending_whisper_hints.len() >= 6 {
                    st.pending_whisper_hints.remove(0);
                }
                st.pending_whisper_hints.push(text.clone());
                speak_now && !st.human_takeover && !st.is_pstn_audio_gated()
            };
            eprintln!(
                "[voice-media] whisper_hint queued (speak_now={} trigger={}): {:?}",
                speak_now, can_trigger_now, text
            );
            signaling
                .publish(SignalingPayload::WhisperAck {
                    text: text.clone(),
                    speak_now,
                })
                .await;
            if can_trigger_now {
                let _ = turn_tx.send(TurnTrigger::WhisperSpeakNow { hint: text }).await;
            }
        }
        ClientControlEvent::HangupCall { reason } => {
            let transitioned = {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                st.pstn_gate.mark_ended()
            };
            if transitioned {
                let tid = cancel_active_turn(playback, active_turn_cancel);
                let cancel_reason = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("call_ended")
                    .to_string();
                signaling
                    .publish(SignalingPayload::HardCancel {
                        turn_id: tid,
                        reason: cancel_reason,
                    })
                    .await;
                session_cancel.cancel();
            }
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
    fn parses_text_turn_interrupt_speech_end_and_pstn_control_frames() {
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
        assert_eq!(
            parse_client_control_frame(r#"{"type":"call_active","opening_line":" 您好 "}"#),
            Some(ClientControlEvent::CallActive {
                opening_line: Some("您好".to_string())
            })
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"human_takeover","active":true}"#),
            Some(ClientControlEvent::HumanTakeover { active: true })
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"send_dtmf","digits":"1-0-#"}"#),
            Some(ClientControlEvent::SendDtmf {
                digits: "10#".to_string()
            })
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"whisper_hint","text":" 同意改七点 ","speak_now":true}"#),
            Some(ClientControlEvent::WhisperHint {
                text: "同意改七点".to_string(),
                speak_now: true,
            })
        );
        assert_eq!(
            parse_client_control_frame(r#"{"type":"hangup_call","reason":"done"}"#),
            Some(ClientControlEvent::HangupCall {
                reason: Some("done".to_string())
            })
        );
    }

    #[test]
    fn ignores_invalid_json_or_empty_text_turn() {
        assert!(parse_client_control_frame("{not-json").is_none());
        assert!(parse_client_control_frame(r#"{"type":"text_turn","text":"   "}"#).is_none());
        assert!(parse_client_control_frame(r#"{"type":"send_dtmf","digits":"abc"}"#).is_none());
        assert!(parse_client_control_frame(r#"{"type":"unknown_event"}"#).is_none());
    }
}
