//! `ai-runtime` — agent-react pure-Rust AI orchestration, hybrid RAG retrieval,
//! voice inference bridge, RabbitMQ worker library, and production HTTP/SSE/PCM adapters.
//!
//! Design invariants:
//! - No LangGraph state-graph runtime and no global `RunGate` write lock:
//!   lightweight turn-scoped `AgentLoop` with plaintext relational persistence callbacks.
//! - Voice pipeline disables knowledge-base RAG by default (`DEFAULT_VOICE_RAG_ENABLED = false`),
//!   preserving an empty toolset on voice LLM calls while allowing runtime opt-in via config.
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
