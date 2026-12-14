//! Two-stage barge-in state machine (`Idle` -> `Speaking` -> `SoftPaused` -> `HardCancel`/`Speaking`).
//!
//! Design invariants:
//! - Suspected user speech while assistant is speaking triggers an immediate local `SoftPause`
//!   (30ms fade-out, zero popping) instead of prematurely cancelling generation.
//! - `start_speaking()` ONLY transitions `Idle -> Speaking` and NEVER overwrites `SoftPaused`,
//!   preventing 50Hz `SoftPause` floods and cough-resume deadlocks.
//! - Sustained speech (>= `hard_cancel_confirm_ms`) or an ASR token escalates to `HardCancel`.
//! - Brief noise / coughs (< `hard_cancel_confirm_ms`) emit `ResumePlayback` without losing the current reply.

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

#[derive(Debug, Clone, Copy)]
pub struct TurnConfig {
    pub soft_pause_fade_ms: u32,
    pub hard_cancel_confirm_ms: u32,
    pub short_silence_ms: u32,
    pub hard_silence_ms: u32,
    pub semantic_complete_threshold: f32,
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self {
            soft_pause_fade_ms: 30,
            hard_cancel_confirm_ms: 150,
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

    pub fn reset(&mut self) {
        self.state = PlaybackState::Idle;
        self.soft_pause_count = 0;
        self.hard_cancel_count = 0;
        self.resume_count = 0;
    }

    /// Processes a 20ms audio frame VAD decision and optional ASR token confirmation.
    pub fn on_frame(
        &mut self,
        frame_ms: u32,
        speech_detected: bool,
        asr_token_confirmed: bool,
    ) -> BargeInAction {
        match self.state {
            PlaybackState::Idle => BargeInAction::None,
            PlaybackState::Speaking => {
                if speech_detected || asr_token_confirmed {
                    if asr_token_confirmed || frame_ms >= self.cfg.hard_cancel_confirm_ms {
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
                if !speech_detected && !asr_token_confirmed {
                    self.state = PlaybackState::Speaking;
                    self.resume_count = self.resume_count.saturating_add(1);
                    return BargeInAction::ResumePlayback;
                }
                let next_elapsed = elapsed_ms.saturating_add(frame_ms);
                if asr_token_confirmed || next_elapsed >= self.cfg.hard_cancel_confirm_ms {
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
    fn sustained_150ms_speech_escalates_to_hard_cancel_without_soft_pause_flood() {
        let mut ctrl = BargeInController::new(TurnConfig::default());

        // 8 x 20ms frames = 160ms (>= 150ms confirm threshold)
        let mut actions = Vec::new();
        for _ in 0..8 {
            ctrl.start_speaking();
            actions.push(ctrl.on_frame(20, true, false));
        }
        assert_eq!(actions[0], BargeInAction::SoftPause { fade_out_ms: 30 });
        for a in &actions[1..7] {
            assert_eq!(*a, BargeInAction::None);
        }
        assert_eq!(actions[7], BargeInAction::HardCancel);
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
}
