//! Strategy-driven ASR pipeline decoupling `rtc_engine` from concrete VAD/ASR models.
//!
//! Supports three modes while keeping Streaming Zipformer 100% intact:
//! - `AsrMode::Dual`:       Silero VAD v5 + Zipformer streaming partials + SenseVoiceSmall final refinement
//! - `AsrMode::Zipformer`:  Silero VAD v5 + Zipformer streaming only (lowest latency)
//! - `AsrMode::SenseVoice`: Silero VAD v5 + SenseVoiceSmall utterance recognition only

use std::sync::Arc;
use std::time::Instant;

use crate::asr_sensevoice::{OfflineAsrEngine, OfflineAsrResult};
use crate::asr_streaming::{StreamingAsrEngine, StreamingAsrSession};
use crate::audio::{RingAudioBuffer, INPUT_SAMPLE_RATE_HZ};
use crate::denoiser::{DenoiserScope, GtcrnDenoiserFactory, OnlineAudioDenoiser};
use crate::vad::{AcousticVad, EnergyAcousticVad};
use crate::vad_silero::SileroVadFactory;

/// Maximum buffered utterance length (20s @ 16kHz) for offline SenseVoice refinement.
const MAX_UTTERANCE_SAMPLES_16K: usize = 16_000 * 20;
/// Trailing silence duration (ms) to commit an utterance when VAD ends speech.
const VAD_COMMIT_SILENCE_MS: u32 = 480;
/// Minimum speech duration (ms) before committing an utterance.
const MIN_SPEECH_MS: u32 = 120;
/// Onset confirmation duration (ms) before reporting an active utterance to clients
/// (3 frames @ 20ms filters transient keyboard clicks / taps without adding UI lag).
const ONSET_CONFIRM_MS: u32 = 60;
/// Silence window (ms) after which a sub-MIN_SPEECH_MS noise burst is discarded and
/// `in_speech` resets cleanly to `false`.
const SHORT_NOISE_DISCARD_MS: u32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsrMode {
    Dual,
    Zipformer,
    SenseVoice,
}

impl AsrMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zipformer" | "streaming" | "server_streaming" => Self::Zipformer,
            "sensevoice" | "sensevoice_small" | "offline" | "server_offline" => Self::SenseVoice,
            _ => Self::Dual,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dual => "dual",
            Self::Zipformer => "zipformer",
            Self::SenseVoice => "sensevoice",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalUtterance {
    pub text: String,
    pub lang: String,
    pub emotion: String,
    pub event: String,
    pub engine: String,
    pub speech_ms: u32,
    pub sensevoice_ms: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PipelineFrameResult {
    pub is_speech: bool,
    pub partial: Option<String>,
    pub final_utterance: Option<FinalUtterance>,
}

/// Filters hallucinated punctuation, single-char noise bursts, and SenseVoice non-speech events
/// before they can trigger LLM turns or consume the first-turn greeting fast-path.
#[derive(Debug, Clone, Copy, Default)]
pub struct UtteranceFilter;

impl UtteranceFilter {
    /// Returns `true` when SenseVoice tagged the segment as a non-speech acoustic event
    /// (e.g. `BGM`, `Laughter`, `Applause`, `Cough`, `Sneeze`, `Noise`).
    pub fn is_non_speech_event(event: &str) -> bool {
        let normalized = event
            .trim()
            .trim_matches(|c| matches!(c, '<' | '>' | '|'))
            .trim();
        !normalized.is_empty() && !normalized.eq_ignore_ascii_case("speech")
    }

    /// Returns `true` when the utterance carries meaningful speech worth sending to the LLM.
    pub fn is_valid(text: &str, event: &str) -> bool {
        Self::is_valid_with_mode(text, event, false)
    }

    /// Mode-aware utterance validator: in PSTN mode (`allow_short_backchannels = true`),
    /// relies solely on SenseVoice acoustic event tags (`BGM`/`Cough`/`Noise`/etc.) and
    /// alphanumeric presence so valid single-char phone answers like "嗯/好/行/对" are never dropped.
    pub fn is_valid_with_mode(text: &str, event: &str, allow_short_backchannels: bool) -> bool {
        if Self::is_non_speech_event(event) {
            return false;
        }
        let core: String = text
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .collect();
        if core.is_empty() {
            return false;
        }
        if allow_short_backchannels {
            let mut chars = core.chars();
            if let (Some(first), None) = (chars.next(), chars.next()) {
                return !first.is_ascii();
            }
            return true;
        }
        let mut chars = core.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if chars.next().is_none() {
            if first.is_ascii() {
                return false;
            }
            if matches!(
                first,
                '啊' | '呃'
                    | '额'
                    | '嗯'
                    | '哦'
                    | '唉'
                    | '哎'
                    | '诶'
                    | '呵'
                    | '哈'
                    | '嘿'
                    | '哼'
                    | '唔'
                    | '噢'
                    | '呀'
                    | '哇'
                    | '咦'
                    | '嘶'
                    | '咳'
            ) {
                return false;
            }
        }
        true
    }
}

/// Shared factory holding loaded VAD / Optional Online Denoiser / Streaming ASR / Offline ASR engines.
#[derive(Clone)]
pub struct AsrPipelineFactory {
    pub default_mode: AsrMode,
    pub vad_factory: Option<Arc<SileroVadFactory>>,
    pub denoiser_factory: Option<Arc<GtcrnDenoiserFactory>>,
    pub denoiser_scope: DenoiserScope,
    pub streaming_asr: Option<Arc<dyn StreamingAsrEngine>>,
    pub offline_asr: Option<Arc<dyn OfflineAsrEngine>>,
}

impl AsrPipelineFactory {
    pub fn new(
        default_mode: AsrMode,
        vad_factory: Option<Arc<SileroVadFactory>>,
        streaming_asr: Option<Arc<dyn StreamingAsrEngine>>,
        offline_asr: Option<Arc<dyn OfflineAsrEngine>>,
    ) -> Self {
        Self {
            default_mode,
            vad_factory,
            denoiser_factory: None,
            denoiser_scope: DenoiserScope::Off,
            streaming_asr,
            offline_asr,
        }
    }

    pub fn with_denoiser(
        mut self,
        denoiser_factory: Option<Arc<GtcrnDenoiserFactory>>,
        denoiser_scope: DenoiserScope,
    ) -> Self {
        self.denoiser_factory = denoiser_factory;
        self.denoiser_scope = if self.denoiser_factory.is_some() {
            denoiser_scope
        } else {
            DenoiserScope::Off
        };
        self
    }

    pub fn empty() -> Self {
        Self {
            default_mode: AsrMode::Dual,
            vad_factory: None,
            denoiser_factory: None,
            denoiser_scope: DenoiserScope::Off,
            streaming_asr: None,
            offline_asr: None,
        }
    }

    pub fn vad_name(&self) -> &'static str {
        self.vad_factory
            .as_ref()
            .map(|f| f.backend_name())
            .unwrap_or("energy-vad")
    }

    pub fn denoiser_name(&self) -> &'static str {
        if self.denoiser_factory.is_some() && self.denoiser_scope != DenoiserScope::Off {
            match self.denoiser_scope {
                DenoiserScope::Off => "off",
                DenoiserScope::VadOnly => "gtcrn(vad_only)",
                DenoiserScope::VadAndAsr => "gtcrn(vad_and_asr)",
            }
        } else {
            "off"
        }
    }

    pub fn streaming_asr_ready(&self) -> bool {
        self.streaming_asr.is_some()
    }

    pub fn sensevoice_ready(&self) -> bool {
        self.offline_asr.is_some()
    }

    pub fn is_any_asr_ready(&self) -> bool {
        self.streaming_asr.is_some() || self.offline_asr.is_some()
    }

    /// Resolves the effective mode for a session based on requested mode and loaded engines.
    pub fn resolve_mode(&self, requested: Option<AsrMode>) -> AsrMode {
        let want = requested.unwrap_or(self.default_mode);
        match want {
            AsrMode::Dual => {
                if self.streaming_asr.is_some() && self.offline_asr.is_some() {
                    AsrMode::Dual
                } else if self.streaming_asr.is_some() {
                    AsrMode::Zipformer
                } else if self.offline_asr.is_some() {
                    AsrMode::SenseVoice
                } else {
                    AsrMode::Dual
                }
            }
            AsrMode::Zipformer => {
                if self.streaming_asr.is_some() {
                    AsrMode::Zipformer
                } else if self.offline_asr.is_some() {
                    AsrMode::SenseVoice
                } else {
                    AsrMode::Zipformer
                }
            }
            AsrMode::SenseVoice => {
                if self.offline_asr.is_some() {
                    AsrMode::SenseVoice
                } else if self.streaming_asr.is_some() {
                    AsrMode::Zipformer
                } else {
                    AsrMode::SenseVoice
                }
            }
        }
    }

    /// Creates an isolated per-session `TurnAsrPipeline`.
    pub fn create_session(&self, requested_mode: Option<AsrMode>) -> TurnAsrPipeline {
        let mode = self.resolve_mode(requested_mode);
        let vad: Box<dyn AcousticVad + Send> = match &self.vad_factory {
            Some(f) => match f.create_session() {
                Ok(v) => Box::new(v),
                Err(err) => {
                    eprintln!(
                        "[voice-media] Silero VAD session init failed, falling back to EnergyAcousticVad: {}",
                        err
                    );
                    Box::new(EnergyAcousticVad::default())
                }
            },
            None => Box::new(EnergyAcousticVad::default()),
        };

        let streaming = match mode {
            AsrMode::Dual | AsrMode::Zipformer => self
                .streaming_asr
                .as_ref()
                .and_then(|e| Arc::clone(e).create_session().ok()),
            AsrMode::SenseVoice => None,
        };
        let offline = match mode {
            AsrMode::Dual | AsrMode::SenseVoice => self.offline_asr.clone(),
            AsrMode::Zipformer => None,
        };

        let denoiser: Option<Box<dyn OnlineAudioDenoiser>> =
            if self.denoiser_scope != DenoiserScope::Off {
                self.denoiser_factory
                    .as_ref()
                    .and_then(|f| match f.create_session() {
                        Ok(d) => Some(Box::new(d) as Box<dyn OnlineAudioDenoiser>),
                        Err(err) => {
                            eprintln!(
                                "[voice-media] GTCRN denoiser session init failed, running raw PCM: {}",
                                err
                            );
                            None
                        }
                    })
            } else {
                None
            };

        TurnAsrPipeline::from_parts(mode, vad, streaming, offline)
            .with_denoiser(denoiser, self.denoiser_scope)
    }
}

/// Stateful per-session ASR pipeline combining optional GTCRN denoiser + VAD + Streaming ASR + Offline ASR.
pub struct TurnAsrPipeline {
    mode: AsrMode,
    vad: Box<dyn AcousticVad + Send>,
    denoiser: Option<Box<dyn OnlineAudioDenoiser>>,
    denoiser_scope: DenoiserScope,
    streaming: Option<Box<dyn StreamingAsrSession>>,
    offline: Option<Arc<dyn OfflineAsrEngine>>,
    preroll: RingAudioBuffer,
    utterance_pcm: Vec<i16>,
    in_speech: bool,
    speech_ms: u32,
    silence_ms: u32,
    silence_ceiling_ms: u32,
    last_streaming_text: String,
    allow_short_backchannels: bool,
}

impl TurnAsrPipeline {
    pub fn from_parts(
        mode: AsrMode,
        vad: Box<dyn AcousticVad + Send>,
        streaming: Option<Box<dyn StreamingAsrSession>>,
        offline: Option<Arc<dyn OfflineAsrEngine>>,
    ) -> Self {
        Self {
            mode,
            vad,
            denoiser: None,
            denoiser_scope: DenoiserScope::Off,
            streaming,
            offline,
            preroll: RingAudioBuffer::with_duration_ms(INPUT_SAMPLE_RATE_HZ, 400),
            utterance_pcm: Vec::with_capacity(16_000 * 4),
            in_speech: false,
            speech_ms: 0,
            silence_ms: 0,
            silence_ceiling_ms: VAD_COMMIT_SILENCE_MS,
            last_streaming_text: String::new(),
            allow_short_backchannels: false,
        }
    }

    pub fn with_denoiser(
        mut self,
        denoiser: Option<Box<dyn OnlineAudioDenoiser>>,
        scope: DenoiserScope,
    ) -> Self {
        self.denoiser = denoiser;
        self.denoiser_scope = if self.denoiser.is_some() {
            scope
        } else {
            DenoiserScope::Off
        };
        self
    }

    pub fn denoiser_scope(&self) -> DenoiserScope {
        self.denoiser_scope
    }

    pub fn set_allow_short_backchannels(&mut self, allow: bool) {
        self.allow_short_backchannels = allow;
    }

    pub fn mode(&self) -> AsrMode {
        self.mode
    }

    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    /// Server-authoritative utterance activity flag for client UI state:
    /// becomes `true` once confirmed speech onset (`>= ONSET_CONFIRM_MS`) is reached,
    /// remains steadily `true` across mid-sentence pauses and neural-turn HOLD windows,
    /// and returns `false` only on utterance commit or short-noise discard.
    pub fn is_turn_active(&self) -> bool {
        self.in_speech && self.speech_ms >= ONSET_CONFIRM_MS
    }

    pub fn speech_ms(&self) -> u32 {
        self.speech_ms
    }

    pub fn silence_ms(&self) -> u32 {
        self.silence_ms
    }

    pub fn current_partial(&self) -> &str {
        &self.last_streaming_text
    }

    pub fn recent_pcm_16k(&self, max_samples: usize) -> &[i16] {
        if self.utterance_pcm.len() > max_samples {
            &self.utterance_pcm[self.utterance_pcm.len() - max_samples..]
        } else {
            &self.utterance_pcm
        }
    }

    pub fn set_silence_ceiling_ms(&mut self, ms: u32) {
        self.silence_ceiling_ms = ms.max(200);
    }

    pub fn reset(&mut self) {
        self.vad.reset();
        if let Some(ref mut d) = self.denoiser {
            d.reset();
        }
        if let Some(ref mut s) = self.streaming {
            s.reset();
        }
        self.preroll.clear();
        self.utterance_pcm.clear();
        self.in_speech = false;
        self.speech_ms = 0;
        self.silence_ms = 0;
        self.silence_ceiling_ms = VAD_COMMIT_SILENCE_MS;
        self.last_streaming_text.clear();
    }

    /// Processes one incoming 16kHz PCM frame.
    pub fn push_frame(&mut self, pcm_16k: &[i16], frame_ms: u32) -> PipelineFrameResult {
        if pcm_16k.is_empty() {
            return PipelineFrameResult::default();
        }

        let denoised_buf: Option<Vec<i16>> = if self.denoiser_scope != DenoiserScope::Off {
            self.denoiser.as_mut().map(|d| d.denoise_pcm_16k(pcm_16k))
        } else {
            None
        };
        let vad_pcm: &[i16] = match self.denoiser_scope {
            DenoiserScope::VadOnly | DenoiserScope::VadAndAsr => {
                denoised_buf.as_deref().unwrap_or(pcm_16k)
            }
            DenoiserScope::Off => pcm_16k,
        };
        let asr_pcm: &[i16] = match self.denoiser_scope {
            DenoiserScope::VadAndAsr => denoised_buf.as_deref().unwrap_or(pcm_16k),
            DenoiserScope::Off | DenoiserScope::VadOnly => pcm_16k,
        };

        let prob = self.vad.speech_probability(vad_pcm);
        let is_speech = prob >= 0.35;

        // 1. Always track speech segment + pre-roll PCM so dual-signal neural turn detector
        //    (Smart Turn v3.2) and SenseVoice refinement both have clean 16kHz audio.
        if is_speech {
            if !self.in_speech {
                self.in_speech = true;
                self.speech_ms = 0;
                self.silence_ms = 0;
                self.utterance_pcm.clear();
                self.preroll.read_into(&mut self.utterance_pcm);
            }
            self.speech_ms = self.speech_ms.saturating_add(frame_ms);
            self.silence_ms = 0;
            self.append_utterance_pcm(asr_pcm);
        } else if self.in_speech {
            self.silence_ms = self.silence_ms.saturating_add(frame_ms);
            self.append_utterance_pcm(asr_pcm);
        } else {
            self.preroll.push_frame(asr_pcm);
        }

        let mut out = PipelineFrameResult {
            is_speech,
            partial: None,
            final_utterance: None,
        };

        // 2. Feed streaming Zipformer (Dual & Zipformer modes).
        let mut streaming_final: Option<String> = None;
        if let Some(ref mut stream) = self.streaming {
            let step = stream.accept_pcm_16k(asr_pcm);
            if let Some(p) = step.partial {
                self.last_streaming_text = p.clone();
                out.partial = Some(p);
            }
            if let Some(f) = step.final_text {
                streaming_final = Some(f);
            }
        }

        // 3. Commit utterance:
        //    - In Dual mode, Silero VAD + Dual-Signal Neural Turn Detector exclusively owns
        //      utterance boundaries so streaming ASR micro-endpoints never prematurely chop
        //      short greetings or bypass SenseVoiceSmall refinement.
        //    - In pure Zipformer mode, streaming_final or VAD silence commits.
        let vad_committed = self.in_speech
            && self.speech_ms >= MIN_SPEECH_MS
            && self.silence_ms >= self.silence_ceiling_ms;

        if self.mode != AsrMode::Dual {
            if let Some(sf) = streaming_final {
                out.final_utterance = self.finalize_utterance(Some(sf));
                return out;
            }
        } else if let Some(sf) = streaming_final {
            if !sf.trim().is_empty() {
                self.last_streaming_text = sf.clone();
                out.partial = Some(sf);
            }
        }

        if vad_committed {
            let flushed = self.streaming.as_mut().and_then(|s| s.flush_final());
            out.final_utterance = self.finalize_utterance(flushed);
        } else if self.in_speech
            && self.speech_ms < MIN_SPEECH_MS
            && self.silence_ms >= SHORT_NOISE_DISCARD_MS
        {
            // Short transient noise (< MIN_SPEECH_MS) followed by silence: discard cleanly
            // so `in_speech` never gets stuck true.
            self.in_speech = false;
            self.speech_ms = 0;
            self.silence_ms = 0;
            self.silence_ceiling_ms = VAD_COMMIT_SILENCE_MS;
            self.utterance_pcm.clear();
            self.last_streaming_text.clear();
            if let Some(ref mut s) = self.streaming {
                s.reset();
            }
        }

        out
    }

    /// Commits the current utterance immediately (e.g. triggered by dual-signal neural turn detector).
    pub fn commit_now(&mut self) -> Option<FinalUtterance> {
        if !self.in_speech || self.speech_ms < MIN_SPEECH_MS {
            return None;
        }
        let flushed = self.streaming.as_mut().and_then(|s| s.flush_final());
        self.finalize_utterance(flushed)
    }

    /// Explicitly flushes any buffered speech (e.g. on client `speech_end`).
    pub fn flush(&mut self) -> Option<FinalUtterance> {
        if !self.in_speech && self.last_streaming_text.is_empty() && self.utterance_pcm.is_empty() {
            return None;
        }
        let flushed = self.streaming.as_mut().and_then(|s| s.flush_final());
        self.finalize_utterance(flushed)
    }

    fn append_utterance_pcm(&mut self, pcm: &[i16]) {
        if self.utterance_pcm.len() < MAX_UTTERANCE_SAMPLES_16K {
            let room = MAX_UTTERANCE_SAMPLES_16K - self.utterance_pcm.len();
            let take = room.min(pcm.len());
            self.utterance_pcm.extend_from_slice(&pcm[..take]);
        }
    }

    fn finalize_utterance(&mut self, streaming_text: Option<String>) -> Option<FinalUtterance> {
        let fallback_text = streaming_text
            .filter(|t| !t.trim().is_empty())
            .or_else(|| {
                let s = self.last_streaming_text.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            });

        let captured_speech_ms = self.speech_ms;
        self.vad.reset();
        self.in_speech = false;
        self.speech_ms = 0;
        self.silence_ms = 0;
        self.last_streaming_text.clear();
        self.preroll.clear();

        let streaming_engine_name = self
            .streaming
            .as_ref()
            .map(|s| s.engine_name())
            .unwrap_or("streaming-asr");
        let streaming_short = streaming_engine_name
            .strip_suffix("-streaming")
            .unwrap_or(streaming_engine_name);

        // Try offline SenseVoice refinement when configured (Dual or SenseVoice mode).
        let mut rejected_non_speech = false;
        let offline_hit = if let Some(ref offline) = self.offline {
            if self.utterance_pcm.len() >= 1600 {
                let sv_start = Instant::now();
                match offline.transcribe_pcm_16k(&self.utterance_pcm) {
                    Ok(OfflineAsrResult {
                        text,
                        lang,
                        emotion,
                        event,
                    }) => {
                        let sv_ms = sv_start.elapsed().as_millis() as u32;
                        if UtteranceFilter::is_non_speech_event(&event) {
                            rejected_non_speech = true;
                            None
                        } else if UtteranceFilter::is_valid_with_mode(
                            &text,
                            &event,
                            self.allow_short_backchannels,
                        ) {
                            let engine = match self.mode {
                                AsrMode::Dual => format!("dual({}+sensevoice)", streaming_short),
                                _ => offline.name().to_string(),
                            };
                            Some(FinalUtterance {
                                text: text.trim().to_string(),
                                lang,
                                emotion,
                                event,
                                engine,
                                speech_ms: captured_speech_ms,
                                sensevoice_ms: Some(sv_ms),
                            })
                        } else {
                            None
                        }
                    }
                    Err(err) => {
                        eprintln!("[voice-media] SenseVoice refinement error: {}", err);
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        // Preserve backing allocation across utterances (zero reallocation on next turn).
        self.utterance_pcm.clear();

        if rejected_non_speech {
            return None;
        }
        if offline_hit.is_some() {
            return offline_hit;
        }

        // Fallback to Streaming ASR result (always used in Zipformer/Paraformer mode,
        // and as zero-loss safety net in Dual mode).
        fallback_text
            .filter(|text| {
                UtteranceFilter::is_valid_with_mode(text, "", self.allow_short_backchannels)
            })
            .map(|text| FinalUtterance {
                text,
                lang: String::new(),
                emotion: String::new(),
                event: String::new(),
                engine: streaming_engine_name.to_string(),
                speech_ms: captured_speech_ms,
                sensevoice_ms: None,
            })
    }
}


#[cfg(test)]
mod tests;
