//! Acoustic VAD (Silero VAD) and <20ms Semantic Turn Detector abstractions.
//!
//! Decoupled via pure Rust traits so G15 production builds bind real ONNX Runtime FFI
//! implementations with zero changes to the ASR pipeline or turn detector.

use crate::audio::compute_rms;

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

/// Built-in RMS energy-based `AcousticVad` reference implementation for offline tests and fallback.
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

/// Built-in lightweight heuristic `SemanticTurnDetector` for offline tests and fallback.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_vad_distinguishes_silence_from_speech() {
        let mut vad = EnergyAcousticVad::default();
        assert_eq!(vad.speech_probability(&vec![0i16; 320]), 0.0);
        assert!(vad.speech_probability(&vec![8_000i16; 320]) >= 0.9);
    }

    #[test]
    fn heuristic_semantic_detector_distinguishes_terminal_and_hesitation() {
        let mut det = HeuristicSemanticTurnDetector;
        assert!(det.turn_complete_probability("今天天气怎么样？", 180) > 0.8);
        assert!(det.turn_complete_probability("我觉得其实", 200) < 0.4);
        assert!(det.turn_complete_probability("你好", 220) > 0.8);
    }
}
