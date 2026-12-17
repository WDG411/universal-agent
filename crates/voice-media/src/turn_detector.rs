//! Dual-signal neural turn detector HTTP client (`agent-turn-detector.service`)
//! and probability-to-silence-ceiling mapper.
//!
//! Queries the local CPU-only ONNX fusion service (Smart Turn v3.2 audio prosody +
//! LiveKit turn-detector v0.4.1-intl text semantics with prior assistant context)
//! with a strict 160ms timeout, seamlessly falling back to `HeuristicSemanticTurnDetector`
//! if unavailable.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::vad::{HeuristicSemanticTurnDetector, SemanticTurnDetector};

/// Maximum trailing audio sent to Smart Turn v3.2 (8 seconds @ 16kHz = 128,000 samples).
pub const MAX_TURN_AUDIO_SAMPLES_16K: usize = 16_000 * 8;

/// Result of a dual-signal end-of-turn prediction.
#[derive(Debug, Clone)]
pub struct TurnPrediction {
    pub probability: f32,
    pub complete: bool,
    pub audio_prob: Option<f32>,
    pub text_prob: Option<f32>,
    pub latency_ms: f32,
    pub mode: String,
    pub context_turns: u32,
}

/// Action derived from mapping a continuous EOT probability into a scenario-aware
/// silence wait ceiling (eliminating the coarse binary 520ms vs 1300ms cliff).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnSilenceDecision {
    /// High EOT confidence: commit the utterance immediately without further waiting.
    CommitNow,
    /// Hold the utterance with a dynamic silence ceiling (in ms) inversely proportional
    /// to end-of-turn confidence.
    HoldCeilingMs(u32),
}

/// Maps a fused end-of-turn probability `[0.0, 1.0]` to an immediate commit or
/// tiered silence wait ceiling, tuned separately for standard chat vs PSTN calls
/// (e.g., phone number / address dictation in PSTN needs longer low-prob hold windows).
pub fn map_turn_prob_to_silence_decision(
    probability: f32,
    is_pstn: bool,
) -> TurnSilenceDecision {
    let p = probability.clamp(0.0, 1.0);
    if is_pstn {
        if p >= 0.60 {
            TurnSilenceDecision::CommitNow
        } else if p >= 0.42 {
            TurnSilenceDecision::HoldCeilingMs(380)
        } else if p >= 0.25 {
            TurnSilenceDecision::HoldCeilingMs(620)
        } else if p >= 0.12 {
            TurnSilenceDecision::HoldCeilingMs(950)
        } else {
            TurnSilenceDecision::HoldCeilingMs(1400)
        }
    } else if p >= 0.65 {
        TurnSilenceDecision::CommitNow
    } else if p >= 0.45 {
        TurnSilenceDecision::HoldCeilingMs(420)
    } else if p >= 0.30 {
        TurnSilenceDecision::HoldCeilingMs(650)
    } else if p >= 0.15 {
        TurnSilenceDecision::HoldCeilingMs(950)
    } else {
        TurnSilenceDecision::HoldCeilingMs(1350)
    }
}

#[derive(Serialize)]
struct PredictRequest<'a> {
    transcript: &'a str,
    pcm16_b64: String,
    sample_rate: u32,
    silence_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_assistant_text: Option<&'a str>,
}

#[derive(Deserialize)]
struct PredictResponse {
    probability: f32,
    complete: bool,
    #[serde(default)]
    audio_prob: Option<f32>,
    #[serde(default)]
    text_prob: Option<f32>,
    #[serde(default)]
    latency_ms: f32,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    context_turns: u32,
}

#[derive(Clone)]
pub struct DualTurnDetectorClient {
    http: reqwest::Client,
    endpoint_url: Option<String>,
}

impl DualTurnDetectorClient {
    pub fn new(http: reqwest::Client, base_url: Option<String>) -> Self {
        let endpoint_url = base_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .map(|base| format!("{}/v1/turn-predict", base));
        Self { http, endpoint_url }
    }

    pub fn is_neural_configured(&self) -> bool {
        self.endpoint_url.is_some()
    }

    /// Predicts whether the user has finished their turn using both audio prosody and
    /// text semantics (without prior assistant context).
    pub async fn predict(
        &self,
        transcript: &str,
        pcm_16k: &[i16],
        silence_ms: u32,
    ) -> TurnPrediction {
        self.predict_with_context(transcript, pcm_16k, silence_ms, None)
            .await
    }

    /// Predicts end-of-turn probability while feeding the prior assistant turn text so
    /// LiveKit v0.4.1-intl can dynamically extend wait windows during structured answers
    /// (e.g., dictating a phone number, address, or confirmation code).
    pub async fn predict_with_context(
        &self,
        transcript: &str,
        pcm_16k: &[i16],
        silence_ms: u32,
        last_assistant_text: Option<&str>,
    ) -> TurnPrediction {
        let cleaned_ctx = last_assistant_text
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(ref url) = self.endpoint_url {
            let slice = if pcm_16k.len() > MAX_TURN_AUDIO_SAMPLES_16K {
                &pcm_16k[pcm_16k.len() - MAX_TURN_AUDIO_SAMPLES_16K..]
            } else {
                pcm_16k
            };
            let pcm16_b64 = encode_pcm16_base64(slice);
            let req = PredictRequest {
                transcript,
                pcm16_b64,
                sample_rate: 16_000,
                silence_ms,
                last_assistant_text: cleaned_ctx,
            };
            match self
                .http
                .post(url)
                .timeout(Duration::from_millis(160))
                .json(&req)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(parsed) = resp.json::<PredictResponse>().await {
                        return TurnPrediction {
                            probability: parsed.probability.clamp(0.0, 1.0),
                            complete: parsed.complete,
                            audio_prob: parsed.audio_prob,
                            text_prob: parsed.text_prob,
                            latency_ms: parsed.latency_ms,
                            mode: if parsed.mode.is_empty() {
                                "dual".to_string()
                            } else {
                                parsed.mode
                            },
                            context_turns: parsed.context_turns,
                        };
                    }
                }
                Ok(resp) => {
                    eprintln!(
                        "[voice-media] turn-detector HTTP {}, falling back to heuristic",
                        resp.status()
                    );
                }
                Err(err) => {
                    eprintln!(
                        "[voice-media] turn-detector unavailable ({}), falling back to heuristic",
                        err
                    );
                }
            }
        }

        let mut heuristic = HeuristicSemanticTurnDetector;
        let prob = heuristic.turn_complete_probability(transcript, silence_ms);
        TurnPrediction {
            probability: prob,
            complete: prob >= 0.72,
            audio_prob: None,
            text_prob: Some(prob),
            latency_ms: 0.0,
            mode: "heuristic_fallback".to_string(),
            context_turns: 0,
        }
    }
}

/// Compact zero-dependency base64 encoder for little-endian `i16` PCM slices.
pub fn encode_pcm16_base64(samples: &[i16]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if samples.is_empty() {
        return String::new();
    }
    let byte_len = samples.len() * 2;
    let mut bytes = Vec::with_capacity(byte_len);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let mut out = String::with_capacity(((byte_len + 2) / 3) * 4);
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_pcm16_base64_matches_standard_vectors() {
        // [0x6261 ("ab"), 0x6463 ("cd")] in LE -> b"abcd" -> "YWJjZA=="
        let samples = [i16::from_le_bytes([b'a', b'b']), i16::from_le_bytes([b'c', b'd'])];
        assert_eq!(encode_pcm16_base64(&samples), "YWJjZA==");
        assert_eq!(encode_pcm16_base64(&[]), "");
    }

    #[test]
    fn probability_mapping_is_monotonic_and_distinguishes_standard_vs_pstn() {
        // Standard chat tiers
        assert_eq!(
            map_turn_prob_to_silence_decision(0.70, false),
            TurnSilenceDecision::CommitNow
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.55, false),
            TurnSilenceDecision::HoldCeilingMs(420)
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.35, false),
            TurnSilenceDecision::HoldCeilingMs(650)
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.20, false),
            TurnSilenceDecision::HoldCeilingMs(950)
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.05, false),
            TurnSilenceDecision::HoldCeilingMs(1350)
        );

        // PSTN tiers: slightly snappier at 0.62, slightly longer hold for dictation (<0.12)
        assert_eq!(
            map_turn_prob_to_silence_decision(0.62, true),
            TurnSilenceDecision::CommitNow
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.50, true),
            TurnSilenceDecision::HoldCeilingMs(380)
        );
        assert_eq!(
            map_turn_prob_to_silence_decision(0.08, true),
            TurnSilenceDecision::HoldCeilingMs(1400)
        );
    }

    #[tokio::test]
    async fn client_without_endpoint_falls_back_to_heuristic() {
        let client = DualTurnDetectorClient::new(reqwest::Client::new(), None);
        let p_done = client
            .predict_with_context("你觉得有什么好聊的呢", &[], 220, Some("今天想聊点什么？"))
            .await;
        assert!(p_done.complete);
        assert_eq!(p_done.mode, "heuristic_fallback");

        let p_hold = client.predict("我觉得这个方案其实", &[], 220).await;
        assert!(!p_hold.complete);
    }
}
