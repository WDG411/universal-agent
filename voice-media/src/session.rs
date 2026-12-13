//! End-to-end `VoiceMediaSession` orchestrator and decoupled FFI/gRPC service traits.
//!
//! Pipeline (pure conversation, zero RAG / knowledge-base logic):
//! Uplink 20ms 16kHz PCM -> 280ms Pre-roll + Silero VAD + <20ms Semantic Turn Detector
//! -> Two-stage Barge-In (30ms SoftPause fade-out / 150ms HardCancel / ResumePlayback)
//! -> Streaming ASR -> Pure Conversational LLM -> 24kHz Cloned PCM TTS
//! -> LiveKit Downlink Audio Track + DataChannel Signaling.
//!
//! Strict reliability invariant:
//! Any TTS failure MUST surface as `Err(VoiceError::TtsFailed { .. })` and emit a signaling
//! `error` event — NEVER silently fall back to another voice or swallow the failure.

use std::collections::VecDeque;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::audio::{
    resample_16k_to_24k, FadeEnvelope, DEFAULT_FRAME_SAMPLES_24K, INPUT_SAMPLE_RATE_HZ,
    OUTPUT_SAMPLE_RATE_HZ,
};
use crate::signaling::{SignalingPayload, VoiceSignalingEvent};
use crate::turn::{
    BargeInAction, BargeInController, PlaybackState, TurnConfig, TurnLatencyMetrics,
    TurnLatencyTracker,
};
use crate::vad::{AcousticVad, SemanticTurnDetector, TurnBoundaryConfig, TurnBoundaryEvent, TurnBoundaryTracker};

/// Explicit error type for the voice media pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceError {
    AsrFailed { code: String, message: String },
    LlmFailed { code: String, message: String },
    TtsFailed { code: String, message: String },
    TransportFailed { code: String, message: String },
    InvalidState(String),
}

impl VoiceError {
    pub fn code(&self) -> &str {
        match self {
            VoiceError::AsrFailed { code, .. } => code,
            VoiceError::LlmFailed { code, .. } => code,
            VoiceError::TtsFailed { code, .. } => code,
            VoiceError::TransportFailed { code, .. } => code,
            VoiceError::InvalidState(_) => "INVALID_STATE",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            VoiceError::AsrFailed { message, .. } => message,
            VoiceError::LlmFailed { message, .. } => message,
            VoiceError::TtsFailed { message, .. } => message,
            VoiceError::TransportFailed { message, .. } => message,
            VoiceError::InvalidState(msg) => msg,
        }
    }
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code(), self.message())
    }
}

impl std::error::Error for VoiceError {}

/// Monotonic/wall clock abstraction for deterministic QoS metrics and signaling timestamps.
pub trait Clock {
    fn now_ms(&self) -> i64;
}

/// Default production wall-clock implementation backed by `SystemTime`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_millis() as i64,
            Err(_) => 0,
        }
    }
}

/// Pure conversational history turn (aligned with `ai_engine.proto` `ChatMessage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMessage {
    pub role: String,
    pub content: String,
}

/// Request payload for pure conversational voice LLM streaming (NO RAG / NO knowledge tools).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceLlmRequest {
    pub session_id: String,
    pub turn_id: String,
    pub user_text: String,
    pub model_id: String,
    pub history: Vec<ConversationMessage>,
}

/// Incremental text token chunk from the conversational LLM stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextTokenChunk {
    pub token: String,
    pub is_final: bool,
    pub finish_reason: String,
}

/// Cloned TTS voice parameters (aligned with `ai_engine.proto` `StreamTtsRequest`).
#[derive(Debug, Clone, PartialEq)]
pub struct TtsVoiceConfig {
    pub voice_id: String,
    pub prompt_cache_uri: String,
    pub speed: f32,
}

impl Default for TtsVoiceConfig {
    fn default() -> Self {
        Self {
            voice_id: "default-clone".to_string(),
            prompt_cache_uri: String::new(),
            speed: 1.0,
        }
    }
}

/// Native 24kHz mono 16-bit PCM chunk produced by streaming TTS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcmAudioChunk {
    pub pcm: Vec<i16>,
    pub sample_rate: u32,
    pub is_final: bool,
}

/// Streaming ASR trait (decouples FunASR / Whisper / SenseVoice gRPC or FFI backend).
pub trait StreamingAsr {
    /// Feeds a 16kHz mono PCM frame during active speech, returning an optional partial transcript.
    fn feed_audio(&mut self, pcm_16k: &[i16]) -> Result<Option<String>, VoiceError>;

    /// Finalizes the committed utterance (including 280ms pre-roll) into a final transcript.
    fn finalize_utterance(&mut self, utterance_pcm_16k: &[i16]) -> Result<String, VoiceError>;

    /// Resets internal ASR streaming state between turns or on cancel.
    fn reset(&mut self) {}
}

/// Pure conversational LLM streaming trait (decouples `ai-engine` `StreamVoiceReply` gRPC client).
pub trait ConversationalLlm {
    fn stream_reply(
        &mut self,
        req: &VoiceLlmRequest,
        on_token: &mut dyn FnMut(TextTokenChunk) -> Result<(), VoiceError>,
    ) -> Result<(), VoiceError>;

    fn cancel_turn(&mut self, _turn_id: &str) {}
}

/// Bidirectional streaming cloned TTS trait (decouples `ai-engine` `StreamTts` gRPC client).
///
/// Implementations MUST return `Err(VoiceError::TtsFailed { .. })` on any synthesis error and
/// MUST NOT silently substitute another voice or fallback engine.
pub trait StreamingTts {
    fn synthesize_delta(
        &mut self,
        cfg: &TtsVoiceConfig,
        text_delta: &str,
        end_of_turn: bool,
        on_audio: &mut dyn FnMut(PcmAudioChunk) -> Result<(), VoiceError>,
    ) -> Result<(), VoiceError>;

    fn cancel_turn(&mut self, _turn_id: &str) {}
}

/// LiveKit downlink room audio track + DataChannel signaling transport trait.
pub trait MediaTransport {
    fn publish_audio_24k(&mut self, pcm_24k: &[i16]) -> Result<(), VoiceError>;
    fn publish_signaling(&mut self, event: &VoiceSignalingEvent) -> Result<(), VoiceError>;
}

/// Configuration for `VoiceMediaSession`.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub session_id: String,
    pub model_id: String,
    pub tts_voice: TtsVoiceConfig,
    /// Number of Unicode characters buffered before flushing a delta to streaming TTS (4-6 chars).
    pub tts_chunk_chars: usize,
    pub turn_config: TurnConfig,
    pub vad_config: TurnBoundaryConfig,
    pub max_history_messages: usize,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            session_id: "voice-session-default".to_string(),
            model_id: "qwen-plus".to_string(),
            tts_voice: TtsVoiceConfig::default(),
            tts_chunk_chars: 5,
            turn_config: TurnConfig::default(),
            vad_config: TurnBoundaryConfig::default(),
            max_history_messages: 40,
        }
    }
}

/// Complete low-latency voice media session orchestrator.
pub struct VoiceMediaSession<V, S, A, L, T, M, C>
where
    V: AcousticVad,
    S: SemanticTurnDetector,
    A: StreamingAsr,
    L: ConversationalLlm,
    T: StreamingTts,
    M: MediaTransport,
    C: Clock,
{
    config: SessionConfig,
    vad_tracker: TurnBoundaryTracker<V, S>,
    barge_in: BargeInController,
    fade_envelope: FadeEnvelope,
    asr: A,
    llm: L,
    tts: T,
    transport: M,
    clock: C,
    seq: u64,
    turn_counter: u64,
    active_turn_id: Option<String>,
    pending_turn_id: Option<String>,
    current_partial: String,
    speech_end_ts_ms: Option<i64>,
    history: Vec<ConversationMessage>,
    pending_playback_24k: VecDeque<Vec<i16>>,
    last_metrics: Option<TurnLatencyMetrics>,
}

impl<V, S, A, L, T, M, C> VoiceMediaSession<V, S, A, L, T, M, C>
where
    V: AcousticVad,
    S: SemanticTurnDetector,
    A: StreamingAsr,
    L: ConversationalLlm,
    T: StreamingTts,
    M: MediaTransport,
    C: Clock,
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: SessionConfig,
        vad: V,
        semantic: S,
        asr: A,
        llm: L,
        tts: T,
        transport: M,
        clock: C,
    ) -> Self {
        let vad_tracker = TurnBoundaryTracker::new(config.vad_config, vad, semantic);
        let barge_in = BargeInController::new(config.turn_config);
        let fade_envelope =
            FadeEnvelope::new(OUTPUT_SAMPLE_RATE_HZ, config.turn_config.soft_pause_fade_ms);
        Self {
            config,
            vad_tracker,
            barge_in,
            fade_envelope,
            asr,
            llm,
            tts,
            transport,
            clock,
            seq: 0,
            turn_counter: 0,
            active_turn_id: None,
            pending_turn_id: None,
            current_partial: String::new(),
            speech_end_ts_ms: None,
            history: Vec::new(),
            pending_playback_24k: VecDeque::new(),
            last_metrics: None,
        }
    }

    pub fn transport(&self) -> &M {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut M {
        &mut self.transport
    }

    pub fn history(&self) -> &[ConversationMessage] {
        &self.history
    }

    pub fn last_metrics(&self) -> Option<TurnLatencyMetrics> {
        self.last_metrics
    }

    pub fn playback_state(&self) -> PlaybackState {
        self.barge_in.state()
    }

    pub fn pending_playback_frames(&self) -> usize {
        self.pending_playback_24k.len()
    }

    /// Emits `session_ready` over LiveKit DataChannel signaling.
    pub fn start(&mut self) -> Result<(), VoiceError> {
        self.emit_signaling(SignalingPayload::SessionReady {
            session_id: self.config.session_id.clone(),
            output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
        })
    }

    /// Processes a single 20ms uplink 16kHz mono PCM frame from the user's microphone track.
    ///
    /// Returns `Ok(Some(metrics))` when a user turn commits and finishes generating its reply.
    pub fn on_uplink_frame(
        &mut self,
        pcm_16k: &[i16],
        frame_ms: u32,
    ) -> Result<Option<TurnLatencyMetrics>, VoiceError> {
        let event = self
            .vad_tracker
            .process_frame(pcm_16k, frame_ms, &self.current_partial);

        let acoustic_speaking =
            self.vad_tracker.last_speech_prob() >= self.config.vad_config.speech_prob_threshold;

        // Track approximate speech-end timestamp for VAD latency measurement.
        if self.vad_tracker.is_in_speech() {
            if acoustic_speaking {
                self.speech_end_ts_ms = None;
            } else if self.speech_end_ts_ms.is_none() {
                self.speech_end_ts_ms = Some(self.clock.now_ms());
            }
        }

        // Emit VadState signaling event.
        self.emit_signaling(SignalingPayload::VadState {
            speaking: acoustic_speaking,
            amplitude: self.vad_tracker.last_amplitude(),
            turn_complete_prob: self.vad_tracker.last_turn_complete_prob(),
        })?;

        // Feed streaming ASR while user utterance is active.
        let mut asr_token_confirmed = false;
        if matches!(
            event,
            TurnBoundaryEvent::Speaking | TurnBoundaryEvent::TurnCommitted(_)
        ) {
            if self.pending_turn_id.is_none() {
                self.pending_turn_id = Some(self.allocate_turn_id());
            }
            match self.asr.feed_audio(pcm_16k) {
                Ok(Some(partial)) => {
                    if !partial.trim().is_empty() && partial != self.current_partial {
                        self.current_partial = partial.clone();
                        asr_token_confirmed = true;
                        let turn_id = self
                            .pending_turn_id
                            .clone()
                            .unwrap_or_else(|| "turn-pending".to_string());
                        self.emit_signaling(SignalingPayload::TranscriptPartial {
                            turn_id,
                            text: partial,
                        })?;
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    self.emit_error_best_effort(&err);
                    return Err(err);
                }
            }
        }

        // Evaluate two-stage barge-in if assistant playback is currently active.
        if self.barge_in.is_playback_active() {
            match self
                .barge_in
                .on_frame(frame_ms, acoustic_speaking, asr_token_confirmed)
            {
                BargeInAction::None => {}
                BargeInAction::SoftPause { fade_out_ms } => {
                    self.fade_envelope.trigger_fade_out(fade_out_ms);
                    if let Some(turn_id) = self.active_turn_id.clone() {
                        self.emit_signaling(SignalingPayload::SoftPause {
                            turn_id,
                            fade_out_ms,
                        })?;
                    }
                }
                BargeInAction::ResumePlayback => {
                    self.fade_envelope
                        .trigger_fade_in(self.config.turn_config.soft_pause_fade_ms);
                    if let Some(turn_id) = self.active_turn_id.clone() {
                        self.emit_signaling(SignalingPayload::ResumePlayback { turn_id })?;
                    }
                }
                BargeInAction::HardCancel => {
                    self.fade_envelope.mute_immediate();
                    self.pending_playback_24k.clear();
                    if let Some(turn_id) = self.active_turn_id.take() {
                        self.llm.cancel_turn(&turn_id);
                        self.tts.cancel_turn(&turn_id);
                        let reason = if asr_token_confirmed {
                            "asr_token_confirmed".to_string()
                        } else {
                            "sustained_user_speech".to_string()
                        };
                        self.emit_signaling(SignalingPayload::HardCancel { turn_id, reason })?;
                    }
                }
            }
        }

        // Pump one buffered 24kHz downlink playback frame (applying smooth fade envelope).
        self.pump_one_playback_frame()?;

        // If user turn committed, execute ASR finalize -> Pure Conversational LLM -> 24kHz TTS.
        if let TurnBoundaryEvent::TurnCommitted(utterance_pcm) = event {
            let metrics = self.execute_committed_turn(&utterance_pcm)?;
            return Ok(metrics);
        }

        Ok(None)
    }

    /// Pumps one queued 24kHz downlink audio frame through `FadeEnvelope` to `MediaTransport`.
    /// Returns `Ok(true)` if a frame was published, `Ok(false)` if playback queue is empty.
    pub fn pump_one_playback_frame(&mut self) -> Result<bool, VoiceError> {
        if !self.barge_in.is_playback_active() {
            return Ok(false);
        }
        if let Some(mut frame) = self.pending_playback_24k.pop_front() {
            self.fade_envelope.apply_in_place(&mut frame);
            self.transport.publish_audio_24k(&frame)?;
            if self.pending_playback_24k.is_empty()
                && self.barge_in.state() == PlaybackState::Speaking
            {
                self.barge_in.finish_speaking();
                self.active_turn_id = None;
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn execute_committed_turn(
        &mut self,
        utterance_pcm_16k: &[i16],
    ) -> Result<Option<TurnLatencyMetrics>, VoiceError> {
        let vad_commit_ts = self.clock.now_ms();
        let speech_end_ts = self.speech_end_ts_ms.take().unwrap_or(vad_commit_ts);
        let mut latency = TurnLatencyTracker::new(speech_end_ts);
        latency.mark_vad_commit(vad_commit_ts);

        let turn_id = self
            .pending_turn_id
            .take()
            .unwrap_or_else(|| self.allocate_turn_id());
        self.current_partial.clear();

        // 1. Finalize streaming ASR.
        let final_text = match self.asr.finalize_utterance(utterance_pcm_16k) {
            Ok(text) => {
                self.asr.reset();
                text
            }
            Err(err) => {
                self.asr.reset();
                self.emit_error_best_effort(&err);
                return Err(err);
            }
        };
        latency.mark_asr_final(self.clock.now_ms());

        let trimmed = final_text.trim().to_string();
        if trimmed.is_empty() {
            return Ok(None);
        }

        self.emit_signaling(SignalingPayload::TranscriptFinal {
            turn_id: turn_id.clone(),
            text: trimmed.clone(),
        })?;

        // 2. Prepare pure conversational LLM request (strictly NO RAG / knowledge tools).
        let llm_req = VoiceLlmRequest {
            session_id: self.config.session_id.clone(),
            turn_id: turn_id.clone(),
            user_text: trimmed.clone(),
            model_id: self.config.model_id.clone(),
            history: self.history.clone(),
        };

        self.active_turn_id = Some(turn_id.clone());
        self.barge_in.start_speaking();
        self.fade_envelope.reset_normal();
        self.pending_playback_24k.clear();

        // 3. Stream LLM tokens -> incremental 4-6 char deltas -> 24kHz cloned TTS.
        let mut assistant_full_reply = String::new();
        let mut tts_text_buf = String::new();
        let tts_chunk_chars = self.config.tts_chunk_chars.max(1);
        let tts_voice = self.config.tts_voice.clone();

        // We collect tokens via the streaming callback while driving TTS incrementally.
        let mut first_audio_published = false;
        let mut pipeline_err: Option<VoiceError> = None;

        // Borrow split so closures can access llm, tts, transport, clock, and playback queue cleanly.
        let llm = &mut self.llm;
        let tts = &mut self.tts;
        let transport = &mut self.transport;
        let clock = &self.clock;
        let seq = &mut self.seq;
        let playback_queue = &mut self.pending_playback_24k;

        let llm_res = llm.stream_reply(&llm_req, &mut |chunk| {
            if !chunk.token.is_empty() {
                latency.mark_first_llm_token(clock.now_ms());
                assistant_full_reply.push_str(&chunk.token);
                tts_text_buf.push_str(&chunk.token);

                *seq += 1;
                let ev = VoiceSignalingEvent::new(
                    *seq,
                    clock.now_ms(),
                    SignalingPayload::AssistantToken {
                        turn_id: turn_id.clone(),
                        text: chunk.token.clone(),
                    },
                );
                transport.publish_signaling(&ev)?;
            }

            let should_flush =
                tts_text_buf.chars().count() >= tts_chunk_chars || chunk.is_final;
            if should_flush && (!tts_text_buf.is_empty() || chunk.is_final) {
                let delta = std::mem::take(&mut tts_text_buf);
                tts.synthesize_delta(&tts_voice, &delta, chunk.is_final, &mut |audio_chunk| {
                    let pcm_24k = normalize_to_24k(&audio_chunk)?;
                    if !pcm_24k.is_empty() {
                        if !first_audio_published {
                            latency.mark_first_tts_audio(clock.now_ms());
                            first_audio_published = true;
                        }
                        enqueue_24k_frames(playback_queue, &pcm_24k);
                    }
                    Ok(())
                })?;
            }
            Ok(())
        });

        if let Err(err) = llm_res {
            pipeline_err = Some(err);
        } else if !tts_text_buf.is_empty() {
            // Flush any trailing characters if the LLM stream ended without setting `is_final`.
            let delta = std::mem::take(&mut tts_text_buf);
            if let Err(err) = tts.synthesize_delta(&tts_voice, &delta, true, &mut |audio_chunk| {
                let pcm_24k = normalize_to_24k(&audio_chunk)?;
                if !pcm_24k.is_empty() {
                    if !first_audio_published {
                        latency.mark_first_tts_audio(clock.now_ms());
                        first_audio_published = true;
                    }
                    enqueue_24k_frames(playback_queue, &pcm_24k);
                }
                Ok(())
            }) {
                pipeline_err = Some(err);
            }
        }

        if let Some(err) = pipeline_err {
            self.pending_playback_24k.clear();
            self.barge_in.finish_speaking();
            self.active_turn_id = None;
            self.emit_error_best_effort(&err);
            return Err(err);
        }

        // Publish the very first 20ms downlink frame immediately for minimum TTFA.
        self.pump_one_playback_frame()?;

        // Update pure conversation history.
        self.push_history("user", trimmed);
        if !assistant_full_reply.is_empty() {
            self.push_history("assistant", assistant_full_reply);
        }

        latency.mark_turn_done(self.clock.now_ms());
        let metrics = latency.snapshot();
        self.last_metrics = Some(metrics);

        self.emit_signaling(SignalingPayload::TurnDone {
            turn_id,
            ttfa_ms: metrics.ttfa_ms,
            e2e_ms: metrics.e2e_ms,
        })?;

        Ok(Some(metrics))
    }

    fn allocate_turn_id(&mut self) -> String {
        self.turn_counter += 1;
        format!("{}-t{}", self.config.session_id, self.turn_counter)
    }

    fn emit_signaling(&mut self, payload: SignalingPayload) -> Result<(), VoiceError> {
        self.seq += 1;
        let event = VoiceSignalingEvent::new(self.seq, self.clock.now_ms(), payload);
        self.transport.publish_signaling(&event)
    }

    fn emit_error_best_effort(&mut self, err: &VoiceError) {
        let _ = self.emit_signaling(SignalingPayload::Error {
            code: err.code().to_string(),
            message: err.message().to_string(),
        });
    }

    fn push_history(&mut self, role: &str, content: String) {
        self.history.push(ConversationMessage {
            role: role.to_string(),
            content,
        });
        if self.history.len() > self.config.max_history_messages {
            let overflow = self.history.len() - self.config.max_history_messages;
            self.history.drain(0..overflow);
        }
    }
}

fn normalize_to_24k(chunk: &PcmAudioChunk) -> Result<Vec<i16>, VoiceError> {
    if chunk.sample_rate == OUTPUT_SAMPLE_RATE_HZ {
        Ok(chunk.pcm.clone())
    } else if chunk.sample_rate == INPUT_SAMPLE_RATE_HZ {
        Ok(resample_16k_to_24k(&chunk.pcm))
    } else {
        Err(VoiceError::TtsFailed {
            code: "UNSUPPORTED_SAMPLE_RATE".to_string(),
            message: format!("unsupported TTS sample_rate: {}", chunk.sample_rate),
        })
    }
}

fn enqueue_24k_frames(queue: &mut VecDeque<Vec<i16>>, pcm_24k: &[i16]) {
    for slice in pcm_24k.chunks(DEFAULT_FRAME_SAMPLES_24K) {
        queue.push_back(slice.to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vad::{EnergyAcousticVad, HeuristicSemanticTurnDetector};
    use std::cell::Cell;

    struct StepClock {
        now: Cell<i64>,
        step: i64,
    }

    impl StepClock {
        fn new(start: i64, step: i64) -> Self {
            Self {
                now: Cell::new(start),
                step,
            }
        }
    }

    impl Clock for StepClock {
        fn now_ms(&self) -> i64 {
            let cur = self.now.get();
            self.now.set(cur + self.step);
            cur
        }
    }

    struct MockAsr {
        partial_after_frames: usize,
        seen_frames: usize,
        partial_text: String,
        final_text: String,
        last_utterance_len: usize,
    }

    impl MockAsr {
        fn new(partial_after_frames: usize, partial: &str, final_text: &str) -> Self {
            Self {
                partial_after_frames,
                seen_frames: 0,
                partial_text: partial.to_string(),
                final_text: final_text.to_string(),
                last_utterance_len: 0,
            }
        }
    }

    impl StreamingAsr for MockAsr {
        fn feed_audio(&mut self, _pcm_16k: &[i16]) -> Result<Option<String>, VoiceError> {
            self.seen_frames += 1;
            if self.seen_frames == self.partial_after_frames && !self.partial_text.is_empty() {
                Ok(Some(self.partial_text.clone()))
            } else {
                Ok(None)
            }
        }

        fn finalize_utterance(&mut self, utterance_pcm_16k: &[i16]) -> Result<String, VoiceError> {
            self.last_utterance_len = utterance_pcm_16k.len();
            Ok(self.final_text.clone())
        }

        fn reset(&mut self) {
            self.seen_frames = 0;
        }
    }

    struct MockLlm {
        tokens: Vec<&'static str>,
        cancelled_turns: Vec<String>,
    }

    impl MockLlm {
        fn new(tokens: Vec<&'static str>) -> Self {
            Self {
                tokens,
                cancelled_turns: Vec::new(),
            }
        }
    }

    impl ConversationalLlm for MockLlm {
        fn stream_reply(
            &mut self,
            _req: &VoiceLlmRequest,
            on_token: &mut dyn FnMut(TextTokenChunk) -> Result<(), VoiceError>,
        ) -> Result<(), VoiceError> {
            let last_idx = self.tokens.len().saturating_sub(1);
            for (idx, tok) in self.tokens.iter().enumerate() {
                let is_final = idx == last_idx;
                on_token(TextTokenChunk {
                    token: (*tok).to_string(),
                    is_final,
                    finish_reason: if is_final {
                        "stop".to_string()
                    } else {
                        String::new()
                    },
                })?;
            }
            Ok(())
        }

        fn cancel_turn(&mut self, turn_id: &str) {
            self.cancelled_turns.push(turn_id.to_string());
        }
    }

    struct MockTts {
        fail: bool,
        frames_per_delta: usize,
        cancelled_turns: Vec<String>,
        deltas_received: Vec<String>,
    }

    impl MockTts {
        fn ok(frames_per_delta: usize) -> Self {
            Self {
                fail: false,
                frames_per_delta,
                cancelled_turns: Vec::new(),
                deltas_received: Vec::new(),
            }
        }

        fn failing() -> Self {
            Self {
                fail: true,
                frames_per_delta: 0,
                cancelled_turns: Vec::new(),
                deltas_received: Vec::new(),
            }
        }
    }

    impl StreamingTts for MockTts {
        fn synthesize_delta(
            &mut self,
            _cfg: &TtsVoiceConfig,
            text_delta: &str,
            end_of_turn: bool,
            on_audio: &mut dyn FnMut(PcmAudioChunk) -> Result<(), VoiceError>,
        ) -> Result<(), VoiceError> {
            self.deltas_received.push(text_delta.to_string());
            if self.fail {
                return Err(VoiceError::TtsFailed {
                    code: "TTS_UPSTREAM_503".to_string(),
                    message: "cloned voice backend unavailable".to_string(),
                });
            }
            let total_samples = self.frames_per_delta * DEFAULT_FRAME_SAMPLES_24K;
            on_audio(PcmAudioChunk {
                pcm: vec![10_000i16; total_samples],
                sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                is_final: end_of_turn,
            })
        }

        fn cancel_turn(&mut self, turn_id: &str) {
            self.cancelled_turns.push(turn_id.to_string());
        }
    }

    #[derive(Default)]
    struct MockTransport {
        audio_frames: Vec<Vec<i16>>,
        events: Vec<VoiceSignalingEvent>,
    }

    impl MediaTransport for MockTransport {
        fn publish_audio_24k(&mut self, pcm_24k: &[i16]) -> Result<(), VoiceError> {
            self.audio_frames.push(pcm_24k.to_vec());
            Ok(())
        }

        fn publish_signaling(&mut self, event: &VoiceSignalingEvent) -> Result<(), VoiceError> {
            self.events.push(event.clone());
            Ok(())
        }
    }

    #[test]
    fn full_e2e_dialogue_with_barge_in_soft_pause_resume_and_hard_cancel() {
        let mut session = VoiceMediaSession::new(
            SessionConfig {
                session_id: "s-e2e".to_string(),
                tts_chunk_chars: 4,
                ..SessionConfig::default()
            },
            EnergyAcousticVad::default(),
            HeuristicSemanticTurnDetector,
            MockAsr::new(1, "你好。", "你好。"),
            MockLlm::new(vec!["你好呀，", "今天过得", "怎么样？"]),
            MockTts::ok(5), // 15 downlink frames total (300ms of 24kHz audio)
            MockTransport::default(),
            StepClock::new(10_000, 10),
        );

        session.start().expect("session start");
        assert!(matches!(
            session.transport().events[0].payload,
            SignalingPayload::SessionReady {
                output_sample_rate: 24_000,
                ..
            }
        ));

        let silence = vec![0i16; 320];
        let speech = vec![12_000i16; 320];

        // 1. Pre-roll silence (40ms) + user speech (60ms) + short silence (180ms = 9 frames)
        for _ in 0..2 {
            assert!(session.on_uplink_frame(&silence, 20).unwrap().is_none());
        }
        for _ in 0..3 {
            assert!(session.on_uplink_frame(&speech, 20).unwrap().is_none());
        }
        let mut turn_metrics = None;
        for _ in 0..9 {
            if let Some(m) = session.on_uplink_frame(&silence, 20).unwrap() {
                turn_metrics = Some(m);
            }
        }

        let metrics = turn_metrics.expect("turn should commit at 180ms with terminal punctuation");
        assert!(metrics.e2e_ms > 0);
        assert_eq!(session.history().len(), 2);
        assert_eq!(session.history()[0].role, "user");
        assert_eq!(session.history()[0].content, "你好。");
        assert_eq!(session.history()[1].role, "assistant");
        assert_eq!(session.history()[1].content, "你好呀，今天过得怎么样？");
        assert_eq!(session.playback_state(), PlaybackState::Speaking);
        assert!(session.pending_playback_frames() > 8);

        // 2. Brief cough (20ms speech then 20ms silence) -> SoftPause then ResumePlayback!
        // Reset ASR partial so cough does not immediately trigger asr_token_confirmed
        session.asr.partial_text.clear();
        session.on_uplink_frame(&speech, 20).unwrap();
        assert!(matches!(
            session.playback_state(),
            PlaybackState::SoftPaused { .. }
        ));
        session.on_uplink_frame(&silence, 20).unwrap();
        assert_eq!(session.playback_state(), PlaybackState::Speaking);

        // 3. Sustained user barge-in (>= 150ms = 8 x 20ms speech frames) -> SoftPause then HardCancel!
        for _ in 0..8 {
            session.on_uplink_frame(&speech, 20).unwrap();
        }
        assert_eq!(session.playback_state(), PlaybackState::Idle);
        assert_eq!(session.pending_playback_frames(), 0);
        assert_eq!(session.llm.cancelled_turns.len(), 1);
        assert_eq!(session.tts.cancelled_turns.len(), 1);

        // Verify signaling sequence contains SoftPause, ResumePlayback, HardCancel, AssistantToken, TurnDone
        let events = &session.transport().events;
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::TranscriptFinal { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::AssistantToken { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::TurnDone { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::SoftPause { fade_out_ms: 30, .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::ResumePlayback { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.payload, SignalingPayload::HardCancel { .. })));
    }

    #[test]
    fn tts_failure_explicitly_propagates_voice_error_without_silent_fallback() {
        let mut session = VoiceMediaSession::new(
            SessionConfig {
                session_id: "s-tts-fail".to_string(),
                tts_chunk_chars: 3,
                ..SessionConfig::default()
            },
            EnergyAcousticVad::default(),
            HeuristicSemanticTurnDetector,
            MockAsr::new(1, "测试。", "测试。"),
            MockLlm::new(vec!["你好世界"]),
            MockTts::failing(),
            MockTransport::default(),
            StepClock::new(1_000, 10),
        );

        session.start().unwrap();
        let speech = vec![12_000i16; 320];
        let silence = vec![0i16; 320];

        session.on_uplink_frame(&speech, 20).unwrap();
        let mut got_err = None;
        for _ in 0..9 {
            match session.on_uplink_frame(&silence, 20) {
                Ok(_) => {}
                Err(e) => {
                    got_err = Some(e);
                    break;
                }
            }
        }

        let err = got_err.expect("TTS failure MUST propagate explicitly");
        assert!(matches!(
            err,
            VoiceError::TtsFailed { ref code, .. } if code == "TTS_UPSTREAM_503"
        ));
        assert_eq!(session.playback_state(), PlaybackState::Idle);
        assert!(session.transport().audio_frames.is_empty());
        assert!(session.transport().events.iter().any(|e| matches!(
            e.payload,
            SignalingPayload::Error { ref code, .. } if code == "TTS_UPSTREAM_503"
        )));
    }
}
