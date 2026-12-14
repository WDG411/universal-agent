//! Production HTTP/SSE/PCM protocol adapters for `ai-runtime`.
//!
//! Backed by the pooled `reqwest::blocking` `HttpClient`:
//! - `OpenAiSseLlmClient`: OpenAI / DashScope-compatible `/v1/chat/completions` streaming SSE adapter.
//! - `CosyVoice2HttpClient`: Local `cosyvoice-tts.service` (`http://127.0.0.1:19880`) streaming
//!   24 kHz mono s16le PCM adapter with strict fail-fast (`TtsError::Unavailable`, zero fallback).
//! - `MilvusHttpHybridStore`: Milvus v2 REST `/v2/vectordb/entities/hybrid_search` dense + sparse
//!   hybrid recall adapter (strictly text-chat only).
//! - `MinioHttpPromptStore`: MinIO S3 REST object store adapter for pre-encoded speaker prompts.

pub mod llm_sse;
pub mod milvus;
pub mod minio_cosyvoice;

#[cfg(test)]
mod tests;

pub use llm_sse::{OpenAiSseConfig, OpenAiSseLlmClient};
pub use milvus::{MilvusHttpConfig, MilvusHttpHybridStore};
pub use minio_cosyvoice::{
    CosyVoice2HttpClient, CosyVoice2HttpConfig, MinioHttpConfig, MinioHttpPromptStore,
};
