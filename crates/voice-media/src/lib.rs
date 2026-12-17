//! Low-latency Rust LiveKit WebRTC media gateway for agent-react v2.

pub mod asr_pipeline;
pub mod asr_sensevoice;
pub mod asr_streaming;
pub mod audio;
pub mod control_tags;
pub mod denoiser;
pub mod greeting;
pub mod llm_client;
pub mod playback;
pub mod pstn_policy;
pub mod replay;
pub mod rtc;
pub mod rtc_control;
pub mod sherpa_ffi;
pub mod signaling;
pub mod timeline;
pub mod truncation;
pub mod tts_client;
pub mod turn;
pub mod turn_detector;
pub mod vad;
pub mod vad_silero;

/// Backward-compatible alias for the modularized `rtc` engine.
pub use rtc as rtc_engine;
