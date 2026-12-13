//! Production HTTP/SSE/PCM protocol adapters for `ai-runtime`.
//!
//! Pure Rust standard library (zero external crate dependencies, `rustc 1.63.0` compatible):
//! - `OpenAiSseLlmClient`: OpenAI / DashScope-compatible `/v1/chat/completions` streaming SSE adapter.
//! - `CosyVoice2HttpClient`: Local `cosyvoice-tts.service` (`http://127.0.0.1:19880`) streaming
//!   24 kHz mono s16le PCM adapter with strict fail-fast (`TtsError::Unavailable`, zero fallback).
//! - `MilvusHttpHybridStore`: Milvus v2 REST `/v2/vectordb/entities/hybrid_search` dense + sparse
//!   hybrid recall adapter (strictly text-chat only).
//! - `MinioHttpPromptStore`: MinIO S3 REST object store adapter for pre-encoded speaker prompts.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::agent::{
    AgentError, LlmClient, LlmEvent, LlmRequest, Role, TokenUsage, ToolCallRequest,
};
use crate::http_client::{HttpClient, HttpClientConfig, HttpError, HttpRequest};
use crate::rag::{
    ChatChannel, IndexedChildChunk, MilvusHybridStore, ParentChunk, RagError, SourceAnchor,
    SparseVector, VectorHit,
};
use crate::voice_bridge::{
    AudioChunk, CancellationToken, CosyVoice2Client, MinioPromptStore, PcmFormat,
    SpeakerPromptFeatures, TtsError, COSYVOICE2_CHANNELS, COSYVOICE2_DEFAULT_ENDPOINT,
    COSYVOICE2_SAMPLE_RATE_HZ,
};

// ============================================================================
// 1. OpenAI / DashScope Compatible Streaming SSE LLM Adapter
// ============================================================================

/// Configuration for `OpenAiSseLlmClient`.
#[derive(Debug, Clone)]
pub struct OpenAiSseConfig {
    pub base_url: String,
    pub api_key: String,
    pub default_model: String,
    pub http_config: HttpClientConfig,
}

impl Default for OpenAiSseConfig {
    fn default() -> Self {
        Self {
            base_url: String::from("http://127.0.0.1:8080"),
            api_key: String::new(),
            default_model: String::from("qwen-plus"),
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production streaming SSE client targeting OpenAI / DashScope `/v1/chat/completions`.
#[derive(Debug, Clone)]
pub struct OpenAiSseLlmClient {
    config: OpenAiSseConfig,
    http: HttpClient,
}

impl OpenAiSseLlmClient {
    pub fn new(config: OpenAiSseConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn completions_url(&self) -> String {
        let trimmed = self.config.base_url.trim_end_matches('/');
        if trimmed.ends_with("/v1/chat/completions") {
            trimmed.to_string()
        } else if trimmed.ends_with("/v1") {
            format!("{}/chat/completions", trimmed)
        } else {
            format!("{}/v1/chat/completions", trimmed)
        }
    }

    fn build_request_json(&self, request: &LlmRequest) -> String {
        let model = if request.model.trim().is_empty() {
            self.config.default_model.as_str()
        } else {
            request.model.as_str()
        };

        let mut out = String::with_capacity(512);
        out.push_str("{\"model\":");
        push_json_string(&mut out, model);
        out.push_str(",\"stream\":true,\"temperature\":");
        let whole = request.temperature_tenths / 10;
        let frac = request.temperature_tenths % 10;
        out.push_str(&format!("{}.{}", whole, frac));

        if let Some(max_tok) = request.max_tokens {
            out.push_str(",\"max_tokens\":");
            out.push_str(&max_tok.to_string());
        }

        out.push_str(",\"messages\":[");
        for (i, msg) in request.messages.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"role\":");
            push_json_string(&mut out, msg.role.as_str());
            out.push_str(",\"content\":");
            push_json_string(&mut out, &msg.content);
            if msg.role == Role::Tool {
                if let Some(ref cid) = msg.tool_call_id {
                    out.push_str(",\"tool_call_id\":");
                    push_json_string(&mut out, cid);
                }
                if let Some(ref name) = msg.tool_name {
                    out.push_str(",\"name\":");
                    push_json_string(&mut out, name);
                }
            }
            out.push('}');
        }
        out.push(']');

        if !request.tools.is_empty() {
            out.push_str(",\"tools\":[");
            for (i, spec) in request.tools.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"type\":\"function\",\"function\":{\"name\":");
                push_json_string(&mut out, &spec.name);
                out.push_str(",\"description\":");
                push_json_string(&mut out, &spec.description);
                out.push_str(",\"parameters\":");
                let schema = spec.parameters_json_schema.trim();
                if schema.starts_with('{') && schema.ends_with('}') {
                    out.push_str(schema);
                } else {
                    out.push_str("{\"type\":\"object\"}");
                }
                out.push_str("}}");
            }
            out.push(']');
        }

        out.push('}');
        out
    }
}

#[derive(Default)]
struct PendingToolCall {
    call_id: String,
    name: String,
    arguments: String,
}

impl LlmClient for OpenAiSseLlmClient {
    fn stream_completion(
        &self,
        request: &LlmRequest,
        cancel: Option<&Arc<AtomicBool>>,
        on_event: &mut dyn FnMut(LlmEvent),
    ) -> Result<(), AgentError> {
        if is_flag_cancelled(cancel) {
            return Err(AgentError::Cancelled);
        }

        let body_json = self.build_request_json(request);
        let mut http_req = HttpRequest::post(self.completions_url(), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "text/event-stream");
        if !self.config.api_key.is_empty() {
            http_req = http_req.with_header(
                "Authorization",
                format!("Bearer {}", self.config.api_key),
            );
        }

        let mut pending_tools: BTreeMap<usize, PendingToolCall> = BTreeMap::new();
        let mut emitted_done = false;

        let res = self.http.stream_sse(&http_req, cancel, &mut |data| {
            if is_flag_cancelled(cancel) {
                return Err(HttpError::Cancelled);
            }
            let payload = data.trim();
            if payload.is_empty() {
                return Ok(true);
            }
            if payload == "[DONE]" {
                flush_pending_tools(&mut pending_tools, on_event);
                on_event(LlmEvent::Done);
                emitted_done = true;
                return Ok(false);
            }

            let val = parse_json(payload).map_err(|e| {
                HttpError::Protocol(format!("malformed OpenAI SSE JSON: {}", e))
            })?;
            let root = match val.as_object() {
                Some(o) => o,
                None => return Ok(true),
            };

            if let Some(usage_obj) = obj_get(root, "usage").and_then(JsonValue::as_object) {
                let prompt_tokens = obj_get_u64(usage_obj, "prompt_tokens").unwrap_or(0) as u32;
                let completion_tokens =
                    obj_get_u64(usage_obj, "completion_tokens").unwrap_or(0) as u32;
                if prompt_tokens > 0 || completion_tokens > 0 {
                    on_event(LlmEvent::Usage(TokenUsage {
                        prompt_tokens,
                        completion_tokens,
                    }));
                }
            }

            if let Some(choices) = obj_get(root, "choices").and_then(JsonValue::as_array) {
                if let Some(first) = choices.first().and_then(JsonValue::as_object) {
                    if let Some(delta) = obj_get(first, "delta").and_then(JsonValue::as_object) {
                        if let Some(content) = obj_get_str(delta, "content") {
                            if !content.is_empty() {
                                on_event(LlmEvent::Token(content.to_string()));
                            }
                        }

                        if let Some(tool_calls) =
                            obj_get(delta, "tool_calls").and_then(JsonValue::as_array)
                        {
                            for (fallback_idx, tc_val) in tool_calls.iter().enumerate() {
                                if let Some(tc_obj) = tc_val.as_object() {
                                    let idx = obj_get_u64(tc_obj, "index")
                                        .map(|n| n as usize)
                                        .unwrap_or(fallback_idx);
                                    let entry = pending_tools.entry(idx).or_default();
                                    if let Some(id) = obj_get_str(tc_obj, "id") {
                                        if !id.is_empty() {
                                            entry.call_id = id.to_string();
                                        }
                                    }
                                    if let Some(func) =
                                        obj_get(tc_obj, "function").and_then(JsonValue::as_object)
                                    {
                                        if let Some(name) = obj_get_str(func, "name") {
                                            if !name.is_empty() {
                                                entry.name.push_str(name);
                                            }
                                        }
                                        if let Some(args) = obj_get_str(func, "arguments") {
                                            entry.arguments.push_str(args);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Ok(true)
        });

        match res {
            Ok(_) => {
                if !emitted_done {
                    flush_pending_tools(&mut pending_tools, on_event);
                    on_event(LlmEvent::Done);
                }
                Ok(())
            }
            Err(HttpError::Cancelled) => Err(AgentError::Cancelled),
            Err(err) => Err(AgentError::LlmTransport(err.to_string())),
        }
    }
}

fn flush_pending_tools(
    pending: &mut BTreeMap<usize, PendingToolCall>,
    on_event: &mut dyn FnMut(LlmEvent),
) {
    let items: Vec<(usize, PendingToolCall)> = std::mem::take(pending).into_iter().collect();
    for (idx, tc) in items {
        if !tc.name.is_empty() {
            let call_id = if tc.call_id.is_empty() {
                format!("call_{}", idx)
            } else {
                tc.call_id
            };
            let arguments_json = if tc.arguments.is_empty() {
                String::from("{}")
            } else {
                tc.arguments
            };
            on_event(LlmEvent::ToolCall(ToolCallRequest {
                call_id,
                name: tc.name,
                arguments_json,
            }));
        }
    }
}

// ============================================================================
// 2. CosyVoice2-0.5B (:19880) Streaming 24kHz PCM HTTP Adapter
// ============================================================================

/// Configuration for `CosyVoice2HttpClient`.
#[derive(Debug, Clone)]
pub struct CosyVoice2HttpConfig {
    pub endpoint: String,
    pub synthesize_path: String,
    /// Streaming PCM chunk read size in bytes (must be even for s16le; default 960 = 20ms @ 24kHz).
    pub pcm_chunk_bytes: usize,
    pub http_config: HttpClientConfig,
}

impl Default for CosyVoice2HttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from(COSYVOICE2_DEFAULT_ENDPOINT),
            synthesize_path: String::from("/v1/tts/stream"),
            pcm_chunk_bytes: 960,
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production HTTP streaming client for local Dell G15 `cosyvoice-tts.service` (`:19880`).
///
/// Strict reliability contract:
/// - Always requests native 24 kHz mono s16le PCM.
/// - Any non-200 HTTP status, empty PCM stream, or network/protocol failure explicitly
///   returns `Err(TtsError::Unavailable(_))` with ZERO silent cross-voice/engine fallback.
#[derive(Debug, Clone)]
pub struct CosyVoice2HttpClient {
    config: CosyVoice2HttpConfig,
    http: HttpClient,
}

impl CosyVoice2HttpClient {
    pub fn new(config: CosyVoice2HttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn synthesize_url(&self) -> String {
        let base = self.config.endpoint.trim_end_matches('/');
        let path = self.config.synthesize_path.trim_start_matches('/');
        format!("{}/{}", base, path)
    }

    fn build_request_json(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
    ) -> String {
        let joined = text_deltas.join("");
        let mut out = String::with_capacity(256 + joined.len());
        out.push_str("{\"voice_id\":");
        push_json_string(&mut out, &speaker.voice_id);
        out.push_str(",\"prompt_text\":");
        push_json_string(&mut out, &speaker.prompt_text);
        out.push_str(",\"minio_object_key\":");
        push_json_string(&mut out, &speaker.minio_object_key);
        out.push_str(",\"sample_rate\":");
        out.push_str(&COSYVOICE2_SAMPLE_RATE_HZ.to_string());
        out.push_str(",\"channels\":");
        out.push_str(&COSYVOICE2_CHANNELS.to_string());
        out.push_str(",\"format\":\"pcm_s16le\",\"text\":");
        push_json_string(&mut out, &joined);
        out.push_str(",\"text_deltas\":[");
        for (i, d) in text_deltas.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, d);
        }
        out.push_str("]}");
        out
    }
}

impl CosyVoice2Client for CosyVoice2HttpClient {
    fn endpoint(&self) -> &str {
        &self.config.endpoint
    }

    fn stream_synthesize(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioChunk),
    ) -> Result<(), TtsError> {
        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }

        let has_non_empty = text_deltas.iter().any(|d| !d.trim().is_empty());
        if !has_non_empty {
            return Err(TtsError::Unavailable(String::from(
                "empty text_deltas passed to CosyVoice2HttpClient",
            )));
        }

        let body_json = self.build_request_json(speaker, text_deltas);
        let req = HttpRequest::post(self.synthesize_url(), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "audio/pcm");

        let read_chunk_size = (self.config.pcm_chunk_bytes.max(64)) & !1;
        let mut seq: u64 = 0;
        let mut carry_byte: Option<u8> = None;
        let mut contract_err: Option<TtsError> = None;

        let res = self.http.stream_binary_chunks(
            &req,
            read_chunk_size,
            Some(cancel.as_arc()),
            &mut |raw| {
                if cancel.is_cancelled() {
                    return Err(HttpError::Cancelled);
                }

                let mut bytes = Vec::with_capacity(raw.len() + 1);
                if let Some(prev) = carry_byte.take() {
                    bytes.push(prev);
                }
                bytes.extend_from_slice(raw);

                if bytes.len() % 2 == 1 {
                    carry_byte = bytes.pop();
                }

                if bytes.is_empty() {
                    return Ok(true);
                }

                let chunk = AudioChunk {
                    sample_rate_hz: COSYVOICE2_SAMPLE_RATE_HZ,
                    channels: COSYVOICE2_CHANNELS,
                    format: PcmFormat::S16Le,
                    pcm_bytes: bytes,
                    seq,
                    is_final: false,
                };
                if let Err(err) = chunk.validate_contract() {
                    contract_err = Some(err);
                    return Ok(false);
                }

                seq += 1;
                on_chunk(chunk);
                Ok(true)
            },
        );

        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }
        if let Some(err) = contract_err {
            return Err(err);
        }

        match res {
            Ok(summary) => {
                if summary.status != 200 {
                    return Err(TtsError::Unavailable(format!(
                        "CosyVoice2 returned unexpected HTTP {}",
                        summary.status
                    )));
                }
                if carry_byte.is_some() {
                    return Err(TtsError::InvalidAudioContract(String::from(
                        "trailing odd byte in s16le PCM stream",
                    )));
                }
                if summary.total_bytes == 0 || seq == 0 {
                    return Err(TtsError::Unavailable(format!(
                        "CosyVoice2 returned empty PCM stream for voice '{}'",
                        speaker.voice_id
                    )));
                }
                Ok(())
            }
            Err(HttpError::Cancelled) => Err(TtsError::Cancelled),
            Err(HttpError::HttpStatus { status, body }) => Err(TtsError::Unavailable(format!(
                "CosyVoice2 HTTP {} for voice '{}': {}",
                status, speaker.voice_id, body
            ))),
            Err(err) => Err(TtsError::Unavailable(format!(
                "CosyVoice2 transport failure for voice '{}': {}",
                speaker.voice_id, err
            ))),
        }
    }
}

// ============================================================================
// 3. Milvus v2 REST Hybrid Search Store Adapter (Text-Chat Only)
// ============================================================================

/// Configuration for `MilvusHttpHybridStore`.
#[derive(Debug, Clone)]
pub struct MilvusHttpConfig {
    pub endpoint: String,
    pub token: Option<String>,
    pub db_name: String,
    pub collection_prefix: String,
    pub dense_field: String,
    pub sparse_field: String,
    pub http_config: HttpClientConfig,
}

impl Default for MilvusHttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from("http://127.0.0.1:19530"),
            token: None,
            db_name: String::from("default"),
            collection_prefix: String::from("kb_"),
            dense_field: String::from("dense_vector"),
            sparse_field: String::from("sparse_vector"),
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production Milvus v2 REST adapter targeting `/v2/vectordb/entities/hybrid_search`.
///
/// Strictly restricted to text chat (`ChatChannel::Voice` is rejected with
/// `RagError::VoiceChannelForbidden`).
#[derive(Debug, Clone)]
pub struct MilvusHttpHybridStore {
    config: MilvusHttpConfig,
    http: HttpClient,
}

impl MilvusHttpHybridStore {
    pub fn new(config: MilvusHttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn collection_name(&self, kb_id: &str) -> String {
        format!("{}{}", self.config.collection_prefix, kb_id)
    }

    pub fn parent_collection_name(&self, kb_id: &str) -> String {
        format!("{}{}_parents", self.config.collection_prefix, kb_id)
    }

    fn url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.config.endpoint.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    fn post_milvus_json(&self, path: &str, body_json: String) -> Result<JsonValue, RagError> {
        let mut req = HttpRequest::post(self.url(path), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "application/json");
        if let Some(ref tok) = self.config.token {
            if !tok.is_empty() {
                req = req.with_header("Authorization", format!("Bearer {}", tok));
            }
        }

        let resp = self
            .http
            .send(&req, None)
            .map_err(|e| RagError::VectorStoreFailed(e.to_string()))?;
        if resp.status != 200 {
            return Err(RagError::VectorStoreFailed(format!(
                "Milvus HTTP {}: {}",
                resp.status,
                resp.body_text_lossy()
            )));
        }

        let body_str = resp.body_text_lossy();
        let parsed = parse_json(&body_str)
            .map_err(|e| RagError::VectorStoreFailed(format!("invalid Milvus JSON: {}", e)))?;
        if let Some(obj) = parsed.as_object() {
            if let Some(code) = obj_get_i64(obj, "code") {
                if code != 0 {
                    let msg = obj_get_str(obj, "message").unwrap_or("unknown Milvus error");
                    return Err(RagError::VectorStoreFailed(format!(
                        "Milvus code {}: {}",
                        code, msg
                    )));
                }
            }
        }
        Ok(parsed)
    }

    /// Executes native Milvus v2 dense + sparse hybrid recall via `/v2/vectordb/entities/hybrid_search`.
    /// Strictly rejects `ChatChannel::Voice`.
    pub fn hybrid_search(
        &self,
        channel: ChatChannel,
        kb_id: &str,
        query_dense: &[f32],
        query_sparse: &SparseVector,
        top_k: usize,
        rrf_k: f32,
    ) -> Result<Vec<VectorHit>, RagError> {
        if channel == ChatChannel::Voice {
            return Err(RagError::VoiceChannelForbidden);
        }

        let mut searches = Vec::new();
        if !query_dense.is_empty() {
            searches.push(format_dense_search_item(
                &self.config.dense_field,
                query_dense,
                top_k,
            ));
        }
        if !query_sparse.is_empty() {
            searches.push(format_sparse_search_item(
                &self.config.sparse_field,
                query_sparse,
                top_k,
            ));
        }
        if searches.is_empty() {
            return Ok(Vec::new());
        }

        let k = if rrf_k <= 0.0 { 60.0 } else { rrf_k };
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, k);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn build_hybrid_search_body(
        &self,
        kb_id: &str,
        search_items: &[String],
        limit: usize,
        rrf_k: f32,
    ) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.collection_name(kb_id));
        out.push_str(",\"search\":[");
        for (i, item) in search_items.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(item);
        }
        out.push_str("],\"rerank\":{\"strategy\":\"rrf\",\"params\":{\"k\":");
        push_json_f32(&mut out, rrf_k);
        out.push_str("}},\"limit\":");
        out.push_str(&limit.to_string());
        out.push_str(
            ",\"outputFields\":[\"chunk_id\",\"parent_id\",\"contextualized_text\",\"raw_text\",\"doc_id\",\"doc_title\",\"page_number\",\"paragraph_start\",\"paragraph_end\",\"section_heading\"]}",
        );
        out
    }
}

impl MilvusHybridStore for MilvusHttpHybridStore {
    fn upsert_chunks(
        &self,
        kb_id: &str,
        parents: &[ParentChunk],
        children: &[IndexedChildChunk],
    ) -> Result<usize, RagError> {
        if !parents.is_empty() {
            let mut out = String::with_capacity(256 + parents.len() * 128);
            out.push_str("{\"dbName\":");
            push_json_string(&mut out, &self.config.db_name);
            out.push_str(",\"collectionName\":");
            push_json_string(&mut out, &self.parent_collection_name(kb_id));
            out.push_str(",\"data\":[");
            for (i, p) in parents.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"parent_id\":");
                push_json_string(&mut out, &p.parent_id);
                out.push_str(",\"doc_id\":");
                push_json_string(&mut out, &p.doc_id);
                out.push_str(",\"text\":");
                push_json_string(&mut out, &p.text);
                out.push_str(",\"doc_title\":");
                push_json_string(&mut out, &p.anchor.doc_title);
                out.push_str(",\"page_number\":");
                out.push_str(&p.anchor.page_number.to_string());
                out.push_str(",\"paragraph_start\":");
                out.push_str(&p.anchor.paragraph_start.to_string());
                out.push_str(",\"paragraph_end\":");
                out.push_str(&p.anchor.paragraph_end.to_string());
                if let Some(ref h) = p.anchor.section_heading {
                    out.push_str(",\"section_heading\":");
                    push_json_string(&mut out, h);
                }
                out.push('}');
            }
            out.push_str("]}");
            let _ = self.post_milvus_json("/v2/vectordb/entities/upsert", out)?;
        }

        if children.is_empty() {
            return Ok(0);
        }

        let mut out = String::with_capacity(256 + children.len() * 256);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.collection_name(kb_id));
        out.push_str(",\"data\":[");
        for (i, item) in children.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let c = &item.chunk;
            out.push_str("{\"chunk_id\":");
            push_json_string(&mut out, &c.chunk_id);
            out.push_str(",\"parent_id\":");
            push_json_string(&mut out, &c.parent_id);
            out.push_str(",\"contextualized_text\":");
            push_json_string(&mut out, &c.contextualized_text);
            out.push_str(",\"raw_text\":");
            push_json_string(&mut out, &c.raw_text);
            out.push_str(",\"doc_id\":");
            push_json_string(&mut out, &c.anchor.doc_id);
            out.push_str(",\"doc_title\":");
            push_json_string(&mut out, &c.anchor.doc_title);
            out.push_str(",\"page_number\":");
            out.push_str(&c.anchor.page_number.to_string());
            out.push_str(",\"paragraph_start\":");
            out.push_str(&c.anchor.paragraph_start.to_string());
            out.push_str(",\"paragraph_end\":");
            push_json_string_or_u32(&mut out, c.anchor.paragraph_end);
            if let Some(ref h) = c.anchor.section_heading {
                out.push_str(",\"section_heading\":");
                push_json_string(&mut out, h);
            }
            out.push(',');
            push_json_string(&mut out, &self.config.dense_field);
            out.push(':');
            push_f32_array(&mut out, &item.dense_vector);
            out.push(',');
            push_json_string(&mut out, &self.config.sparse_field);
            out.push(':');
            push_sparse_object(&mut out, &item.sparse_vector);
            out.push('}');
        }
        out.push_str("]}");

        let _ = self.post_milvus_json("/v2/vectordb/entities/upsert", out)?;
        Ok(children.len())
    }

    fn search_dense(
        &self,
        kb_id: &str,
        query_dense: &[f32],
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError> {
        if query_dense.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let searches = vec![format_dense_search_item(
            &self.config.dense_field,
            query_dense,
            top_k,
        )];
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, 60.0);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn search_sparse(
        &self,
        kb_id: &str,
        query_sparse: &SparseVector,
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError> {
        if query_sparse.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let searches = vec![format_sparse_search_item(
            &self.config.sparse_field,
            query_sparse,
            top_k,
        )];
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, 60.0);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn get_parents(
        &self,
        kb_id: &str,
        parent_ids: &[String],
    ) -> Result<HashMap<String, ParentChunk>, RagError> {
        if parent_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = String::with_capacity(192);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.parent_collection_name(kb_id));
        out.push_str(",\"id\":[");
        for (i, pid) in parent_ids.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, pid);
        }
        out.push_str(
            "],\"outputFields\":[\"parent_id\",\"doc_id\",\"text\",\"doc_title\",\"page_number\",\"paragraph_start\",\"paragraph_end\",\"section_heading\"]}",
        );

        let parsed = self.post_milvus_json("/v2/vectordb/entities/get", out)?;
        let mut map = HashMap::new();
        if let Some(root) = parsed.as_object() {
            if let Some(items) = obj_get(root, "data").and_then(JsonValue::as_array) {
                for item in items {
                    if let Some(obj) = item.as_object() {
                        let parent_id = match obj_get_str(obj, "parent_id") {
                            Some(s) => s.to_string(),
                            None => continue,
                        };
                        let doc_id = obj_get_str(obj, "doc_id").unwrap_or("").to_string();
                        let text = obj_get_str(obj, "text").unwrap_or("").to_string();
                        let doc_title = obj_get_str(obj, "doc_title").unwrap_or("").to_string();
                        let page_number = obj_get_u64(obj, "page_number").unwrap_or(1) as u32;
                        let paragraph_start =
                            obj_get_u64(obj, "paragraph_start").unwrap_or(1) as u32;
                        let paragraph_end =
                            obj_get_u64(obj, "paragraph_end").unwrap_or(paragraph_start as u64)
                                as u32;
                        let section_heading =
                            obj_get_str(obj, "section_heading").map(|s| s.to_string());

                        map.insert(
                            parent_id.clone(),
                            ParentChunk {
                                parent_id,
                                doc_id: doc_id.clone(),
                                text,
                                anchor: SourceAnchor {
                                    doc_id,
                                    doc_title,
                                    page_number,
                                    paragraph_start,
                                    paragraph_end,
                                    section_heading,
                                },
                            },
                        );
                    }
                }
            }
        }
        Ok(map)
    }
}

fn format_dense_search_item(field: &str, query_dense: &[f32], limit: usize) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"data\":[");
    push_f32_array(&mut out, query_dense);
    out.push_str("],\"annsField\":");
    push_json_string(&mut out, field);
    out.push_str(",\"limit\":");
    out.push_str(&limit.to_string());
    out.push_str(",\"metricType\":\"COSINE\"}");
    out
}

fn format_sparse_search_item(field: &str, query_sparse: &SparseVector, limit: usize) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"data\":[");
    push_sparse_object(&mut out, query_sparse);
    out.push_str("],\"annsField\":");
    push_json_string(&mut out, field);
    out.push_str(",\"limit\":");
    out.push_str(&limit.to_string());
    out.push_str(",\"metricType\":\"IP\"}");
    out
}

fn parse_milvus_vector_hits(parsed: &JsonValue) -> Result<Vec<VectorHit>, RagError> {
    let root = parsed
        .as_object()
        .ok_or_else(|| RagError::VectorStoreFailed(String::from("Milvus response not an object")))?;
    let data = match obj_get(root, "data").and_then(JsonValue::as_array) {
        Some(arr) => arr,
        None => return Ok(Vec::new()),
    };

    let mut hits = Vec::with_capacity(data.len());
    for entry in data {
        let obj = match entry.as_object() {
            Some(o) => o,
            None => continue,
        };
        let chunk_id = match obj_get_str(obj, "chunk_id").or_else(|| obj_get_str(obj, "id")) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let parent_id = obj_get_str(obj, "parent_id").unwrap_or("").to_string();
        let contextualized_text = obj_get_str(obj, "contextualized_text")
            .unwrap_or("")
            .to_string();
        let raw_text = obj_get_str(obj, "raw_text").unwrap_or("").to_string();
        let score = obj_get_f32(obj, "distance")
            .or_else(|| obj_get_f32(obj, "score"))
            .unwrap_or(0.0);
        let doc_id = obj_get_str(obj, "doc_id").unwrap_or("").to_string();
        let doc_title = obj_get_str(obj, "doc_title").unwrap_or("").to_string();
        let page_number = obj_get_u64(obj, "page_number").unwrap_or(1) as u32;
        let paragraph_start = obj_get_u64(obj, "paragraph_start").unwrap_or(1) as u32;
        let paragraph_end =
            obj_get_u64(obj, "paragraph_end").unwrap_or(paragraph_start as u64) as u32;
        let section_heading = obj_get_str(obj, "section_heading").map(|s| s.to_string());

        hits.push(VectorHit {
            chunk_id,
            parent_id,
            contextualized_text,
            raw_text,
            score,
            anchor: SourceAnchor {
                doc_id,
                doc_title,
                page_number,
                paragraph_start,
                paragraph_end,
                section_heading,
            },
        });
    }
    Ok(hits)
}

// ============================================================================
// 4. MinIO S3 REST Prompt Store Adapter
// ============================================================================

/// Configuration for `MinioHttpPromptStore`.
#[derive(Debug, Clone)]
pub struct MinioHttpConfig {
    pub endpoint: String,
    pub bucket: String,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub http_config: HttpClientConfig,
}

impl Default for MinioHttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from("http://127.0.0.1:9000"),
            bucket: String::from("voice-prompts"),
            access_key: None,
            secret_key: None,
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production MinIO S3 REST adapter for reading/writing pre-encoded speaker prompt features.
#[derive(Debug, Clone)]
pub struct MinioHttpPromptStore {
    config: MinioHttpConfig,
    http: HttpClient,
}

impl MinioHttpPromptStore {
    pub fn new(config: MinioHttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn object_url(&self, key: &str) -> String {
        let base = self.config.endpoint.trim_end_matches('/');
        let bucket = self.config.bucket.trim_matches('/');
        let clean_key = key.trim_start_matches('/');
        format!("{}/{}/{}", base, bucket, clean_key)
    }

    fn apply_auth(&self, mut req: HttpRequest) -> HttpRequest {
        if let Some(ref ak) = self.config.access_key {
            if !ak.is_empty() {
                req = req.with_header("X-Minio-Access-Key", ak.clone());
                if let Some(ref sk) = self.config.secret_key {
                    req = req.with_header("Authorization", format!("Basic {}:{}", ak, sk));
                }
            }
        }
        req
    }
}

impl MinioPromptStore for MinioHttpPromptStore {
    fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let req = self.apply_auth(HttpRequest::get(self.object_url(key)));
        let resp = self.http.send(&req, None).map_err(|e| e.to_string())?;
        match resp.status {
            200 => Ok(Some(resp.body)),
            404 => Ok(None),
            code => Err(format!(
                "MinIO GET '{}' failed with HTTP {}: {}",
                key,
                code,
                resp.body_text_lossy()
            )),
        }
    }

    fn put_object(&self, key: &str, data: &[u8]) -> Result<(), String> {
        let req = self.apply_auth(
            HttpRequest::put(self.object_url(key), data.to_vec())
                .with_header("Content-Type", "application/octet-stream"),
        );
        let resp = self.http.send(&req, None).map_err(|e| e.to_string())?;
        if matches!(resp.status, 200 | 201 | 204) {
            Ok(())
        } else {
            Err(format!(
                "MinIO PUT '{}' failed with HTTP {}: {}",
                key,
                resp.status,
                resp.body_text_lossy()
            ))
        }
    }
}

// ============================================================================
// Internal JSON Utilities (pure std, zero external crates)
// ============================================================================

fn is_flag_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    match cancel {
        Some(flag) => flag.load(Ordering::Acquire),
        None => false,
    }
}

fn push_json_string_or_u32(out: &mut String, val: u32) {
    out.push_str(&val.to_string());
}

fn push_json_f32(out: &mut String, val: f32) {
    if val.is_finite() {
        out.push_str(&val.to_string());
    } else {
        out.push('0');
    }
}

fn push_f32_array(out: &mut String, values: &[f32]) {
    out.push('[');
    for (i, &v) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_json_f32(out, v);
    }
    out.push(']');
}

fn push_sparse_object(out: &mut String, sparse: &SparseVector) {
    out.push('{');
    for (i, (k, &w)) in sparse.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&k.to_string());
        out.push_str("\":");
        push_json_f32(out, w);
    }
    out.push('}');
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(entries) => Some(entries),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

fn obj_get<'a>(entries: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    for (k, v) in entries {
        if k == key {
            return Some(v);
        }
    }
    None
}

fn obj_get_str<'a>(entries: &'a [(String, JsonValue)], key: &str) -> Option<&'a str> {
    obj_get(entries, key).and_then(JsonValue::as_str)
}

fn obj_get_u64(entries: &[(String, JsonValue)], key: &str) -> Option<u64> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<u64>().ok(),
        _ => None,
    }
}

fn obj_get_i64(entries: &[(String, JsonValue)], key: &str) -> Option<i64> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<i64>().ok(),
        _ => None,
    }
}

fn obj_get_f32(entries: &[(String, JsonValue)], key: &str) -> Option<f32> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<f32>().ok(),
        _ => None,
    }
}

fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(format!("trailing bytes at offset {}", parser.pos));
    }
    Ok(val)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let b = self
            .peek()
            .ok_or_else(|| String::from("unexpected end of JSON"))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            other => Err(format!(
                "unexpected byte '{}' at offset {}",
                other as char, self.pos
            )),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.len() - self.pos >= lit.len()
            && &self.bytes[self.pos..self.pos + lit.len()] == lit
        {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("expected literal at offset {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.next_byte(); // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.next_byte();
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key at offset {}", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.next_byte() != Some(b':') {
                return Err(format!("expected ':' at offset {}", self.pos));
            }
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
        Ok(JsonValue::Object(entries))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.next_byte(); // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.next_byte();
            return Ok(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
        Ok(JsonValue::Array(items))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.next_byte() != Some(b'"') {
            return Err(String::from("expected '\"'"));
        }
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self
                    .next_byte()
                    .ok_or_else(|| String::from("unterminated escape"))?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'u' => {
                        let code_unit = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code_unit) {
                            if self.next_byte() != Some(b'\\') || self.next_byte() != Some(b'u') {
                                return Err(String::from("missing low surrogate"));
                            }
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(String::from("invalid low surrogate"));
                            }
                            let combined = 0x10000
                                + (((code_unit as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(combined)
                                .ok_or_else(|| String::from("invalid unicode scalar"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code_unit as u32)
                                .ok_or_else(|| String::from("invalid unicode escape"))?;
                            out.push(ch);
                        }
                    }
                    other => return Err(format!("invalid escape '\\{}'", other as char)),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| String::from("invalid UTF-8 in JSON string"))?;
                let ch = rest
                    .chars()
                    .next()
                    .ok_or_else(|| String::from("unexpected EOF"))?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(String::from("unterminated JSON string"))
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.bytes.len() - self.pos < 4 {
            return Err(String::from("truncated \\u escape"));
        }
        let slice = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| String::from("invalid hex escape"))?;
        self.pos += 4;
        u16::from_str_radix(slice, 16).map_err(|_| format!("invalid hex escape '{}'", slice))
    }

    fn parse_number(&mut self) -> Result<String, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while let Some(b'0'..=b'9') = self.peek() {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at offset {}", start)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err(String::from("expected digits after decimal point"));
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(String::from("expected digits in exponent"));
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .map(|s| s.to_string())
            .map_err(|_| String::from("invalid UTF-8 number"))
    }
}

// ============================================================================
// End-to-End Loopback Tests (`127.0.0.1:0`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ChatMessage;
    use crate::voice_bridge::{CosyVoice2Bridge, SpeakerPromptCache, VoiceprintEncoder};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;
    use std::thread;

    struct CapturedRequest {
        method: String,
        path: String,
        headers: String,
        body: Vec<u8>,
    }

    fn read_http_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();

        let mut headers = String::new();
        let mut content_len: usize = 0;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap();
            if n == 0 {
                break;
            }
            if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                content_len = rest.trim().parse().unwrap_or(0);
            }
            headers.push_str(&line);
            if line == "\r\n" || line == "\n" {
                break;
            }
        }

        let mut body = vec![0u8; content_len];
        if content_len > 0 {
            reader.read_exact(&mut body).unwrap();
        }
        CapturedRequest {
            method,
            path,
            headers,
            body,
        }
    }

    #[test]
    fn openai_sse_streams_delta_tokens_usage_and_honors_hard_cancel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            // Request 1: full streaming SSE with delta tokens + usage + [DONE]
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_http_request(&mut sock);
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v1/chat/completions");
            assert!(req.headers.contains("Authorization: Bearer sk-test-key"));
            let body_str = String::from_utf8_lossy(&req.body);
            assert!(body_str.contains("\"stream\":true"));
            assert!(body_str.contains("\"model\":\"qwen-plus\""));

            let sse_body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"，世界！\"}}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":5}}\n\n",
                "data: [DONE]\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            sock.write_all(resp.as_bytes()).unwrap();

            // Request 2: mid-stream hard cancellation
            let (mut sock2, _) = listener.accept().unwrap();
            let _ = read_http_request(&mut sock2);
            let sse_body2 = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"第一段\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"第二段不应到达\"}}]}\n\n",
                "data: [DONE]\n\n"
            );
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
                sse_body2.len(),
                sse_body2
            );
            let _ = sock2.write_all(resp2.as_bytes());
        });

        let client = OpenAiSseLlmClient::new(OpenAiSseConfig {
            base_url: format!("http://{}", addr),
            api_key: String::from("sk-test-key"),
            default_model: String::from("qwen-plus"),
            http_config: HttpClientConfig::default(),
        });

        let llm_req = LlmRequest {
            model: String::from("qwen-plus"),
            messages: vec![ChatMessage::user("打个招呼")],
            tools: Vec::new(),
            temperature_tenths: 7,
            max_tokens: Some(128),
        };

        let mut tokens = Vec::new();
        let mut usage = TokenUsage::default();
        let mut saw_done = false;
        client
            .stream_completion(&llm_req, None, &mut |ev| match ev {
                LlmEvent::Token(t) => tokens.push(t),
                LlmEvent::Usage(u) => usage.accumulate(u),
                LlmEvent::Done => saw_done = true,
                LlmEvent::ToolCall(_) => {}
            })
            .unwrap();

        assert_eq!(tokens, vec!["你好", "，世界！"]);
        assert_eq!(usage.prompt_tokens, 12);
        assert_eq!(usage.completion_tokens, 5);
        assert!(saw_done);

        // Hard cancel after receiving first token
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel);
        let mut tokens2 = Vec::new();
        let err = client
            .stream_completion(&llm_req, Some(&cancel), &mut |ev| {
                if let LlmEvent::Token(t) = ev {
                    tokens2.push(t);
                    cancel_clone.store(true, Ordering::SeqCst);
                }
            })
            .unwrap_err();
        assert_eq!(err, AgentError::Cancelled);
        assert_eq!(tokens2, vec!["第一段"]);

        server.join().unwrap();
    }

    #[test]
    fn cosyvoice2_http_streams_24k_pcm_and_fails_explicitly_without_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // 40ms @ 24kHz mono s16le = 960 samples = 1920 bytes
        let pcm_expected: Vec<u8> = (0..960i16)
            .flat_map(|s| s.wrapping_mul(17).to_le_bytes())
            .collect();
        let pcm_server = pcm_expected.clone();

        let server = thread::spawn(move || {
            // 1. Valid 200 chunked 24kHz PCM stream
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_http_request(&mut sock);
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v1/tts/stream");
            let req_body = String::from_utf8_lossy(&req.body);
            assert!(req_body.contains("\"voice_id\":\"chen-clone\""));
            assert!(req_body.contains("\"sample_rate\":24000"));
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: audio/pcm\r\nTransfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            // Intentionally split on odd byte boundary (501 + remaining) to test carry alignment
            let part1 = &pcm_server[..501];
            let part2 = &pcm_server[501..];
            sock.write_all(format!("{:x}\r\n", part1.len()).as_bytes())
                .unwrap();
            sock.write_all(part1).unwrap();
            sock.write_all(b"\r\n").unwrap();
            sock.write_all(format!("{:x}\r\n", part2.len()).as_bytes())
                .unwrap();
            sock.write_all(part2).unwrap();
            sock.write_all(b"\r\n0\r\n\r\n").unwrap();

            // 2. HTTP 503 failure -> must surface TtsError::Unavailable
            let (mut sock503, _) = listener.accept().unwrap();
            let _ = read_http_request(&mut sock503);
            sock503
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 14\r\n\r\ngpu overloaded")
                .unwrap();

            // 3. HTTP 200 empty body -> must surface TtsError::Unavailable
            let (mut sock_empty, _) = listener.accept().unwrap();
            let _ = read_http_request(&mut sock_empty);
            sock_empty
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
        });

        let client = CosyVoice2HttpClient::new(CosyVoice2HttpConfig {
            endpoint: format!("http://{}", addr),
            ..CosyVoice2HttpConfig::default()
        });
        let bridge = CosyVoice2Bridge::new(&client);
        let speaker = SpeakerPromptFeatures {
            voice_id: String::from("chen-clone"),
            minio_object_key: String::from("prompts/chen-clone.prompt.bin"),
            prompt_text: String::from("参考文本"),
            encoded_features: vec![1, 2, 3, 4],
        };
        let deltas = vec![String::from("你好，"), String::from("欢迎使用语音通话。")];
        let cancel = CancellationToken::new();

        // 1. Happy path
        let mut collected = Vec::new();
        let chunk_count = bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |chunk| {
                assert_eq!(chunk.sample_rate_hz, 24_000);
                assert_eq!(chunk.channels, 1);
                assert_eq!(chunk.format, PcmFormat::S16Le);
                assert_eq!(chunk.pcm_bytes.len() % 2, 0);
                collected.extend_from_slice(&chunk.pcm_bytes);
            })
            .unwrap();
        assert!(chunk_count >= 1);
        assert_eq!(collected, pcm_expected);

        // 2. 503 error -> explicit TtsError::Unavailable
        let err_503 = bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
            .unwrap_err();
        assert!(
            matches!(err_503, TtsError::Unavailable(ref m) if m.contains("503")),
            "expected Unavailable(503), got {:?}",
            err_503
        );

        // 3. Empty stream -> explicit TtsError::Unavailable
        let err_empty = bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
            .unwrap_err();
        assert!(
            matches!(err_empty, TtsError::Unavailable(ref m) if m.contains("empty PCM")),
            "expected Unavailable(empty PCM), got {:?}",
            err_empty
        );

        server.join().unwrap();

        // 4. Network error (connection refused after server exited) -> explicit TtsError::Unavailable
        let err_net = bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
            .unwrap_err();
        assert!(
            matches!(err_net, TtsError::Unavailable(_)),
            "expected Unavailable on network error, got {:?}",
            err_net
        );
    }

    #[test]
    fn milvus_http_hybrid_search_and_voice_channel_guard() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            // 1. hybrid_search
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_http_request(&mut sock);
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v2/vectordb/entities/hybrid_search");
            let body_str = String::from_utf8_lossy(&req.body);
            assert!(body_str.contains("\"collectionName\":\"kb_docs\""));
            assert!(body_str.contains("\"annsField\":\"dense_vector\""));
            assert!(body_str.contains("\"annsField\":\"sparse_vector\""));
            assert!(body_str.contains("\"strategy\":\"rrf\""));

            let resp_json = concat!(
                "{\"code\":0,\"data\":[{",
                "\"chunk_id\":\"doc1:p2:parent0:child0\",",
                "\"parent_id\":\"doc1:p2:parent0\",",
                "\"contextualized_text\":\"[上下文: 架构]\\nMilvus 混合检索\",",
                "\"raw_text\":\"Milvus 混合检索\",",
                "\"distance\":0.91,",
                "\"doc_id\":\"doc1\",",
                "\"doc_title\":\"架构手册\",",
                "\"page_number\":2,",
                "\"paragraph_start\":1,",
                "\"paragraph_end\":2,",
                "\"section_heading\":\"RAG\"",
                "}]}"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            sock.write_all(resp.as_bytes()).unwrap();

            // 2. get_parents
            let (mut sock2, _) = listener.accept().unwrap();
            let req2 = read_http_request(&mut sock2);
            assert_eq!(req2.path, "/v2/vectordb/entities/get");
            let parent_json = concat!(
                "{\"code\":0,\"data\":[{",
                "\"parent_id\":\"doc1:p2:parent0\",",
                "\"doc_id\":\"doc1\",",
                "\"text\":\"完整父文档段落内容\",",
                "\"doc_title\":\"架构手册\",",
                "\"page_number\":2,",
                "\"paragraph_start\":1,",
                "\"paragraph_end\":2",
                "}]}"
            );
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                parent_json.len(),
                parent_json
            );
            sock2.write_all(resp2.as_bytes()).unwrap();
        });

        let store = MilvusHttpHybridStore::new(MilvusHttpConfig {
            endpoint: format!("http://{}", addr),
            token: Some(String::from("root:Milvus")),
            ..MilvusHttpConfig::default()
        });

        let mut sparse = BTreeMap::new();
        sparse.insert(101u32, 2.5f32);

        // Voice channel is strictly rejected before hitting network.
        assert_eq!(
            store
                .hybrid_search(ChatChannel::Voice, "docs", &[0.5, 0.5], &sparse, 5, 60.0)
                .unwrap_err(),
            RagError::VoiceChannelForbidden
        );

        let hits = store
            .hybrid_search(ChatChannel::Text, "docs", &[0.5, 0.5], &sparse, 5, 60.0)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chunk_id, "doc1:p2:parent0:child0");
        assert_eq!(hits[0].anchor.doc_title, "架构手册");
        assert_eq!(hits[0].anchor.page_number, 2);

        let parents = store
            .get_parents("docs", &[String::from("doc1:p2:parent0")])
            .unwrap();
        assert_eq!(
            parents.get("doc1:p2:parent0").unwrap().text,
            "完整父文档段落内容"
        );

        server.join().unwrap();
    }

    struct DummyEncoder;
    impl VoiceprintEncoder for DummyEncoder {
        fn encode_prompt(
            &self,
            _voice_id: &str,
            reference_pcm_24k: &[u8],
            _prompt_text: &str,
        ) -> Result<Vec<u8>, TtsError> {
            Ok(reference_pcm_24k.to_vec())
        }
    }

    #[test]
    fn minio_http_prompt_store_roundtrip_with_speaker_prompt_cache() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let objects: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let objects_srv = Arc::clone(&objects);

        let server = thread::spawn(move || {
            // Expect 3 requests: GET (404 miss) -> PUT (200 store) -> GET (200 warm hit on new cache)
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().unwrap();
                let req = read_http_request(&mut sock);
                if req.method == "PUT" {
                    objects_srv.lock().unwrap().insert(req.path.clone(), req.body);
                    sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                        .unwrap();
                } else if req.method == "GET" {
                    let maybe = objects_srv.lock().unwrap().get(&req.path).cloned();
                    match maybe {
                        Some(data) => {
                            let head = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                                data.len()
                            );
                            sock.write_all(head.as_bytes()).unwrap();
                            sock.write_all(&data).unwrap();
                        }
                        None => {
                            sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found")
                                .unwrap();
                        }
                    }
                }
            }
        });

        let minio = MinioHttpPromptStore::new(MinioHttpConfig {
            endpoint: format!("http://{}", addr),
            bucket: String::from("voice-prompts"),
            access_key: Some(String::from("minioadmin")),
            secret_key: Some(String::from("secret")),
            http_config: HttpClientConfig::default(),
        });
        let encoder = DummyEncoder;

        // First cache instance: GET miss -> encode -> PUT
        let cache1 = SpeakerPromptCache::new("speakers", &minio, &encoder);
        let feat1 = cache1
            .get_or_encode("alice", &[0x11, 0x22, 0x33, 0x44], "你好")
            .unwrap();
        assert_eq!(feat1.encoded_features, vec![0x11, 0x22, 0x33, 0x44]);

        // Second cache instance (empty RAM): GET hits MinIO warm object
        let cache2 = SpeakerPromptCache::new("speakers", &minio, &encoder);
        let feat2 = cache2.get_cached("alice", "你好").unwrap();
        assert_eq!(feat2.encoded_features, vec![0x11, 0x22, 0x33, 0x44]);

        server.join().unwrap();
    }
}
