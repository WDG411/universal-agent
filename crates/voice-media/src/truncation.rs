//! Interrupted assistant reply truncation aligned to actual played audio.
//!
//! When a user barges in mid-utterance, committing the full LLM reply pollutes
//! conversation history with text the user never heard, while skipping commit
//! completely erases what the assistant actually said. This module computes the
//! audible portion by:
//! 1. Subtracting downstream WebRTC + jitter-buffer latency (~150ms).
//! 2. Using the exact `(effective_played / total_synthesized)` sample ratio when
//!    TTS completed synthesis, falling back to `effective_sec * 4.5 * speed`
//!    when TTS was cancelled mid-stream.
//! 3. Snapping the cut point to a nearby punctuation boundary and appending
//!    `…（被用户打断）`.

use crate::audio::OUTPUT_SAMPLE_RATE_HZ;

/// Estimated downstream audio latency already popped from `PlaybackBuffer` into
/// WebRTC C++ (60ms) + network/client jitter buffer (~90ms) that has not yet
/// reached the listener's ear at the instant of barge-in.
pub const PLAYOUT_PIPELINE_LATENCY_MS: u64 = 150;

/// Fallback Chinese speaking rate (characters per second at speed=1.0) used only
/// when TTS was cancelled before synthesis completed.
pub const DEFAULT_CHARS_PER_SEC: f64 = 4.5;

/// Suffix appended to truncated interrupted assistant messages persisted to DB.
pub const INTERRUPTED_SUFFIX: &str = "…（被用户打断）";

/// Input parameters for computing an interrupted assistant turn's audible text.
#[derive(Debug, Clone, Copy)]
pub struct TruncationInput<'a> {
    pub full_reply: &'a str,
    pub played_samples_24k: u64,
    pub total_synthesized_samples_24k: u64,
    pub tts_completed: bool,
    pub speed: f32,
    pub pipeline_latency_ms: u64,
}

impl<'a> TruncationInput<'a> {
    pub fn new(
        full_reply: &'a str,
        played_samples_24k: u64,
        total_synthesized_samples_24k: u64,
        tts_completed: bool,
        speed: f32,
    ) -> Self {
        Self {
            full_reply,
            played_samples_24k,
            total_synthesized_samples_24k,
            tts_completed,
            speed,
            pipeline_latency_ms: PLAYOUT_PIPELINE_LATENCY_MS,
        }
    }
}

/// Result of truncating an interrupted assistant reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TruncationOutcome {
    /// Listener heard effectively nothing (interrupted before audible playout);
    /// caller should skip committing an empty assistant message.
    Unheard,
    /// Listener heard a prefix of the reply; `text` already includes `INTERRUPTED_SUFFIX`.
    Truncated {
        text: String,
        effective_played_ms: u64,
        kept_chars: usize,
        total_chars: usize,
        method: &'static str,
    },
    /// Listener effectively heard the entire completed reply (>= 98%).
    Full {
        text: String,
        effective_played_ms: u64,
    },
}

#[inline]
fn is_align_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '。' | '！'
            | '？'
            | '；'
            | '，'
            | '、'
            | '：'
            | '.'
            | '!'
            | '?'
            | ';'
            | ','
            | ':'
            | '\n'
    )
}

#[inline]
fn is_weak_trailing_punctuation(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '，' | '、' | '：' | '；' | ',' | ':' | ';' | '…' | '-' | '—'
        )
}

fn align_to_punctuation(chars: &[char], target: usize, tts_completed: bool) -> usize {
    if target == 0 || target >= chars.len() {
        return target.min(chars.len());
    }
    let max_back = (target / 2).min(6);
    let max_fwd_limit = if tts_completed {
        chars.len().saturating_sub(1).saturating_sub(target)
    } else {
        chars.len().saturating_sub(target)
    };
    let max_fwd = max_fwd_limit.min(3);
    let max_dist = max_back.max(max_fwd);

    for dist in 0..=max_dist {
        if dist <= max_back {
            let pos = target - dist;
            if pos >= 2 && is_align_punctuation(chars[pos - 1]) {
                return pos;
            }
        }
        if dist > 0 && dist <= max_fwd {
            let pos = target + dist;
            if pos <= chars.len() && is_align_punctuation(chars[pos - 1]) {
                return pos;
            }
        }
    }
    target
}

/// Computes the audible prefix of an interrupted assistant reply.
pub fn truncate_interrupted_reply(input: &TruncationInput<'_>) -> TruncationOutcome {
    let trimmed = input.full_reply.trim();
    if trimmed.is_empty() {
        return TruncationOutcome::Unheard;
    }

    let latency_samples =
        (input.pipeline_latency_ms.saturating_mul(OUTPUT_SAMPLE_RATE_HZ as u64)) / 1000;
    let effective_samples = input.played_samples_24k.saturating_sub(latency_samples);
    if effective_samples == 0 {
        return TruncationOutcome::Unheard;
    }

    let effective_played_ms =
        (effective_samples.saturating_mul(1000)) / OUTPUT_SAMPLE_RATE_HZ as u64;
    let chars: Vec<char> = trimmed.chars().collect();
    let total_chars = chars.len();

    let (raw_chars, method) =
        if input.tts_completed && input.total_synthesized_samples_24k > 0 {
            let ratio = (effective_samples as f64 / input.total_synthesized_samples_24k as f64)
                .clamp(0.0, 1.0);
            if ratio >= 0.98 {
                return TruncationOutcome::Full {
                    text: trimmed.to_string(),
                    effective_played_ms,
                };
            }
            ((total_chars as f64 * ratio).round() as usize, "ratio")
        } else {
            let effective_sec = effective_samples as f64 / OUTPUT_SAMPLE_RATE_HZ as f64;
            let eff_speed = (input.speed as f64).clamp(0.5, 2.0);
            let est = (effective_sec * DEFAULT_CHARS_PER_SEC * eff_speed).round() as usize;
            (est, "rate_fallback")
        };

    if raw_chars == 0 {
        return TruncationOutcome::Unheard;
    }

    let clamped = raw_chars.min(total_chars);
    if input.tts_completed && clamped >= total_chars {
        return TruncationOutcome::Full {
            text: trimmed.to_string(),
            effective_played_ms,
        };
    }

    let aligned = align_to_punctuation(&chars, clamped, input.tts_completed);
    let raw_prefix: String = chars[..aligned].iter().collect();
    let cleaned_prefix = raw_prefix.trim_end_matches(is_weak_trailing_punctuation);
    let final_prefix = if cleaned_prefix.is_empty() {
        let fallback: String = chars[..clamped].iter().collect();
        fallback.trim().to_string()
    } else {
        cleaned_prefix.to_string()
    };

    if final_prefix.is_empty() {
        return TruncationOutcome::Unheard;
    }

    let kept_chars = final_prefix.chars().count();
    TruncationOutcome::Truncated {
        text: format!("{}{}", final_prefix, INTERRUPTED_SUFFIX),
        effective_played_ms,
        kept_chars,
        total_chars,
        method,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples_for_ms(ms: u64) -> u64 {
        (ms * OUTPUT_SAMPLE_RATE_HZ as u64) / 1000
    }

    #[test]
    fn unheard_when_played_below_or_equal_pipeline_latency() {
        let reply = "好的，今天北京天气晴朗，非常适合出门。";
        let out_zero = truncate_interrupted_reply(&TruncationInput::new(
            reply,
            0,
            samples_for_ms(4000),
            true,
            1.0,
        ));
        assert_eq!(out_zero, TruncationOutcome::Unheard);

        let out_150ms = truncate_interrupted_reply(&TruncationInput::new(
            reply,
            samples_for_ms(150),
            samples_for_ms(4000),
            true,
            1.0,
        ));
        assert_eq!(out_150ms, TruncationOutcome::Unheard);
    }

    #[test]
    fn ratio_truncation_aligns_to_punctuation_when_tts_completed() {
        let reply = "好的，今天北京天气晴朗，最高气温二十五度，非常适合出门散步。";
        // Total synthesized = 6000ms; played = 1950ms -> effective = 1800ms -> 30% of 30 chars = 9 chars
        // Nearest punctuation is '，' at char 12 -> trims comma -> "好的，今天北京天气晴朗…（被用户打断）"
        let out = truncate_interrupted_reply(&TruncationInput::new(
            reply,
            samples_for_ms(1950),
            samples_for_ms(6000),
            true,
            1.0,
        ));
        match out {
            TruncationOutcome::Truncated {
                text,
                effective_played_ms,
                method,
                ..
            } => {
                assert_eq!(method, "ratio");
                assert_eq!(effective_played_ms, 1800);
                assert_eq!(text, "好的，今天北京天气晴朗…（被用户打断）");
            }
            other => panic!("expected Truncated, got {:?}", other),
        }
    }

    #[test]
    fn rate_fallback_used_when_tts_cancelled_mid_stream() {
        let reply = "我来帮你查一下明天的航班时刻表，稍等一下马上告诉你结果";
        // TTS cancelled mid-stream; played 1150ms -> effective 1000ms -> ~4.5 chars at 1.0x -> 5 chars
        let out = truncate_interrupted_reply(&TruncationInput::new(
            reply,
            samples_for_ms(1150),
            samples_for_ms(2000),
            false,
            1.0,
        ));
        match out {
            TruncationOutcome::Truncated {
                text,
                effective_played_ms,
                kept_chars,
                method,
                ..
            } => {
                assert_eq!(method, "rate_fallback");
                assert_eq!(effective_played_ms, 1000);
                assert!(kept_chars >= 4 && kept_chars <= 6);
                assert!(text.ends_with(INTERRUPTED_SUFFIX));
            }
            other => panic!("expected Truncated, got {:?}", other),
        }
    }

    #[test]
    fn completed_reply_at_or_above_98_percent_returns_full() {
        let reply = "好的，已经帮你预约成功了。";
        let out = truncate_interrupted_reply(&TruncationInput::new(
            reply,
            samples_for_ms(3100),
            samples_for_ms(3000),
            true,
            1.0,
        ));
        assert_eq!(
            out,
            TruncationOutcome::Full {
                text: reply.to_string(),
                effective_played_ms: 2950,
            }
        );
    }
}
