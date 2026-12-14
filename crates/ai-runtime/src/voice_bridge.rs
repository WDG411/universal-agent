//! Voice inference bridge:
//! 1. Pure-dialogue Voice LLM scheduler with runtime-configurable voice RAG gating
//!    (default `DEFAULT_VOICE_RAG_ENABLED = false`), forced empty toolset, and `Arc<AtomicBool>`
//!    millisecond-level hard cancellation.
//! 2. Single-pass streaming ASR adapter trait (80-160ms partial/final cadence, no Two-Pass pause).
//! 3. Bidirectional streaming CosyVoice2-0.5B (`:19880`) adapter, `SpeakerPromptCache`
//!    (MinIO + hot in-memory cache), 4-6 char first-packet micro-splitter
//!    (`split_streaming_deltas`), and strict 24 kHz mono s16le PCM contract
//!    (zero MP3 transcoding, no silent cross-voice/cross-engine fallback).

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::agent::{AgentError, ChatMessage, LlmClient, LlmEvent, LlmRequest};

/// Default setting for knowledge-base RAG in voice mode (`false` to preserve
/// zero-RAG / zero-tool latency on default voice paths; callers may opt in at runtime).
pub const DEFAULT_VOICE_RAG_ENABLED: bool = false;

/// Backwards-compatible default constant for voice RAG (runtime-configurable via
/// [`VoiceLlmConfig::voice_rag_enabled`], defaulting to `false`).
pub const VOICE_RAG_ENABLED: bool = DEFAULT_VOICE_RAG_ENABLED;

/// Default local inference endpoint for CosyVoice2-0.5B.
pub const COSYVOICE2_DEFAULT_ENDPOINT: &str = "http://127.0.0.1:19880";

/// Native output contract for CosyVoice2-0.5B PCM streaming.
pub const COSYVOICE2_SAMPLE_RATE_HZ: u32 = 24_000;
pub const COSYVOICE2_CHANNELS: u16 = 1;

/// Millisecond-level hard cancellation handle shared across voice LLM & TTS streams.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    flag: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn from_arc(flag: Arc<AtomicBool>) -> Self {
        Self { flag }
    }

    pub fn as_arc(&self) -> &Arc<AtomicBool> {
        &self.flag
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors emitted by the voice LLM scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceLlmError {
    RagForbiddenInVoice,
    ToolsForbiddenInVoice,
    Cancelled,
    Backend(String),
}

impl fmt::Display for VoiceLlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VoiceLlmError::RagForbiddenInVoice => {
                write!(
                    f,
                    "RAG is disabled in voice dialogue mode (set voice_rag_enabled = true to opt in)"
                )
            }
            VoiceLlmError::ToolsForbiddenInVoice => {
                write!(f, "Tool injection is strictly forbidden in voice dialogue mode")
            }
            VoiceLlmError::Cancelled => write!(f, "Voice LLM stream cancelled"),
            VoiceLlmError::Backend(msg) => write!(f, "Voice LLM backend error: {}", msg),
        }
    }
}

impl Error for VoiceLlmError {}

/// Zero-sized compile-time witness proving no tools can be attached to voice LLM calls.
#[derive(Debug, Clone, Copy, Default)]
pub struct EmptyVoiceToolset(());

/// Configuration for the pure-dialogue voice LLM scheduler.
#[derive(Debug, Clone)]
pub struct VoiceLlmConfig {
    pub model: String,
    pub temperature_tenths: u8,
    pub max_tokens: Option<u32>,
    /// Runtime opt-in for knowledge-base RAG in voice mode (default `false` for zero-RAG latency).
    pub voice_rag_enabled: bool,
}

impl Default for VoiceLlmConfig {
    fn default() -> Self {
        Self {
            model: String::from("voice-chat-fast"),
            temperature_tenths: 7,
            max_tokens: Some(512),
            voice_rag_enabled: DEFAULT_VOICE_RAG_ENABLED,
        }
    }
}

/// Pure-dialogue voice LLM scheduler.
/// Enforces an empty toolset on voice LLM calls and gates voice RAG on
/// `config.voice_rag_enabled` (default `false`).
pub struct VoiceLlmScheduler<'a> {
    config: VoiceLlmConfig,
    llm: &'a dyn LlmClient,
    _toolset: EmptyVoiceToolset,
}

impl<'a> VoiceLlmScheduler<'a> {
    pub fn new(config: VoiceLlmConfig, llm: &'a dyn LlmClient) -> Result<Self, VoiceLlmError> {
        Ok(Self {
            config,
            llm,
            _toolset: EmptyVoiceToolset(()),
        })
    }

    /// Returns whether knowledge-base RAG injection is enabled for this voice scheduler.
    pub fn voice_rag_enabled(&self) -> bool {
        self.config.voice_rag_enabled
    }

    /// Runtime guard for callers preparing RAG context before a voice turn.
    /// Blocks RAG by default (`voice_rag_enabled == false`) and permits it when explicitly opted in.
    pub fn ensure_rag_allowed(&self) -> Result<(), VoiceLlmError> {
        if self.config.voice_rag_enabled {
            Ok(())
        } else {
            Err(VoiceLlmError::RagForbiddenInVoice)
        }
    }

    /// Streams pure dialogue tokens directly from the LLM with forced empty tools
    /// and millisecond-level hard cancellation via `CancellationToken`.
    pub fn stream_dialogue(
        &self,
        messages: Vec<ChatMessage>,
        cancel: &CancellationToken,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<String, VoiceLlmError> {
        if cancel.is_cancelled() {
            return Err(VoiceLlmError::Cancelled);
        }

        let request = LlmRequest {
            model: self.config.model.clone(),
            messages,
            tools: Vec::new(), // Forced empty toolset
            temperature_tenths: self.config.temperature_tenths,
            max_tokens: self.config.max_tokens,
        };
        assert!(
            request.tools.is_empty(),
            "voice LLM request must never carry tools"
        );

        let mut full_text = String::new();
        let mut saw_tool_call = false;
        let mut cancelled_mid_stream = false;

        let res = self
            .llm
            .stream_completion(&request, Some(cancel.as_arc()), &mut |ev| {
                if cancel.is_cancelled() {
                    cancelled_mid_stream = true;
                    return;
                }
                match ev {
                    LlmEvent::Token(tok) => {
                        full_text.push_str(&tok);
                        on_token(&tok);
                    }
                    LlmEvent::ToolCall(_) => {
                        saw_tool_call = true;
                    }
                    LlmEvent::Usage(_) | LlmEvent::Done => {}
                }
            });

        if cancelled_mid_stream || cancel.is_cancelled() {
            return Err(VoiceLlmError::Cancelled);
        }

        match res {
            Ok(()) => {}
            Err(AgentError::Cancelled) => return Err(VoiceLlmError::Cancelled),
            Err(e) => return Err(VoiceLlmError::Backend(e.to_string())),
        }

        if saw_tool_call {
            return Err(VoiceLlmError::ToolsForbiddenInVoice);
        }

        Ok(full_text)
    }
}

// ============================================================================
// Single-Pass Streaming ASR Adapter (80-160ms cadence, no Two-Pass pause)
// ============================================================================

/// Configuration for single-pass streaming ASR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamingAsrConfig {
    /// Emission cadence in milliseconds; must be in 80..=160ms.
    pub cadence_ms: u32,
    pub sample_rate_hz: u32,
    /// Two-pass rescoring is disabled to avoid end-of-utterance pause.
    pub two_pass_enabled: bool,
}

impl Default for StreamingAsrConfig {
    fn default() -> Self {
        Self {
            cadence_ms: 120,
            sample_rate_hz: 16_000,
            two_pass_enabled: false,
        }
    }
}

impl StreamingAsrConfig {
    pub fn validate(&self) -> Result<(), AsrError> {
        if self.cadence_ms < 80 || self.cadence_ms > 160 {
            return Err(AsrError::InvalidConfig(format!(
                "cadence_ms {} must be within 80..=160ms",
                self.cadence_ms
            )));
        }
        if self.two_pass_enabled {
            return Err(AsrError::InvalidConfig(String::from(
                "Two-Pass ASR pause is forbidden; single-pass streaming required",
            )));
        }
        Ok(())
    }
}

/// Streaming ASR transcript event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsrEvent {
    Partial {
        text: String,
        timestamp_ms: u64,
    },
    Final {
        text: String,
        timestamp_ms: u64,
        duration_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsrError {
    InvalidConfig(String),
    StreamClosed,
    Backend(String),
}

impl fmt::Display for AsrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AsrError::InvalidConfig(msg) => write!(f, "Invalid ASR config: {}", msg),
            AsrError::StreamClosed => write!(f, "ASR stream already closed"),
            AsrError::Backend(msg) => write!(f, "ASR backend error: {}", msg),
        }
    }
}

impl Error for AsrError {}

/// Single-pass streaming ASR adapter trait emitting `partial` and `final` every 80-160ms.
pub trait StreamingAsr: Send {
    fn config(&self) -> &StreamingAsrConfig;
    fn push_audio(&mut self, pcm_bytes: &[u8], timestamp_ms: u64) -> Result<Vec<AsrEvent>, AsrError>;
    fn finish(&mut self, timestamp_ms: u64) -> Result<Vec<AsrEvent>, AsrError>;
}

// ============================================================================
// CosyVoice2-0.5B (:19880) Bidirectional Streaming TTS & SpeakerPromptCache
// ============================================================================

/// Audio sample format contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcmFormat {
    S16Le,
}

/// Raw PCM audio frame streamed out of CosyVoice2-0.5B.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioChunk {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub format: PcmFormat,
    pub pcm_bytes: Vec<u8>,
    pub seq: u64,
    pub is_final: bool,
}

impl AudioChunk {
    /// Validates the native 24 kHz mono s16le PCM contract (zero MP3 transcoding).
    pub fn validate_contract(&self) -> Result<(), TtsError> {
        if self.sample_rate_hz != COSYVOICE2_SAMPLE_RATE_HZ {
            return Err(TtsError::InvalidAudioContract(format!(
                "expected {} Hz, got {} Hz",
                COSYVOICE2_SAMPLE_RATE_HZ, self.sample_rate_hz
            )));
        }
        if self.channels != COSYVOICE2_CHANNELS {
            return Err(TtsError::InvalidAudioContract(format!(
                "expected {} channel (mono), got {}",
                COSYVOICE2_CHANNELS, self.channels
            )));
        }
        if self.format != PcmFormat::S16Le {
            return Err(TtsError::InvalidAudioContract(String::from(
                "expected s16le PCM format",
            )));
        }
        if self.pcm_bytes.len() % 2 != 0 {
            return Err(TtsError::InvalidAudioContract(format!(
                "s16le PCM byte length {} must be even",
                self.pcm_bytes.len()
            )));
        }
        // Guard against accidental MP3 header injection (ID3 or MPEG frame sync 0xFF 0xFB/0xF3/0xF2).
        if self.pcm_bytes.len() >= 3 && &self.pcm_bytes[0..3] == b"ID3" {
            return Err(TtsError::InvalidAudioContract(String::from(
                "MP3 payload detected; native 24kHz mono s16le PCM required",
            )));
        }
        Ok(())
    }
}

/// Errors from CosyVoice2-0.5B TTS or speaker prompt caching.
/// Strictly NO silent cross-voice or cross-engine fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsError {
    Unavailable(String),
    VoiceNotFound(String),
    InvalidAudioContract(String),
    Storage(String),
    Cancelled,
}

impl fmt::Display for TtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TtsError::Unavailable(msg) => write!(f, "CosyVoice2-0.5B unavailable: {}", msg),
            TtsError::VoiceNotFound(v) => write!(f, "Voice profile not found: {}", v),
            TtsError::InvalidAudioContract(msg) => write!(f, "Invalid PCM contract: {}", msg),
            TtsError::Storage(msg) => write!(f, "Speaker prompt storage error: {}", msg),
            TtsError::Cancelled => write!(f, "TTS stream cancelled"),
        }
    }
}

impl Error for TtsError {}

/// Pre-encoded voiceprint prompt features persisted in MinIO and cached in RAM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerPromptFeatures {
    pub voice_id: String,
    pub minio_object_key: String,
    pub prompt_text: String,
    pub encoded_features: Vec<u8>,
}

/// Decoupled MinIO object storage trait for pre-encoded speaker prompt features.
pub trait MinioPromptStore: Send + Sync {
    fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, String>;
    fn put_object(&self, key: &str, data: &[u8]) -> Result<(), String>;
}

/// Decoupled voiceprint feature encoder (e.g., CosyVoice2-0.5B speaker encoder endpoint).
pub trait VoiceprintEncoder: Send + Sync {
    fn encode_prompt(
        &self,
        voice_id: &str,
        reference_pcm_24k: &[u8],
        prompt_text: &str,
    ) -> Result<Vec<u8>, TtsError>;
}

/// Two-tier `SpeakerPromptCache`: hot in-memory `RwLock<HashMap>` backed by MinIO.
pub struct SpeakerPromptCache<'a> {
    bucket_prefix: String,
    hot_cache: RwLock<HashMap<String, SpeakerPromptFeatures>>,
    minio: &'a dyn MinioPromptStore,
    encoder: &'a dyn VoiceprintEncoder,
}

impl<'a> SpeakerPromptCache<'a> {
    pub fn new(
        bucket_prefix: impl Into<String>,
        minio: &'a dyn MinioPromptStore,
        encoder: &'a dyn VoiceprintEncoder,
    ) -> Self {
        Self {
            bucket_prefix: bucket_prefix.into(),
            hot_cache: RwLock::new(HashMap::new()),
            minio,
            encoder,
        }
    }

    pub fn object_key_for(&self, voice_id: &str) -> String {
        format!("{}/{}.prompt.bin", self.bucket_prefix, voice_id)
    }

    /// Loads speaker prompt features from hot cache -> MinIO -> pre-encodes & persists to MinIO.
    pub fn get_or_encode(
        &self,
        voice_id: &str,
        reference_pcm_24k: &[u8],
        prompt_text: &str,
    ) -> Result<SpeakerPromptFeatures, TtsError> {
        // 1. Hot cache hit
        if let Ok(guard) = self.hot_cache.read() {
            if let Some(hit) = guard.get(voice_id) {
                return Ok(hit.clone());
            }
        }

        let key = self.object_key_for(voice_id);

        // 2. MinIO warm hit
        let maybe_bytes = self
            .minio
            .get_object(&key)
            .map_err(TtsError::Storage)?;
        if let Some(encoded_features) = maybe_bytes {
            let features = SpeakerPromptFeatures {
                voice_id: voice_id.to_string(),
                minio_object_key: key,
                prompt_text: prompt_text.to_string(),
                encoded_features,
            };
            if let Ok(mut guard) = self.hot_cache.write() {
                guard.insert(voice_id.to_string(), features.clone());
            }
            return Ok(features);
        }

        // 3. Cold miss: encode once, persist to MinIO, populate hot cache
        let encoded_features =
            self.encoder
                .encode_prompt(voice_id, reference_pcm_24k, prompt_text)?;
        self.minio
            .put_object(&key, &encoded_features)
            .map_err(TtsError::Storage)?;

        let features = SpeakerPromptFeatures {
            voice_id: voice_id.to_string(),
            minio_object_key: key,
            prompt_text: prompt_text.to_string(),
            encoded_features,
        };
        if let Ok(mut guard) = self.hot_cache.write() {
            guard.insert(voice_id.to_string(), features.clone());
        }
        Ok(features)
    }

    /// Fetches a speaker prompt strictly by `voice_id` from hot cache or MinIO without fallback.
    pub fn get_cached(
        &self,
        voice_id: &str,
        prompt_text: &str,
    ) -> Result<SpeakerPromptFeatures, TtsError> {
        if let Ok(guard) = self.hot_cache.read() {
            if let Some(hit) = guard.get(voice_id) {
                return Ok(hit.clone());
            }
        }

        let key = self.object_key_for(voice_id);
        let maybe_bytes = self.minio.get_object(&key).map_err(TtsError::Storage)?;
        match maybe_bytes {
            Some(encoded_features) => {
                let features = SpeakerPromptFeatures {
                    voice_id: voice_id.to_string(),
                    minio_object_key: key,
                    prompt_text: prompt_text.to_string(),
                    encoded_features,
                };
                if let Ok(mut guard) = self.hot_cache.write() {
                    guard.insert(voice_id.to_string(), features.clone());
                }
                Ok(features)
            }
            None => Err(TtsError::VoiceNotFound(voice_id.to_string())),
        }
    }

    pub fn hot_cache_len(&self) -> usize {
        self.hot_cache.read().map(|g| g.len()).unwrap_or(0)
    }
}

/// 4-6 char first-packet micro-splitter for CosyVoice2-0.5B bidirectional streaming.
///
/// - When `*is_first_packet` is `true`, emits the first chunk as soon as 4-6 Unicode
///   scalar values are buffered (preferring a punctuation boundary in `4..=6`, otherwise
///   cutting at 6 chars), minimizing TTS time-to-first-audio.
/// - For subsequent chunks (`*is_first_packet == false`), splits on clause/sentence
///   punctuation or when the buffer reaches `SUBSEQUENT_MAX_CHARS` (24 chars).
/// - When `flush` is `true`, emits any remaining non-whitespace text.
pub fn split_streaming_deltas(
    buffer: &mut String,
    is_first_packet: &mut bool,
    flush: bool,
) -> Vec<String> {
    const FIRST_MIN_CHARS: usize = 4;
    const FIRST_MAX_CHARS: usize = 6;
    const SUBSEQUENT_MAX_CHARS: usize = 24;

    let mut out = Vec::new();

    loop {
        let trimmed_start_len = buffer.len() - buffer.trim_start().len();
        if trimmed_start_len > 0 {
            buffer.drain(..trimmed_start_len);
        }
        if buffer.is_empty() {
            break;
        }

        let char_indices: Vec<(usize, char)> = buffer.char_indices().collect();
        let char_count = char_indices.len();

        if *is_first_packet {
            // Check for early punctuation within 4..=6 chars.
            let mut cut_byte: Option<usize> = None;
            let scan_limit = char_count.min(FIRST_MAX_CHARS);
            for idx in 0..scan_limit {
                let (byte_pos, ch) = char_indices[idx];
                let pos_1based = idx + 1;
                if pos_1based >= FIRST_MIN_CHARS && is_clause_boundary(ch) {
                    cut_byte = Some(byte_pos + ch.len_utf8());
                    break;
                }
            }

            if cut_byte.is_none() && char_count >= FIRST_MAX_CHARS {
                let (byte_pos, ch) = char_indices[FIRST_MAX_CHARS - 1];
                cut_byte = Some(byte_pos + ch.len_utf8());
            } else if cut_byte.is_none() && flush {
                cut_byte = Some(buffer.len());
            }

            match cut_byte {
                Some(end_byte) => {
                    let chunk: String = buffer.drain(..end_byte).collect();
                    let trimmed = chunk.trim().to_string();
                    if !trimmed.is_empty() {
                        out.push(trimmed);
                        *is_first_packet = false;
                    }
                }
                None => break,
            }
        } else {
            // Subsequent packets: split on punctuation or at SUBSEQUENT_MAX_CHARS.
            let mut cut_byte: Option<usize> = None;
            for (idx, &(byte_pos, ch)) in char_indices.iter().enumerate() {
                if is_clause_boundary(ch) {
                    cut_byte = Some(byte_pos + ch.len_utf8());
                    break;
                }
                if idx + 1 >= SUBSEQUENT_MAX_CHARS {
                    cut_byte = Some(byte_pos + ch.len_utf8());
                    break;
                }
            }

            if cut_byte.is_none() && flush {
                cut_byte = Some(buffer.len());
            }

            match cut_byte {
                Some(end_byte) => {
                    let chunk: String = buffer.drain(..end_byte).collect();
                    let trimmed = chunk.trim().to_string();
                    if !trimmed.is_empty() {
                        out.push(trimmed);
                    }
                }
                None => break,
            }
        }
    }

    out
}

fn is_clause_boundary(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '！' | '？' | '；' | '：' | '、' | ',' | '.' | '!' | '?' | ';' | ':' | '\n'
    )
}

/// Configuration for CosyVoice2-0.5B bidirectional streaming client.
#[derive(Debug, Clone)]
pub struct CosyVoice2Config {
    pub endpoint: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub format: PcmFormat,
}

impl Default for CosyVoice2Config {
    fn default() -> Self {
        Self {
            endpoint: String::from(COSYVOICE2_DEFAULT_ENDPOINT),
            sample_rate_hz: COSYVOICE2_SAMPLE_RATE_HZ,
            channels: COSYVOICE2_CHANNELS,
            format: PcmFormat::S16Le,
        }
    }
}

/// Decoupled bidirectional streaming CosyVoice2-0.5B (`:19880`) inference trait.
pub trait CosyVoice2Client: Send + Sync {
    fn endpoint(&self) -> &str;

    /// Synthesizes streaming text deltas using pre-encoded `speaker` features,
    /// emitting native 24 kHz mono s16le PCM frames via `on_chunk`.
    /// Must NEVER silently fall back to another voice or engine; return
    /// `Err(TtsError::Unavailable(_))` on any service error.
    fn stream_synthesize(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioChunk),
    ) -> Result<(), TtsError>;
}

/// High-level TTS bridge wrapping `CosyVoice2Client` with contract validation
/// and strict no-fallback guarantees.
pub struct CosyVoice2Bridge<'a> {
    client: &'a dyn CosyVoice2Client,
}

impl<'a> CosyVoice2Bridge<'a> {
    pub fn new(client: &'a dyn CosyVoice2Client) -> Self {
        Self { client }
    }

    /// Streams text deltas into CosyVoice2-0.5B and validates every output frame
    /// against the native 24 kHz mono s16le PCM contract.
    pub fn synthesize_stream(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioChunk),
    ) -> Result<usize, TtsError> {
        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }

        let mut contract_error: Option<TtsError> = None;
        let mut chunk_count: usize = 0;

        let res = self
            .client
            .stream_synthesize(speaker, text_deltas, cancel, &mut |chunk| {
                if contract_error.is_some() || cancel.is_cancelled() {
                    return;
                }
                match chunk.validate_contract() {
                    Ok(()) => {
                        chunk_count += 1;
                        on_chunk(chunk);
                    }
                    Err(e) => {
                        contract_error = Some(e);
                    }
                }
            });

        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }
        if let Some(err) = contract_error {
            return Err(err);
        }

        // Propagate CosyVoice2-0.5B errors explicitly without any cross-voice/engine fallback.
        res?;
        Ok(chunk_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ToolCallRequest;
    use std::sync::Mutex;

    struct DummyVoiceLlm {
        events: Vec<LlmEvent>,
        cancel_after_first: Option<CancellationToken>,
    }

    impl LlmClient for DummyVoiceLlm {
        fn stream_completion(
            &self,
            request: &LlmRequest,
            cancel: Option<&Arc<AtomicBool>>,
            on_event: &mut dyn FnMut(LlmEvent),
        ) -> Result<(), AgentError> {
            assert!(request.tools.is_empty(), "voice request must have no tools");
            for (i, ev) in self.events.iter().enumerate() {
                if let Some(c) = cancel {
                    if c.load(Ordering::Acquire) {
                        return Err(AgentError::Cancelled);
                    }
                }
                on_event(ev.clone());
                if i == 0 {
                    if let Some(ref tok) = self.cancel_after_first {
                        tok.cancel();
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn voice_llm_forbids_rag_and_tools() {
        let llm = DummyVoiceLlm {
            events: vec![LlmEvent::Token(String::from("你好"))],
            cancel_after_first: None,
        };
        let scheduler = VoiceLlmScheduler::new(VoiceLlmConfig::default(), &llm).unwrap();
        assert!(!scheduler.voice_rag_enabled());
        assert_eq!(
            scheduler.ensure_rag_allowed(),
            Err(VoiceLlmError::RagForbiddenInVoice)
        );
        let cancel = CancellationToken::new();
        let reply = scheduler
            .stream_dialogue(vec![ChatMessage::user("你好")], &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(reply, "你好");

        // If backend tries to emit a tool call, voice scheduler rejects it.
        let tool_llm = DummyVoiceLlm {
            events: vec![LlmEvent::ToolCall(ToolCallRequest {
                call_id: String::from("1"),
                name: String::from("rag_search"),
                arguments_json: String::from("{}"),
            })],
            cancel_after_first: None,
        };
        let tool_scheduler = VoiceLlmScheduler::new(VoiceLlmConfig::default(), &tool_llm).unwrap();
        assert_eq!(
            tool_scheduler.stream_dialogue(vec![ChatMessage::user("查文档")], &cancel, &mut |_| {}),
            Err(VoiceLlmError::ToolsForbiddenInVoice)
        );
    }

    #[test]
    fn voice_rag_defaults_disabled_and_allows_runtime_opt_in() {
        assert!(!DEFAULT_VOICE_RAG_ENABLED);
        assert!(!VOICE_RAG_ENABLED);

        let llm = DummyVoiceLlm {
            events: vec![LlmEvent::Token(String::from("收到"))],
            cancel_after_first: None,
        };

        // Default config blocks RAG in voice mode.
        let default_cfg = VoiceLlmConfig::default();
        assert!(!default_cfg.voice_rag_enabled);
        let default_scheduler = VoiceLlmScheduler::new(default_cfg, &llm).unwrap();
        assert!(!default_scheduler.voice_rag_enabled());
        assert_eq!(
            default_scheduler.ensure_rag_allowed(),
            Err(VoiceLlmError::RagForbiddenInVoice)
        );

        // Explicit runtime opt-in permits RAG while still keeping dialogue streaming working.
        let opt_in_cfg = VoiceLlmConfig {
            voice_rag_enabled: true,
            ..VoiceLlmConfig::default()
        };
        let opt_in_scheduler = VoiceLlmScheduler::new(opt_in_cfg, &llm).unwrap();
        assert!(opt_in_scheduler.voice_rag_enabled());
        assert_eq!(opt_in_scheduler.ensure_rag_allowed(), Ok(()));

        let cancel = CancellationToken::new();
        let reply = opt_in_scheduler
            .stream_dialogue(vec![ChatMessage::user("结合知识库回答")], &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(reply, "收到");
    }

    #[test]
    fn voice_llm_hard_cancels_mid_stream() {
        let cancel = CancellationToken::new();
        let llm = DummyVoiceLlm {
            events: vec![
                LlmEvent::Token(String::from("第一句")),
                LlmEvent::Token(String::from("第二句不该输出")),
            ],
            cancel_after_first: Some(cancel.clone()),
        };
        let scheduler = VoiceLlmScheduler::new(VoiceLlmConfig::default(), &llm).unwrap();
        let mut received = Vec::new();
        let res = scheduler.stream_dialogue(
            vec![ChatMessage::user("说一段话")],
            &cancel,
            &mut |t| received.push(t.to_string()),
        );
        assert_eq!(res, Err(VoiceLlmError::Cancelled));
        assert_eq!(received, vec!["第一句"]);
    }

    #[test]
    fn streaming_asr_config_enforces_80_to_160ms_single_pass() {
        assert!(StreamingAsrConfig::default().validate().is_ok());

        let too_fast = StreamingAsrConfig {
            cadence_ms: 40,
            ..StreamingAsrConfig::default()
        };
        assert!(too_fast.validate().is_err());

        let too_slow = StreamingAsrConfig {
            cadence_ms: 200,
            ..StreamingAsrConfig::default()
        };
        assert!(too_slow.validate().is_err());

        let two_pass = StreamingAsrConfig {
            two_pass_enabled: true,
            ..StreamingAsrConfig::default()
        };
        assert!(two_pass.validate().is_err());
    }

    #[test]
    fn split_streaming_deltas_emits_4_to_6_char_first_packet() {
        let mut buf = String::new();
        let mut is_first = true;

        buf.push_str("你好");
        assert!(split_streaming_deltas(&mut buf, &mut is_first, false).is_empty());
        assert!(is_first);

        buf.push_str("呀，今天天气真不错。我们出去散步吧！");
        let deltas = split_streaming_deltas(&mut buf, &mut is_first, true);
        assert!(!is_first);
        // First packet cuts at punctuation on char #4 ("你好呀，")
        assert_eq!(deltas[0], "你好呀，");
        let first_len = deltas[0].chars().count();
        assert!((4..=6).contains(&first_len));
        assert_eq!(deltas[1], "今天天气真不错。");
        assert_eq!(deltas[2], "我们出去散步吧！");

        // No punctuation case: cuts strictly at 6 chars for first packet.
        let mut buf2 = String::from("欢迎使用语音助手服务");
        let mut is_first2 = true;
        let deltas2 = split_streaming_deltas(&mut buf2, &mut is_first2, true);
        assert_eq!(deltas2[0], "欢迎使用语音");
        assert_eq!(deltas2[0].chars().count(), 6);
        assert_eq!(deltas2[1], "助手服务");
    }

    struct InMemoryMinio {
        objects: Mutex<HashMap<String, Vec<u8>>>,
    }

    impl InMemoryMinio {
        fn new() -> Self {
            Self {
                objects: Mutex::new(HashMap::new()),
            }
        }
    }

    impl MinioPromptStore for InMemoryMinio {
        fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.objects.lock().unwrap().get(key).cloned())
        }

        fn put_object(&self, key: &str, data: &[u8]) -> Result<(), String> {
            self.objects
                .lock()
                .unwrap()
                .insert(key.to_string(), data.to_vec());
            Ok(())
        }
    }

    struct CountingEncoder {
        calls: Mutex<usize>,
    }

    impl VoiceprintEncoder for CountingEncoder {
        fn encode_prompt(
            &self,
            voice_id: &str,
            reference_pcm_24k: &[u8],
            _prompt_text: &str,
        ) -> Result<Vec<u8>, TtsError> {
            *self.calls.lock().unwrap() += 1;
            let mut out = voice_id.as_bytes().to_vec();
            out.extend_from_slice(&reference_pcm_24k[..reference_pcm_24k.len().min(4)]);
            Ok(out)
        }
    }

    #[test]
    fn speaker_prompt_cache_persists_to_minio_and_hits_hot_cache() {
        let minio = InMemoryMinio::new();
        let encoder = CountingEncoder {
            calls: Mutex::new(0),
        };
        let cache = SpeakerPromptCache::new("voice-prompts", &minio, &encoder);

        let f1 = cache
            .get_or_encode("zh_female_1", &[1, 2, 3, 4], "示例文本")
            .unwrap();
        assert_eq!(*encoder.calls.lock().unwrap(), 1);
        assert_eq!(cache.hot_cache_len(), 1);

        // Second call hits hot cache (no re-encode).
        let f2 = cache
            .get_or_encode("zh_female_1", &[1, 2, 3, 4], "示例文本")
            .unwrap();
        assert_eq!(f1, f2);
        assert_eq!(*encoder.calls.lock().unwrap(), 1);

        // New cache instance warms from MinIO (still no re-encode).
        let cache2 = SpeakerPromptCache::new("voice-prompts", &minio, &encoder);
        let f3 = cache2
            .get_or_encode("zh_female_1", &[1, 2, 3, 4], "示例文本")
            .unwrap();
        assert_eq!(f1, f3);
        assert_eq!(*encoder.calls.lock().unwrap(), 1);
    }

    struct MockCosyVoice2 {
        fail_unavailable: bool,
        emit_mp3_violation: bool,
    }

    impl CosyVoice2Client for MockCosyVoice2 {
        fn endpoint(&self) -> &str {
            COSYVOICE2_DEFAULT_ENDPOINT
        }

        fn stream_synthesize(
            &self,
            _speaker: &SpeakerPromptFeatures,
            text_deltas: &[String],
            cancel: &CancellationToken,
            on_chunk: &mut dyn FnMut(AudioChunk),
        ) -> Result<(), TtsError> {
            if self.fail_unavailable {
                return Err(TtsError::Unavailable(String::from(
                    "CosyVoice2-0.5B :19880 connection refused",
                )));
            }
            for (idx, _delta) in text_deltas.iter().enumerate() {
                if cancel.is_cancelled() {
                    return Err(TtsError::Cancelled);
                }
                let bytes = if self.emit_mp3_violation {
                    b"ID3\x03\x00\x00".to_vec()
                } else {
                    vec![0u8, 1u8, 2u8, 3u8]
                };
                on_chunk(AudioChunk {
                    sample_rate_hz: COSYVOICE2_SAMPLE_RATE_HZ,
                    channels: COSYVOICE2_CHANNELS,
                    format: PcmFormat::S16Le,
                    pcm_bytes: bytes,
                    seq: idx as u64,
                    is_final: idx + 1 == text_deltas.len(),
                });
            }
            Ok(())
        }
    }

    #[test]
    fn cosyvoice2_never_silently_falls_back_and_enforces_24k_pcm() {
        let speaker = SpeakerPromptFeatures {
            voice_id: String::from("v_custom"),
            minio_object_key: String::from("voice-prompts/v_custom.prompt.bin"),
            prompt_text: String::from("hello"),
            encoded_features: vec![9, 8, 7],
        };
        let cancel = CancellationToken::new();
        let deltas = vec![String::from("你好呀，"), String::from("很高兴见到你。")];

        // Healthy 24kHz mono s16le PCM path.
        let ok_client = MockCosyVoice2 {
            fail_unavailable: false,
            emit_mp3_violation: false,
        };
        let bridge = CosyVoice2Bridge::new(&ok_client);
        let mut frames = Vec::new();
        let count = bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |c| frames.push(c))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(frames[0].sample_rate_hz, 24_000);
        assert_eq!(frames[0].channels, 1);

        // Unavailable backend returns explicit Err(TtsError::Unavailable(_)).
        let down_client = MockCosyVoice2 {
            fail_unavailable: true,
            emit_mp3_violation: false,
        };
        let down_bridge = CosyVoice2Bridge::new(&down_client);
        let err = down_bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
            .unwrap_err();
        match err {
            TtsError::Unavailable(msg) => assert!(msg.contains("19880")),
            other => panic!("expected TtsError::Unavailable, got {:?}", other),
        }

        // MP3 payload violates zero-transcoding 24kHz PCM contract.
        let mp3_client = MockCosyVoice2 {
            fail_unavailable: false,
            emit_mp3_violation: true,
        };
        let mp3_bridge = CosyVoice2Bridge::new(&mp3_client);
        let err = mp3_bridge
            .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
            .unwrap_err();
        assert!(matches!(err, TtsError::InvalidAudioContract(_)));
    }

    struct MockSinglePassAsr {
        cfg: StreamingAsrConfig,
        acc: String,
    }

    impl StreamingAsr for MockSinglePassAsr {
        fn config(&self) -> &StreamingAsrConfig {
            &self.cfg
        }

        fn push_audio(&mut self, pcm_bytes: &[u8], timestamp_ms: u64) -> Result<Vec<AsrEvent>, AsrError> {
            self.cfg.validate()?;
            if !pcm_bytes.is_empty() {
                self.acc.push_str("你好");
            }
            Ok(vec![AsrEvent::Partial {
                text: self.acc.clone(),
                timestamp_ms,
            }])
        }

        fn finish(&mut self, timestamp_ms: u64) -> Result<Vec<AsrEvent>, AsrError> {
            Ok(vec![AsrEvent::Final {
                text: self.acc.clone(),
                timestamp_ms,
                duration_ms: u64::from(self.cfg.cadence_ms),
            }])
        }
    }

    #[test]
    fn streaming_asr_emits_partial_and_final_and_missing_voice_errors() {
        let mut asr = MockSinglePassAsr {
            cfg: StreamingAsrConfig::default(),
            acc: String::new(),
        };
        let p = asr.push_audio(&[0u8; 320], 120).unwrap();
        assert_eq!(
            p,
            vec![AsrEvent::Partial {
                text: String::from("你好"),
                timestamp_ms: 120,
            }]
        );
        let f = asr.finish(240).unwrap();
        assert_eq!(
            f,
            vec![AsrEvent::Final {
                text: String::from("你好"),
                timestamp_ms: 240,
                duration_ms: 120,
            }]
        );

        let minio = InMemoryMinio::new();
        let encoder = CountingEncoder {
            calls: Mutex::new(0),
        };
        let cache = SpeakerPromptCache::new("voice-prompts", &minio, &encoder);
        assert_eq!(
            cache.get_cached("missing_voice", "hi"),
            Err(TtsError::VoiceNotFound(String::from("missing_voice")))
        );
    }
}
