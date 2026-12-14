//! `ai-runtime` — agent-react pure-Rust AI orchestration, hybrid RAG retrieval,
//! voice inference bridge, RabbitMQ worker library, and production HTTP/SSE/PCM adapters.
//!
//! Design invariants:
//! - Zero external crate dependencies (pure Rust `std`, compatible with `rustc 1.63.0`).
//! - No LangGraph state-graph runtime and no global `RunGate` write lock:
//!   lightweight turn-scoped `AgentLoop` with plaintext relational persistence callbacks.
//! - Voice pipeline strictly disables knowledge-base RAG (`VOICE_RAG_ENABLED = false`),
//!   enforcing an empty toolset at both compile time and runtime.
//! - CosyVoice2-0.5B TTS forbids silent cross-voice or cross-engine fallback,
//!   returning `Err(TtsError::Unavailable(_))` on inference failure and enforcing
//!   native 24 kHz mono s16le PCM output.

pub mod agent;
pub mod context;
pub mod graph;
pub mod http_client;
pub mod json_lite;
pub mod prod_adapters;
pub mod rag;
pub mod voice_bridge;
pub mod workers;
