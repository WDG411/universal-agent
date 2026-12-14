//! Acoustic VAD (Silero VAD) and <20ms Semantic Turn Detector abstractions + `TurnBoundaryTracker`.
//!
//! Decoupled via pure Rust traits so G15 production builds can bind real ONNX Runtime FFI
//! implementations with zero changes to the turn boundary tracker or session orchestrator.

use crate::audio::{
    compute_rms, RingAudioBuffer, DEFAULT_PREROLL_MS, INPUT_SAMPLE_RATE_HZ,
};

/// Acoustic Voice Activity Detection trait (e.g., Silero VAD v5 via ONNX Runtime).
pub trait AcousticVad {
    /// Evaluates a 16kHz mono PCM frame (typically 20ms = 320 samples) and returns
    /// speech probability in `[0.0, 1.0]`.
    fn speech_probability(&mut self, pcm_16k: &[i16]) -> f32;

    /// Resets any recurrent hidden state (e.g., Silero LSTM/GRU state) after a turn commits.
    fn reset(&mut self) {}
}

/// Low-latency (<20ms) semantic end-of-turn classifier trait (e.g., LiveKit / custom ONNX turn model).
pub trait SemanticTurnDetector {
    /// Estimates the probability in `[0.0, 1.0]` that the user has finished their turn
    /// given the accumulated partial transcript and current trailing silence duration.
    fn turn_complete_probability(&mut self, partial_transcript: &str, silence_ms: u32) -> f32;
}

/// Built-in RMS energy-based `AcousticVad` reference implementation for offline tests and self-check.
#[derive(Debug, Clone, Copy)]
pub struct EnergyAcousticVad {
    /// RMS level at which speech probability reaches `1.0`.
    pub full_scale_rms: f32,
    /// Noise floor RMS below which probability is `0.0`.
    pub noise_floor_rms: f32,
}

impl Default for EnergyAcousticVad {
    fn default() -> Self {
        Self {
            full_scale_rms: 0.08,
            noise_floor_rms: 0.015,
        }
    }
}

impl AcousticVad for EnergyAcousticVad {
    fn speech_probability(&mut self, pcm_16k: &[i16]) -> f32 {
        let rms = compute_rms(pcm_16k);
        if rms <= self.noise_floor_rms {
            return 0.0;
        }
        let span = (self.full_scale_rms - self.noise_floor_rms).max(1e-4);
        ((rms - self.noise_floor_rms) / span).clamp(0.0, 1.0)
    }
}

/// Built-in lightweight heuristic `SemanticTurnDetector` for offline tests and self-check.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeuristicSemanticTurnDetector;

impl SemanticTurnDetector for HeuristicSemanticTurnDetector {
    fn turn_complete_probability(&mut self, partial_transcript: &str, silence_ms: u32) -> f32 {
        let trimmed = partial_transcript.trim();
        if trimmed.is_empty() {
            return 0.0;
        }

        // Explicit sentence-ending punctuation indicates high semantic completeness.
        let ends_with_terminal = trimmed.ends_with('。')
            || trimmed.ends_with('？')
            || trimmed.ends_with('！')
            || trimmed.ends_with('.')
            || trimmed.ends_with('?')
            || trimmed.ends_with('!');
        if ends_with_terminal {
            return 0.92;
        }

        // Common mid-thought continuation cues (Chinese & English) keep probability low.
        let hesitation_suffixes = [
            "...", "…", "，", ",", "、", "其实", "但是", "不过", "然后", "就是", "因为", "所以",
            "and", "but", "so", "because", "um", "uh",
        ];
        let lower = trimmed.to_lowercase();
        for suffix in &hesitation_suffixes {
            if lower.ends_with(suffix) {
                return 0.25;
            }
        }

        // Chinese natural sentence-final particles and short greetings allow early commit
        // even when streaming ASR emits unpunctuated partials.
        let natural_endings = [
            "吗", "呢", "啊", "吧", "呀", "啦", "哦", "嗯", "嘛", "么", "你好", "您好", "哈喽",
            "在吗", "hi", "hello", "hey",
        ];
        if silence_ms >= 220 {
            for ending in &natural_endings {
                if lower.ends_with(ending) {
                    return 0.84;
                }
            }
        }

        // Neutral utterance gradually rises with silence duration (tightened for responsiveness).
        if silence_ms >= 380 {
            0.78
        } else if silence_ms >= 220 {
            0.58
        } else {
            0.35
        }
    }
}

/// Configuration for `TurnBoundaryTracker`.
#[derive(Debug, Clone, Copy)]
pub struct TurnBoundaryConfig {
    pub sample_rate_hz: u32,
    pub preroll_ms: u32,
    pub speech_prob_threshold: f32,
    pub short_silence_ms: u32,
    pub hard_silence_ms: u32,
    pub semantic_complete_threshold: f32,
    pub max_utterance_ms: u32,
}

impl Default for TurnBoundaryConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: INPUT_SAMPLE_RATE_HZ,
            preroll_ms: DEFAULT_PREROLL_MS,
            speech_prob_threshold: 0.50,
            short_silence_ms: 180,
            hard_silence_ms: 750,
            semantic_complete_threshold: 0.72,
            max_utterance_ms: 30_000,
        }
    }
}

/// Output emitted by `TurnBoundaryTracker` on each incoming 16kHz PCM frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnBoundaryEvent {
    Silence,
    Speaking,
    TurnCommitted(Vec<i16>),
}

/// Combines 280ms pre-roll buffering, acoustic VAD, 180ms short-silence + semantic turn probability,
/// and a 750ms hard silence ceiling into clean `Speaking` / `Silence` / `TurnCommitted` events.
pub struct TurnBoundaryTracker<V: AcousticVad, S: SemanticTurnDetector> {
    cfg: TurnBoundaryConfig,
    vad: V,
    semantic: S,
    preroll: RingAudioBuffer,
    utterance_pcm: Vec<i16>,
    in_speech: bool,
    silence_ms: u32,
    utterance_ms: u32,
    last_speech_prob: f32,
    last_turn_complete_prob: f32,
    last_amplitude: f32,
}

impl<V: AcousticVad, S: SemanticTurnDetector> TurnBoundaryTracker<V, S> {
    pub fn new(cfg: TurnBoundaryConfig, vad: V, semantic: S) -> Self {
        let preroll = RingAudioBuffer::with_duration_ms(cfg.sample_rate_hz, cfg.preroll_ms);
        Self {
            cfg,
            vad,
            semantic,
            preroll,
            utterance_pcm: Vec::new(),
            in_speech: false,
            silence_ms: 0,
            utterance_ms: 0,
            last_speech_prob: 0.0,
            last_turn_complete_prob: 0.0,
            last_amplitude: 0.0,
        }
    }

    #[inline]
    pub fn config(&self) -> TurnBoundaryConfig {
        self.cfg
    }

    #[inline]
    pub fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    #[inline]
    pub fn silence_ms(&self) -> u32 {
        self.silence_ms
    }

    #[inline]
    pub fn last_speech_prob(&self) -> f32 {
        self.last_speech_prob
    }

    #[inline]
    pub fn last_turn_complete_prob(&self) -> f32 {
        self.last_turn_complete_prob
    }

    #[inline]
    pub fn last_amplitude(&self) -> f32 {
        self.last_amplitude
    }

    /// Resets the active utterance and pre-roll buffer (e.g., on session reset).
    pub fn reset(&mut self) {
        self.in_speech = false;
        self.silence_ms = 0;
        self.utterance_ms = 0;
        self.last_speech_prob = 0.0;
        self.last_turn_complete_prob = 0.0;
        self.last_amplitude = 0.0;
        self.utterance_pcm.clear();
        self.preroll.clear();
        self.vad.reset();
    }

    /// Processes one 16kHz mono PCM frame (typically 20ms = 320 samples).
    pub fn process_frame(
        &mut self,
        pcm_16k: &[i16],
        frame_ms: u32,
        partial_transcript: &str,
    ) -> TurnBoundaryEvent {
        self.last_amplitude = compute_rms(pcm_16k);
        self.last_speech_prob = self.vad.speech_probability(pcm_16k).clamp(0.0, 1.0);
        let speech_detected = self.last_speech_prob >= self.cfg.speech_prob_threshold;

        if !self.in_speech {
            if speech_detected {
                self.in_speech = true;
                self.silence_ms = 0;
                self.utterance_ms = frame_ms;
                self.last_turn_complete_prob = 0.0;
                self.utterance_pcm.clear();
                self.preroll.read_into(&mut self.utterance_pcm);
                self.preroll.clear();
                self.utterance_pcm.extend_from_slice(pcm_16k);
                return TurnBoundaryEvent::Speaking;
            } else {
                self.preroll.push_frame(pcm_16k);
                self.last_turn_complete_prob = 0.0;
                return TurnBoundaryEvent::Silence;
            }
        }

        // Currently in speech.
        self.utterance_pcm.extend_from_slice(pcm_16k);
        self.utterance_ms = self.utterance_ms.saturating_add(frame_ms);

        if speech_detected {
            self.silence_ms = 0;
            self.last_turn_complete_prob = 0.0;
            if self.utterance_ms >= self.cfg.max_utterance_ms {
                return self.commit_utterance();
            }
            return TurnBoundaryEvent::Speaking;
        }

        // Trailing silence inside an active utterance.
        self.silence_ms = self.silence_ms.saturating_add(frame_ms);
        let prob = self
            .semantic
            .turn_complete_probability(partial_transcript, self.silence_ms)
            .clamp(0.0, 1.0);
        self.last_turn_complete_prob = prob;

        let commit_by_hard_timeout = self.silence_ms >= self.cfg.hard_silence_ms;
        let commit_by_semantic = self.silence_ms >= self.cfg.short_silence_ms
            && prob >= self.cfg.semantic_complete_threshold;
        let commit_by_cap = self.utterance_ms >= self.cfg.max_utterance_ms;

        if commit_by_hard_timeout || commit_by_semantic || commit_by_cap {
            self.commit_utterance()
        } else {
            TurnBoundaryEvent::Speaking
        }
    }

    fn commit_utterance(&mut self) -> TurnBoundaryEvent {
        self.in_speech = false;
        self.silence_ms = 0;
        self.utterance_ms = 0;
        self.vad.reset();
        let committed = std::mem::take(&mut self.utterance_pcm);
        TurnBoundaryEvent::TurnCommitted(committed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedSemantic(f32);
    impl SemanticTurnDetector for FixedSemantic {
        fn turn_complete_probability(&mut self, _partial: &str, _silence_ms: u32) -> f32 {
            self.0
        }
    }

    #[test]
    fn tracker_prepends_280ms_preroll_and_commits_fast_at_180ms_when_semantically_complete() {
        let mut tracker = TurnBoundaryTracker::new(
            TurnBoundaryConfig::default(),
            EnergyAcousticVad::default(),
            FixedSemantic(0.88),
        );

        // Feed 300ms (15 x 20ms) of tagged quiet pre-roll frames.
        for i in 0..15 {
            let quiet = vec![(i + 1) as i16; 320]; // tiny non-zero tag below noise floor
            assert_eq!(
                tracker.process_frame(&quiet, 20, ""),
                TurnBoundaryEvent::Silence
            );
        }

        // Feed 60ms (3 x 20ms) of speech.
        let speech = vec![10_000i16; 320];
        for _ in 0..3 {
            assert_eq!(
                tracker.process_frame(&speech, 20, "你好。"),
                TurnBoundaryEvent::Speaking
            );
        }

        // Feed 160ms (8 x 20ms) of silence -> still Speaking (< 180ms).
        let silence = vec![0i16; 320];
        for _ in 0..8 {
            assert_eq!(
                tracker.process_frame(&silence, 20, "你好。"),
                TurnBoundaryEvent::Speaking
            );
        }

        // 9th silence frame hits 180ms with semantic prob 0.88 >= 0.72 -> TurnCommitted!
        let committed = match tracker.process_frame(&silence, 20, "你好。") {
            TurnBoundaryEvent::TurnCommitted(pcm) => pcm,
            other => panic!("expected TurnCommitted, got {:?}", other),
        };

        // Total samples = 280ms pre-roll (4480) + 60ms speech (960) + 180ms silence (2880) = 8320
        assert_eq!(committed.len(), 4_480 + 960 + 2_880);
        // Oldest pre-roll frame should be frame index 1 (value 2), since frame 0 was evicted by 15th frame
        assert_eq!(committed[0], 2);
        assert_eq!(committed[4_479], 15);
        assert_eq!(committed[4_480], 10_000);
    }

    #[test]
    fn tracker_waits_for_750ms_hard_ceiling_when_semantically_incomplete() {
        let mut tracker = TurnBoundaryTracker::new(
            TurnBoundaryConfig::default(),
            EnergyAcousticVad::default(),
            FixedSemantic(0.25),
        );

        let speech = vec![12_000i16; 320];
        assert_eq!(
            tracker.process_frame(&speech, 20, "我觉得其实"),
            TurnBoundaryEvent::Speaking
        );

        let silence = vec![0i16; 320];
        // 37 frames = 740ms silence -> must still wait
        for _ in 0..37 {
            assert_eq!(
                tracker.process_frame(&silence, 20, "我觉得其实"),
                TurnBoundaryEvent::Speaking
            );
        }
        assert_eq!(tracker.silence_ms(), 740);

        // 38th frame = 760ms >= 750ms -> hard ceiling commits
        match tracker.process_frame(&silence, 20, "我觉得其实") {
            TurnBoundaryEvent::TurnCommitted(pcm) => {
                assert_eq!(pcm.len(), 320 * 39);
            }
            other => panic!("expected TurnCommitted at hard ceiling, got {:?}", other),
        }
    }

    #[test]
    fn heuristic_semantic_detector_distinguishes_terminal_vs_hesitation() {
        let mut det = HeuristicSemanticTurnDetector;
        assert!(det.turn_complete_probability("今天天气真不错。", 180) >= 0.72);
        assert!(det.turn_complete_probability("我觉得这个方案其实", 220) < 0.72);
        assert!(det.turn_complete_probability("Let me think, um", 220) < 0.72);
    }
}
