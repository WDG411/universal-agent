//! LiveKit DataChannel signaling models and `serde_json` Proto3-oneof codec.
//!
//! Strictly aligned with `contracts/proto/agent/v2/voice_signaling.proto`:
//! - 11 downlink events: `session_ready`, `turn_start`, `vad_state`, `transcript_partial`,
//!   `transcript_final`, `soft_pause`, `hard_cancel`, `resume_playback`, `assistant_token`,
//!   `turn_done`, `error`.
//! - 4 uplink client control commands: `session_start`, `text_turn`, `interrupt`, `speech_end`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Top-level LiveKit DataChannel signaling envelope (`agent.v2.VoiceSignalingEvent`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSignalingEvent {
    pub seq: u64,
    pub timestamp_ms: i64,
    #[serde(flatten)]
    pub payload: SignalingPayload,
}

/// Oneof payload variants matching `contracts/proto/agent/v2/voice_signaling.proto`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalingPayload {
    SessionReady {
        session_id: String,
        output_sample_rate: u32,
    },
    TurnStart {
        turn_id: String,
    },
    VadState {
        speaking: bool,
        amplitude: f32,
        turn_complete_prob: f32,
    },
    TranscriptPartial {
        turn_id: String,
        text: String,
    },
    TranscriptFinal {
        turn_id: String,
        text: String,
    },
    SoftPause {
        turn_id: String,
        fade_out_ms: u32,
    },
    HardCancel {
        turn_id: String,
        reason: String,
    },
    ResumePlayback {
        turn_id: String,
    },
    AssistantToken {
        turn_id: String,
        text: String,
    },
    TurnDone {
        turn_id: String,
        ttfa_ms: u32,
        e2e_ms: u32,
    },
    Error {
        code: String,
        message: String,
    },
    CallState {
        #[serde(default)]
        call_id: String,
        state: String,
        #[serde(default)]
        phone_number: String,
        #[serde(default)]
        contact_name: String,
        #[serde(default)]
        driver: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        duration_ms: u64,
    },
    DtmfSent {
        #[serde(default)]
        call_id: String,
        digit: String,
    },
    WhisperAck {
        text: String,
        #[serde(default)]
        speak_now: bool,
    },
}

/// Uplink client control commands sent from Web/Android participants over LiveKit DataChannel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientControlCommand {
    SessionStart {
        #[serde(default)]
        thread_id: Option<String>,
        #[serde(default)]
        system_model_id: Option<String>,
        #[serde(default)]
        voice_id: Option<String>,
        #[serde(default)]
        speed: Option<f32>,
        #[serde(default)]
        asr_mode: Option<String>,
        #[serde(default)]
        models: Option<serde_json::Map<String, serde_json::Value>>,
        #[serde(default)]
        kb_ids: Option<Vec<String>>,
    },
    TextTurn {
        text: String,
    },
    Interrupt,
    SpeechEnd,
    CallActive {
        #[serde(default)]
        opening_line: Option<String>,
    },
    HumanTakeover {
        active: bool,
    },
    SendDtmf {
        digits: String,
    },
    WhisperHint {
        text: String,
        #[serde(default)]
        speak_now: bool,
    },
    HangupCall {
        #[serde(default)]
        reason: Option<String>,
    },
}

/// Errors produced when decoding a signaling JSON payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalingError {
    Syntax(String),
}

impl fmt::Display for SignalingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignalingError::Syntax(msg) => write!(f, "signaling JSON error: {}", msg),
        }
    }
}

impl std::error::Error for SignalingError {}

impl VoiceSignalingEvent {
    pub fn new(seq: u64, timestamp_ms: i64, payload: SignalingPayload) -> Self {
        Self {
            seq,
            timestamp_ms,
            payload,
        }
    }

    /// Serializes the signaling event into canonical proto3-compatible JSON.
    pub fn to_json(&self) -> String {
        let sanitized = match &self.payload {
            SignalingPayload::VadState {
                speaking,
                amplitude,
                turn_complete_prob,
            } if !amplitude.is_finite() || !turn_complete_prob.is_finite() => {
                Some(VoiceSignalingEvent {
                    seq: self.seq,
                    timestamp_ms: self.timestamp_ms,
                    payload: SignalingPayload::VadState {
                        speaking: *speaking,
                        amplitude: if amplitude.is_finite() { *amplitude } else { 0.0 },
                        turn_complete_prob: if turn_complete_prob.is_finite() {
                            *turn_complete_prob
                        } else {
                            0.0
                        },
                    },
                })
            }
            _ => None,
        };
        serde_json::to_string(sanitized.as_ref().unwrap_or(self))
            .expect("VoiceSignalingEvent serialization is infallible")
    }

    /// Deserializes a `VoiceSignalingEvent` from JSON.
    pub fn from_json(input: &str) -> Result<Self, SignalingError> {
        serde_json::from_str(input).map_err(|e| SignalingError::Syntax(e.to_string()))
    }
}

impl ClientControlCommand {
    /// Serializes an uplink client control command to JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("ClientControlCommand serialization is infallible")
    }

    /// Deserializes an uplink client control command from JSON.
    pub fn from_json(input: &str) -> Result<Self, SignalingError> {
        serde_json::from_str(input).map_err(|e| SignalingError::Syntax(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_eleven_voice_signaling_events() {
        let events = vec![
            VoiceSignalingEvent::new(
                1,
                1_700_000_000_001,
                SignalingPayload::SessionReady {
                    session_id: "sess-01".to_string(),
                    output_sample_rate: 24_000,
                },
            ),
            VoiceSignalingEvent::new(
                2,
                1_700_000_000_010,
                SignalingPayload::TurnStart {
                    turn_id: "t-1".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                3,
                1_700_000_000_020,
                SignalingPayload::VadState {
                    speaking: true,
                    amplitude: 0.42,
                    turn_complete_prob: 0.15,
                },
            ),
            VoiceSignalingEvent::new(
                4,
                1_700_000_000_120,
                SignalingPayload::TranscriptPartial {
                    turn_id: "t-1".to_string(),
                    text: "你好，\"世界\"\n测试".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                5,
                1_700_000_000_300,
                SignalingPayload::TranscriptFinal {
                    turn_id: "t-1".to_string(),
                    text: "今天天气怎么样？".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                6,
                1_700_000_000_500,
                SignalingPayload::SoftPause {
                    turn_id: "t-1".to_string(),
                    fade_out_ms: 30,
                },
            ),
            VoiceSignalingEvent::new(
                7,
                1_700_000_000_560,
                SignalingPayload::ResumePlayback {
                    turn_id: "t-1".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                8,
                1_700_000_000_700,
                SignalingPayload::HardCancel {
                    turn_id: "t-1".to_string(),
                    reason: "sustained_user_speech".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                9,
                1_700_000_000_800,
                SignalingPayload::AssistantToken {
                    turn_id: "t-2".to_string(),
                    text: "今天晴朗微风。".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                10,
                1_700_000_001_100,
                SignalingPayload::TurnDone {
                    turn_id: "t-2".to_string(),
                    ttfa_ms: 280,
                    e2e_ms: 850,
                },
            ),
            VoiceSignalingEvent::new(
                11,
                1_700_000_001_200,
                SignalingPayload::Error {
                    code: "TTS_STREAM_ERROR".to_string(),
                    message: "CosyVoice2 backend unavailable".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                12,
                1_700_000_001_300,
                SignalingPayload::CallState {
                    call_id: "call-01".to_string(),
                    state: "active".to_string(),
                    phone_number: "13800138000".to_string(),
                    contact_name: "张师傅".to_string(),
                    driver: "bluez_hfp".to_string(),
                    reason: String::new(),
                    duration_ms: 1500,
                },
            ),
            VoiceSignalingEvent::new(
                13,
                1_700_000_001_400,
                SignalingPayload::DtmfSent {
                    call_id: "call-01".to_string(),
                    digit: "0".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                14,
                1_700_000_001_500,
                SignalingPayload::WhisperAck {
                    text: "同意改七点".to_string(),
                    speak_now: true,
                },
            ),
        ];

        for ev in events {
            let json = ev.to_json();
            let decoded = VoiceSignalingEvent::from_json(&json)
                .unwrap_or_else(|e| panic!("failed to decode {}: {}", json, e));
            assert_eq!(decoded, ev);
        }
    }

    #[test]
    fn wire_format_matches_proto3_oneof_json() {
        let ev = VoiceSignalingEvent::new(
            7,
            1_700_000_000_100,
            SignalingPayload::TurnStart {
                turn_id: "t-7".to_string(),
            },
        );
        let v: serde_json::Value = serde_json::from_str(&ev.to_json()).unwrap();
        assert_eq!(v["seq"], 7);
        assert_eq!(v["timestamp_ms"], 1_700_000_000_100i64);
        assert_eq!(v["turn_start"]["turn_id"], "t-7");
    }

    #[test]
    fn roundtrip_all_four_client_control_commands() {
        let mut models = serde_json::Map::new();
        models.insert("chat".to_string(), serde_json::Value::String("deepseek".to_string()));
        let commands = vec![
            ClientControlCommand::SessionStart {
                thread_id: Some("th-1".to_string()),
                system_model_id: Some("local:cosyvoice2:my_voice".to_string()),
                voice_id: None,
                speed: Some(1.1),
                asr_mode: Some("dual".to_string()),
                models: Some(models),
                kb_ids: Some(vec!["kb-1".to_string(), "kb-2".to_string()]),
            },
            ClientControlCommand::TextTurn {
                text: "你好".to_string(),
            },
            ClientControlCommand::Interrupt,
            ClientControlCommand::SpeechEnd,
            ClientControlCommand::CallActive {
                opening_line: Some("您好，请问是快递师傅吗？".to_string()),
            },
            ClientControlCommand::HumanTakeover { active: true },
            ClientControlCommand::SendDtmf {
                digits: "10#".to_string(),
            },
            ClientControlCommand::WhisperHint {
                text: "同意改七点".to_string(),
                speak_now: false,
            },
            ClientControlCommand::HangupCall {
                reason: Some("user_hangup".to_string()),
            },
        ];

        for cmd in commands {
            let json = cmd.to_json();
            let decoded = ClientControlCommand::from_json(&json)
                .unwrap_or_else(|e| panic!("failed to decode {}: {}", json, e));
            assert_eq!(decoded, cmd);
        }
    }

    #[test]
    fn decode_handles_unicode_escapes_and_rejects_malformed_json() {
        let raw = r#"{"seq": 42, "timestamp_ms": 999, "assistant_token": {"turn_id": "t-9", "text": "\u4f60\u597d\uD83D\uDE00"}}"#;
        let ev = VoiceSignalingEvent::from_json(raw).expect("valid unicode escapes");
        assert_eq!(
            ev.payload,
            SignalingPayload::AssistantToken {
                turn_id: "t-9".to_string(),
                text: "你好😀".to_string(),
            }
        );

        assert!(VoiceSignalingEvent::from_json(r#"{"seq":1,"timestamp_ms":2}"#).is_err());
        assert!(VoiceSignalingEvent::from_json(
            r#"{"seq":"bad","timestamp_ms":2,"resume_playback":{"turn_id":"t1"}}"#
        )
        .is_err());
    }
}
