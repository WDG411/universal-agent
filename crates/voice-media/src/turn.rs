//! Two-stage barge-in state machine (`Idle` -> `Speaking` -> `SoftPaused` -> `HardCancel`/`Speaking`)
//! with Chinese backchannel protection.
//!
//! Design invariants:
//! - Suspected user speech while assistant is speaking triggers an immediate local `SoftPause`
//!   (30ms fade-out, zero popping) instead of prematurely cancelling generation.
//! - `start_speaking()` ONLY transitions `Idle -> Speaking` and NEVER overwrites `SoftPaused`,
//!   preventing 50Hz `SoftPause` floods and cough-resume deadlocks.
//! - While `partial` text is empty, waits `hard_cancel_confirm_ms` (default 220ms, giving
//!   streaming Paraformer enough headroom to emit its first token).
//! - When `partial` matches a Chinese/English backchannel ("嗯/好的/明白/对/是的"...), relaxes
//!   confirmation to `backchannel_confirm_ms` (default 550ms) and resumes smoothly once speech ends.
//! - Any non-backchannel real speech token ("等等/不对/好的但是...") escalates immediately to `HardCancel`.
//! - Final utterance swallowing (`should_swallow_backchannel_final`) ONLY applies when playback
//!   is still active (`Speaking` or `SoftPaused`), so idle PSTN answers like "好的/嗯" are never dropped.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Idle,
    Speaking,
    SoftPaused { elapsed_ms: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BargeInAction {
    None,
    SoftPause { fade_out_ms: u32 },
    HardCancel,
    ResumePlayback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartialKind {
    Empty,
    Backchannel,
    RealSpeech,
}

/// Strips whitespace and conversational punctuation for backchannel matching.
pub fn normalize_backchannel_text(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

/// Returns `true` when `text` is a pure short conversational backchannel / acknowledgement
/// (e.g. "嗯", "嗯嗯", "哦", "好", "好的", "对", "是的", "行", "明白", "了解", "收到")
/// that should NOT hard-cancel an actively speaking assistant.
pub fn is_backchannel_text(text: &str) -> bool {
    let norm = normalize_backchannel_text(text);
    if norm.is_empty() {
        return false;
    }
    if matches!(
        norm.as_str(),
        "嗯" | "嗯嗯"
            | "嗯嗯嗯"
            | "嗯哼"
            | "嗯啊"
            | "哦"
            | "哦哦"
            | "噢"
            | "噢噢"
            | "啊"
            | "啊啊"
            | "呃"
            | "额"
            | "唔"
            | "好"
            | "好好"
            | "好的"
            | "好哒"
            | "好滴"
            | "好嘞"
            | "好吧"
            | "对"
            | "对对"
            | "对的"
            | "对呀"
            | "对哦"
            | "是"
            | "是的"
            | "是啊"
            | "是呀"
            | "是哦"
            | "行"
            | "行行"
            | "行的"
            | "可以"
            | "可以的"
            | "明白"
            | "明白了"
            | "知道"
            | "知道了"
            | "了解"
            | "了解了"
            | "收到"
            | "懂"
            | "懂了"
            | "没问题"
            | "没错"
            | "确实"
            | "挺好的"
            | "这样啊"
            | "原来如此"
            | "有道理"
            | "ok"
            | "okay"
            | "yeah"
            | "yes"
            | "uhhuh"
            | "mhm"
            | "right"
            | "sure"
    ) {
        return true;
    }

    // Handle elongated repeated single-character Chinese fillers like "嗯嗯嗯嗯" or "好好好好".
    let mut chars = norm.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if matches!(first, '嗯' | '哦' | '噢' | '啊' | '呃' | '额' | '好' | '对' | '行')
        && chars.all(|c| c == first)
        && norm.chars().count() <= 6
    {
        return true;
    }
    false
}

/// Decides whether a finalized ASR utterance should be swallowed instead of cancelling
/// the active assistant turn and triggering a new LLM round.
///
/// Strictly requires `playback_active == true` (assistant is currently speaking or soft-paused)
/// so idle-state / PSTN answers like "好的" or "嗯" are NEVER swallowed.
#[inline]
pub fn should_swallow_backchannel_final(text: &str, playback_active: bool) -> bool {
    playback_active && is_backchannel_text(text)
}

#[inline]
fn classify_partial(partial_text: Option<&str>) -> PartialKind {
    let Some(raw) = partial_text.map(str::trim).filter(|s| !s.is_empty()) else {
        return PartialKind::Empty;
    };
    if is_backchannel_text(raw) {
        PartialKind::Backchannel
    } else {
        PartialKind::RealSpeech
    }
}

/// Minimum uplink RMS required during assistant playback before VAD can trigger barge-in.
/// Filters speaker bleed / residual AEC echo (typically rms 0.003-0.015) from self-cancelling.
pub const DEFAULT_ECHO_RMS_FLOOR: f32 = 0.025;
/// Lower playback echo floor for PSTN telephony (hardware handset AEC + lower far-end level).
pub const DEFAULT_PSTN_ECHO_RMS_FLOOR: f32 = 0.010;
/// High-energy uplink RMS threshold allowing fallback hard-cancel even if streaming ASR has
/// not yet emitted a partial token (e.g. short single-word/English interruptions).
pub const DEFAULT_HIGH_ENERGY_BARGE_IN_RMS: f32 = 0.045;
/// High-energy fallback threshold calibrated for PSTN telephony uplink levels.
pub const DEFAULT_PSTN_HIGH_ENERGY_BARGE_IN_RMS: f32 = 0.025;
/// Confirmation window (ms) for fallback empty-partial hard-cancel under high energy.
pub const DEFAULT_HIGH_ENERGY_CONFIRM_MS: u32 = 450;
/// Grace period (ms) inside `SoftPaused` for brief syllable/consonant energy dips before resuming.
pub const DEFAULT_SOFT_PAUSE_DIP_GRACE_MS: u32 = 80;
/// Minimum cumulative high-energy speech duration (ms) within the SoftPaused window required
/// before an empty-partial fallback hard-cancel is permitted.
const MIN_HIGH_ENERGY_SPEECH_MS: u32 = 160;

#[derive(Debug, Clone, Copy)]
pub struct TurnConfig {
    pub soft_pause_fade_ms: u32,
    /// Confirmation window when VAD detects speech but streaming ASR has not emitted a partial yet.
    /// Default 220ms accommodates streaming Paraformer's 160-240ms first-token latency while
    /// SoftPause already mutes playout within 30ms.
    pub hard_cancel_confirm_ms: u32,
    /// Extended confirmation window while streaming ASR partial stays within the backchannel whitelist.
    pub backchannel_confirm_ms: u32,
    /// Minimum RMS required during active playback to consider VAD onset as potential barge-in.
    pub echo_rms_floor: f32,
    /// High-energy RMS threshold allowing empty-partial fallback hard-cancel after `high_energy_confirm_ms`.
    pub high_energy_barge_in_rms: f32,
    /// Confirmation duration (ms) for tiered RMS empty-partial evaluation during playback.
    pub high_energy_confirm_ms: u32,
    /// Brief silence/energy-dip tolerance (ms) inside `SoftPaused` to avoid resetting mid-word.
    pub soft_pause_dip_grace_ms: u32,
    pub short_silence_ms: u32,
    pub hard_silence_ms: u32,
    pub semantic_complete_threshold: f32,
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self {
            soft_pause_fade_ms: 30,
            hard_cancel_confirm_ms: 220,
            backchannel_confirm_ms: 550,
            echo_rms_floor: DEFAULT_ECHO_RMS_FLOOR,
            high_energy_barge_in_rms: DEFAULT_HIGH_ENERGY_BARGE_IN_RMS,
            high_energy_confirm_ms: DEFAULT_HIGH_ENERGY_CONFIRM_MS,
            soft_pause_dip_grace_ms: DEFAULT_SOFT_PAUSE_DIP_GRACE_MS,
            short_silence_ms: 180,
            hard_silence_ms: 750,
            semantic_complete_threshold: 0.72,
        }
    }
}

impl TurnConfig {
    /// Returns a barge-in config tuned for PSTN telephony (lower far-end RMS, handset AEC).
    pub fn for_pstn() -> Self {
        Self {
            echo_rms_floor: DEFAULT_PSTN_ECHO_RMS_FLOOR,
            high_energy_barge_in_rms: DEFAULT_PSTN_HIGH_ENERGY_BARGE_IN_RMS,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct BargeInController {
    cfg: TurnConfig,
    state: PlaybackState,
    soft_pause_high_energy_ms: u32,
    soft_pause_dip_ms: u32,
    soft_pause_count: u32,
    hard_cancel_count: u32,
    resume_count: u32,
}

impl BargeInController {
    pub fn new(cfg: TurnConfig) -> Self {
        Self {
            cfg,
            state: PlaybackState::Idle,
            soft_pause_high_energy_ms: 0,
            soft_pause_dip_ms: 0,
            soft_pause_count: 0,
            hard_cancel_count: 0,
            resume_count: 0,
        }
    }

    #[inline]
    pub fn config(&self) -> TurnConfig {
        self.cfg
    }

    #[inline]
    pub fn state(&self) -> PlaybackState {
        self.state
    }

    #[inline]
    pub fn is_playback_active(&self) -> bool {
        !matches!(self.state, PlaybackState::Idle)
    }

    #[inline]
    pub fn soft_pause_count(&self) -> u32 {
        self.soft_pause_count
    }

    #[inline]
    pub fn hard_cancel_count(&self) -> u32 {
        self.hard_cancel_count
    }

    #[inline]
    pub fn resume_count(&self) -> u32 {
        self.resume_count
    }

    /// Transitions `Idle -> Speaking`. Never overwrites `SoftPaused` back to `Speaking`.
    pub fn start_speaking(&mut self) {
        if matches!(self.state, PlaybackState::Idle) {
            self.state = PlaybackState::Speaking;
        }
    }

    pub fn finish_speaking(&mut self) {
        self.state = PlaybackState::Idle;
        self.soft_pause_high_energy_ms = 0;
        self.soft_pause_dip_ms = 0;
    }

    /// Transitions `SoftPaused -> Speaking` when a swallowed backchannel final forces resume.
    pub fn force_resume(&mut self) -> bool {
        if matches!(self.state, PlaybackState::SoftPaused { .. }) {
            self.state = PlaybackState::Speaking;
            self.soft_pause_high_energy_ms = 0;
            self.soft_pause_dip_ms = 0;
            self.resume_count = self.resume_count.saturating_add(1);
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) {
        self.state = PlaybackState::Idle;
        self.soft_pause_high_energy_ms = 0;
        self.soft_pause_dip_ms = 0;
        self.soft_pause_count = 0;
        self.hard_cancel_count = 0;
        self.resume_count = 0;
    }

    /// Processes a 20ms frame with tiered RMS echo-gating during active assistant playback:
    /// - `rms < echo_rms_floor` (default 0.025, PSTN 0.010): ignored as speaker bleed/echo while Speaking.
    /// - Inside `SoftPaused`: applies hysteresis (`sustain_rms = echo_rms_floor * 0.5`) plus a brief
    ///   `soft_pause_dip_grace_ms` (80ms) window so natural 20-60ms syllable/consonant dips never
    ///   prematurely reset an active interruption before streaming ASR emits its first token.
    /// - `echo_rms_floor <= rms < high_energy_barge_in_rms`: requires a non-backchannel streaming
    ///   ASR `partial` to `HardCancel`; resumes playback if no real speech appears within `high_energy_confirm_ms`.
    /// - `rms >= high_energy_barge_in_rms`: escalates immediately on real speech `partial`, or falls
    ///   back to `HardCancel` after `high_energy_confirm_ms` once sustained high-energy speech is observed.
    pub fn on_frame_with_rms(
        &mut self,
        frame_ms: u32,
        speech_detected: bool,
        rms: f32,
        partial_text: Option<&str>,
    ) -> BargeInAction {
        let partial_kind = classify_partial(partial_text);
        let above_echo_floor = rms.is_finite() && rms >= self.cfg.echo_rms_floor;
        let sustain_floor = self.cfg.echo_rms_floor * 0.5;
        let above_sustain_floor = rms.is_finite() && rms >= sustain_floor;
        let is_high_energy = rms.is_finite() && rms >= self.cfg.high_energy_barge_in_rms;

        match self.state {
            PlaybackState::Idle => BargeInAction::None,
            PlaybackState::Speaking => {
                if !above_echo_floor {
                    return BargeInAction::None;
                }
                if matches!(partial_kind, PartialKind::RealSpeech) {
                    self.state = PlaybackState::Idle;
                    self.soft_pause_high_energy_ms = 0;
                    self.soft_pause_dip_ms = 0;
                    self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                    return BargeInAction::HardCancel;
                }
                if speech_detected {
                    self.state = PlaybackState::SoftPaused {
                        elapsed_ms: frame_ms,
                    };
                    self.soft_pause_high_energy_ms = if is_high_energy { frame_ms } else { 0 };
                    self.soft_pause_dip_ms = 0;
                    self.soft_pause_count = self.soft_pause_count.saturating_add(1);
                    return BargeInAction::SoftPause {
                        fade_out_ms: self.cfg.soft_pause_fade_ms,
                    };
                }
                BargeInAction::None
            }
            PlaybackState::SoftPaused { elapsed_ms } => {
                if matches!(partial_kind, PartialKind::RealSpeech) {
                    self.state = PlaybackState::Idle;
                    self.soft_pause_high_energy_ms = 0;
                    self.soft_pause_dip_ms = 0;
                    self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                    return BargeInAction::HardCancel;
                }
                if !speech_detected || !above_sustain_floor {
                    self.soft_pause_dip_ms = self.soft_pause_dip_ms.saturating_add(frame_ms);
                    if self.soft_pause_dip_ms >= self.cfg.soft_pause_dip_grace_ms {
                        self.state = PlaybackState::Speaking;
                        self.soft_pause_high_energy_ms = 0;
                        self.soft_pause_dip_ms = 0;
                        self.resume_count = self.resume_count.saturating_add(1);
                        return BargeInAction::ResumePlayback;
                    }
                } else {
                    self.soft_pause_dip_ms = 0;
                }
                let next_elapsed = elapsed_ms.saturating_add(frame_ms);
                if speech_detected && is_high_energy {
                    self.soft_pause_high_energy_ms =
                        self.soft_pause_high_energy_ms.saturating_add(frame_ms);
                }
                match partial_kind {
                    PartialKind::Backchannel => {
                        if next_elapsed >= self.cfg.backchannel_confirm_ms {
                            self.state = PlaybackState::Idle;
                            self.soft_pause_high_energy_ms = 0;
                            self.soft_pause_dip_ms = 0;
                            self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                            return BargeInAction::HardCancel;
                        }
                    }
                    PartialKind::Empty => {
                        if next_elapsed >= self.cfg.high_energy_confirm_ms {
                            if self.soft_pause_high_energy_ms >= MIN_HIGH_ENERGY_SPEECH_MS {
                                self.state = PlaybackState::Idle;
                                self.soft_pause_high_energy_ms = 0;
                                self.soft_pause_dip_ms = 0;
                                self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                                return BargeInAction::HardCancel;
                            }
                            self.state = PlaybackState::Speaking;
                            self.soft_pause_high_energy_ms = 0;
                            self.soft_pause_dip_ms = 0;
                            self.resume_count = self.resume_count.saturating_add(1);
                            return BargeInAction::ResumePlayback;
                        }
                    }
                    PartialKind::RealSpeech => unreachable!(),
                }
                self.state = PlaybackState::SoftPaused {
                    elapsed_ms: next_elapsed,
                };
                BargeInAction::None
            }
        }
    }

    /// Processes a 20ms audio frame VAD decision and optional streaming ASR partial transcript.
    pub fn on_frame_with_partial(
        &mut self,
        frame_ms: u32,
        speech_detected: bool,
        partial_text: Option<&str>,
    ) -> BargeInAction {
        let partial_kind = classify_partial(partial_text);

        match self.state {
            PlaybackState::Idle => BargeInAction::None,
            PlaybackState::Speaking => {
                if matches!(partial_kind, PartialKind::RealSpeech) {
                    self.state = PlaybackState::Idle;
                    self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                    return BargeInAction::HardCancel;
                }
                if speech_detected {
                    let threshold = match partial_kind {
                        PartialKind::Backchannel => self.cfg.backchannel_confirm_ms,
                        _ => self.cfg.hard_cancel_confirm_ms,
                    };
                    if frame_ms >= threshold {
                        self.state = PlaybackState::Idle;
                        self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                        return BargeInAction::HardCancel;
                    }
                    self.state = PlaybackState::SoftPaused {
                        elapsed_ms: frame_ms,
                    };
                    self.soft_pause_count = self.soft_pause_count.saturating_add(1);
                    return BargeInAction::SoftPause {
                        fade_out_ms: self.cfg.soft_pause_fade_ms,
                    };
                }
                BargeInAction::None
            }
            PlaybackState::SoftPaused { elapsed_ms } => {
                if matches!(partial_kind, PartialKind::RealSpeech) {
                    self.state = PlaybackState::Idle;
                    self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                    return BargeInAction::HardCancel;
                }
                if !speech_detected {
                    self.state = PlaybackState::Speaking;
                    self.resume_count = self.resume_count.saturating_add(1);
                    return BargeInAction::ResumePlayback;
                }
                let next_elapsed = elapsed_ms.saturating_add(frame_ms);
                let threshold = match partial_kind {
                    PartialKind::Backchannel => self.cfg.backchannel_confirm_ms,
                    _ => self.cfg.hard_cancel_confirm_ms,
                };
                if next_elapsed >= threshold {
                    self.state = PlaybackState::Idle;
                    self.hard_cancel_count = self.hard_cancel_count.saturating_add(1);
                    return BargeInAction::HardCancel;
                }
                self.state = PlaybackState::SoftPaused {
                    elapsed_ms: next_elapsed,
                };
                BargeInAction::None
            }
        }
    }

    /// Backward-compatible frame processor using a boolean `asr_token_confirmed` flag
    /// (treated as non-backchannel real speech when `true`).
    pub fn on_frame(
        &mut self,
        frame_ms: u32,
        speech_detected: bool,
        asr_token_confirmed: bool,
    ) -> BargeInAction {
        let partial = if asr_token_confirmed {
            Some("__real_speech__")
        } else {
            None
        };
        self.on_frame_with_partial(frame_ms, speech_detected, partial)
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
