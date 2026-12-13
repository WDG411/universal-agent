//! `voice-media` — Independent low-latency real-time voice media engine for agent-react.
//!
//! Pure Rust standard library (zero external crate dependencies) with trait abstractions
//! for LiveKit tracks, ONNX Runtime (Silero VAD / Semantic Turn Detector), and `ai-engine` gRPC.

pub mod audio;
pub mod livekit_bridge;
pub mod session;
pub mod signaling;
pub mod turn;
pub mod vad;
