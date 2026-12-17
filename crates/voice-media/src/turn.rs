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

#[derive(Debug, Clone, Copy)]
pub struct TurnConfig {
    pub soft_pause_fade_ms: u32,
    /// Confirmation window when VAD detects speech but streaming ASR has not emitted a partial yet.
    /// Default 220ms accommodates streaming Paraformer's 160-240ms first-token latency while
    /// SoftPause already mutes playout within 30ms.
    pub hard_cancel_confirm_ms: u32,
    /// Extended confirmation window while streaming ASR partial stays within the backchannel whitelist.
    pub backchannel_confirm_ms: u32,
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
            short_silence_ms: 180,
            hard_silence_ms: 750,
            semantic_complete_threshold: 0.72,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BargeInController {
    cfg: TurnConfig,
    state: PlaybackState,
    soft_pause_count: u32,
    hard_cancel_count: u32,
    resume_count: u32,
}

impl BargeInController {
    pub fn new(cfg: TurnConfig) -> Self {
        Self {
            cfg,
            state: PlaybackState::Idle,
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
    }

    /// Transitions `SoftPaused -> Speaking` when a swallowed backchannel final forces resume.
    pub fn force_resume(&mut self) -> bool {
        if matches!(self.state, PlaybackState::SoftPaused { .. }) {
            self.state = PlaybackState::Speaking;
            self.resume_count = self.resume_count.saturating_add(1);
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) {
        self.state = PlaybackState::Idle;
        self.soft_pause_count = 0;
        self.hard_cancel_count = 0;
        self.resume_count = 0;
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
mod tests {
    use super::*;

    #[test]
    fn brief_cough_triggers_soft_pause_then_resumes_even_when_start_speaking_polled_every_frame() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame(20, true, false),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        // Simulate 50Hz uplink loop polling `playback.is_speaking() == true` every frame
        ctrl.start_speaking();
        assert_eq!(ctrl.state(), PlaybackState::SoftPaused { elapsed_ms: 20 });
        assert_eq!(ctrl.on_frame(20, true, false), BargeInAction::None);

        ctrl.start_speaking();
        assert_eq!(ctrl.state(), PlaybackState::SoftPaused { elapsed_ms: 40 });
        assert_eq!(
            ctrl.on_frame(20, false, false),
            BargeInAction::ResumePlayback
        );
        assert_eq!(ctrl.state(), PlaybackState::Speaking);
        assert_eq!(ctrl.soft_pause_count(), 1);
        assert_eq!(ctrl.resume_count(), 1);
        assert_eq!(ctrl.hard_cancel_count(), 0);
    }

    #[test]
    fn sustained_220ms_empty_partial_speech_escalates_to_hard_cancel_without_soft_pause_flood() {
        let mut ctrl = BargeInController::new(TurnConfig::default());

        // 11 x 20ms frames = 220ms (>= default 220ms confirm threshold)
        let mut actions = Vec::new();
        for _ in 0..11 {
            ctrl.start_speaking();
            actions.push(ctrl.on_frame(20, true, false));
        }
        assert_eq!(actions[0], BargeInAction::SoftPause { fade_out_ms: 30 });
        for a in &actions[1..10] {
            assert_eq!(*a, BargeInAction::None);
        }
        assert_eq!(actions[10], BargeInAction::HardCancel);
        assert_eq!(ctrl.state(), PlaybackState::Idle);
        assert_eq!(ctrl.soft_pause_count(), 1);
        assert_eq!(ctrl.hard_cancel_count(), 1);
    }

    #[test]
    fn asr_token_confirms_hard_cancel_immediately() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame(20, true, false),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        ctrl.start_speaking();
        assert_eq!(ctrl.on_frame(20, true, true), BargeInAction::HardCancel);
        assert_eq!(ctrl.state(), PlaybackState::Idle);
    }

    #[test]
    fn prolonged_chinese_backchannel_resumes_playback_and_never_retriggers_on_stale_partial() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        // 0..180ms: VAD speaking, Paraformer has not emitted first partial yet (9 frames = 180ms < 220ms)
        assert_eq!(
            ctrl.on_frame_with_partial(20, true, None),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        for _ in 0..8 {
            ctrl.start_speaking();
            assert_eq!(ctrl.on_frame_with_partial(20, true, None), BargeInAction::None);
        }

        // 180..360ms: Paraformer emits "好" -> "好的" (backchannel), total 360ms (< 550ms backchannel_confirm_ms)
        for _ in 0..3 {
            ctrl.start_speaking();
            assert_eq!(
                ctrl.on_frame_with_partial(20, true, Some("好")),
                BargeInAction::None
            );
        }
        for _ in 0..6 {
            ctrl.start_speaking();
            assert_eq!(
                ctrl.on_frame_with_partial(20, true, Some("好的")),
                BargeInAction::None
            );
        }
        assert_eq!(ctrl.hard_cancel_count(), 0);

        // User stops speaking while pipeline still holds stale partial "好的" until silence ceiling:
        // must ResumePlayback cleanly and NOT re-trigger SoftPause on subsequent silent frames.
        assert_eq!(
            ctrl.on_frame_with_partial(20, false, Some("好的")),
            BargeInAction::ResumePlayback
        );
        assert_eq!(ctrl.state(), PlaybackState::Speaking);
        assert_eq!(
            ctrl.on_frame_with_partial(20, false, Some("好的")),
            BargeInAction::None
        );
        assert_eq!(ctrl.soft_pause_count(), 1);
        assert_eq!(ctrl.resume_count(), 1);
        assert_eq!(ctrl.hard_cancel_count(), 0);

        // Final utterance "好的" arriving while assistant is still speaking must be swallowed,
        // whereas in idle state (e.g. PSTN answer) it must NEVER be swallowed.
        assert!(should_swallow_backchannel_final("好的。", true));
        assert!(should_swallow_backchannel_final("明白", true));
        assert!(should_swallow_backchannel_final("嗯嗯", true));
        assert!(!should_swallow_backchannel_final("好的", false));
        assert!(!should_swallow_backchannel_final("嗯", false));
    }

    #[test]
    fn real_speech_non_backchannel_triggers_immediate_hard_cancel() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame_with_partial(20, true, None),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        // Backchannel prefix first, then real interruption word "好的但是" -> immediate HardCancel!
        assert_eq!(
            ctrl.on_frame_with_partial(20, true, Some("好的")),
            BargeInAction::None
        );
        assert_eq!(
            ctrl.on_frame_with_partial(20, true, Some("好的但是")),
            BargeInAction::HardCancel
        );
        assert_eq!(ctrl.state(), PlaybackState::Idle);

        // Also test direct real speech words like "等等" and "不对"
        let mut ctrl2 = BargeInController::new(TurnConfig::default());
        ctrl2.start_speaking();
        assert_eq!(
            ctrl2.on_frame_with_partial(20, true, Some("不对")),
            BargeInAction::HardCancel
        );
        assert!(!should_swallow_backchannel_final("等等", true));
        assert!(!should_swallow_backchannel_final("不对", true));
    }

    #[test]
    fn backchannel_exceeding_max_window_still_escalates_to_hard_cancel() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame_with_partial(20, true, Some("嗯")),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        // 27 more frames of 20ms -> 20 + 540 = 560ms >= 550ms
        let mut cancelled = false;
        for _ in 0..27 {
            if ctrl.on_frame_with_partial(20, true, Some("嗯嗯")) == BargeInAction::HardCancel {
                cancelled = true;
                break;
            }
        }
        assert!(cancelled);
        assert_eq!(ctrl.state(), PlaybackState::Idle);
    }
}
