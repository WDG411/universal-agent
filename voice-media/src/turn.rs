/// Two-stage barge-in and semantic turn-end state machine for low-latency voice dialogue.
///
/// Design invariants:
/// - Suspected user speech while assistant is speaking triggers an immediate local SoftPause
///   (30ms fade-out, zero popping) instead of prematurely cancelling generation.
/// - Sustained speech (>= confirm_ms) or an ASR token escalates to HardCancel.
/// - Brief noise / coughs (< confirm_ms) emit ResumePlayback without losing the current reply.
/// - End-of-turn combines short acoustic silence (180ms) with semantic turn-complete probability
///   so the assistant neither interrupts mid-thought nor waits 800ms after a finished sentence.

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
}

impl BargeInController {
    pub fn new(cfg: TurnConfig) -> Self {
        Self {
            cfg,
            state: PlaybackState::Idle,
        }
    }

    pub fn state(&self) -> PlaybackState {
        self.state
    }

    pub fn start_speaking(&mut self) {
        self.state = PlaybackState::Speaking;
    }

    pub fn finish_speaking(&mut self) {
        self.state = PlaybackState::Idle;
    }

    /// Processes a 20ms audio frame VAD decision and optional ASR token confirmation.
    pub fn on_frame(&mut self, frame_ms: u32, speech_detected: bool, asr_token_confirmed: bool) -> BargeInAction {
        match self.state {
            PlaybackState::Idle => BargeInAction::None,
            PlaybackState::Speaking => {
                if speech_detected {
                    self.state = PlaybackState::SoftPaused { elapsed_ms: frame_ms };
                    if asr_token_confirmed || frame_ms >= self.cfg.hard_cancel_confirm_ms {
                        self.state = PlaybackState::Idle;
                        return BargeInAction::HardCancel;
                    }
                    return BargeInAction::SoftPause {
                        fade_out_ms: self.cfg.soft_pause_fade_ms,
                    };
                }
                BargeInAction::None
            }
            PlaybackState::SoftPaused { elapsed_ms } => {
                if !speech_detected && !asr_token_confirmed {
                    self.state = PlaybackState::Speaking;
                    return BargeInAction::ResumePlayback;
                }
                let next_elapsed = elapsed_ms.saturating_add(frame_ms);
                if asr_token_confirmed || next_elapsed >= self.cfg.hard_cancel_confirm_ms {
                    self.state = PlaybackState::Idle;
                    return BargeInAction::HardCancel;
                }
                self.state = PlaybackState::SoftPaused {
                    elapsed_ms: next_elapsed,
                };
                BargeInAction::None
            }
        }
    }

    /// Decides whether the user has finished their turn based on silence duration and semantic completeness.
    pub fn should_commit_turn(&self, silence_ms: u32, turn_complete_prob: f32) -> bool {
        if silence_ms >= self.cfg.hard_silence_ms {
            return true;
        }
        silence_ms >= self.cfg.short_silence_ms
            && turn_complete_prob >= self.cfg.semantic_complete_threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_cough_triggers_soft_pause_then_resumes() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame(20, true, false),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        assert_eq!(ctrl.on_frame(20, true, false), BargeInAction::None);
        assert_eq!(ctrl.on_frame(20, false, false), BargeInAction::ResumePlayback);
        assert_eq!(ctrl.state(), PlaybackState::Speaking);
    }

    #[test]
    fn sustained_speech_escalates_to_hard_cancel() {
        let mut ctrl = BargeInController::new(TurnConfig::default());
        ctrl.start_speaking();

        assert_eq!(
            ctrl.on_frame(60, true, false),
            BargeInAction::SoftPause { fade_out_ms: 30 }
        );
        assert_eq!(ctrl.on_frame(60, true, false), BargeInAction::None);
        assert_eq!(ctrl.on_frame(40, true, false), BargeInAction::HardCancel);
        assert_eq!(ctrl.state(), PlaybackState::Idle);
    }

    #[test]
    fn semantic_turn_end_commits_fast_when_complete_and_waits_when_incomplete() {
        let ctrl = BargeInController::new(TurnConfig::default());
        // Complete utterance commits at 180ms instead of waiting 750ms
        assert!(ctrl.should_commit_turn(180, 0.85));
        // Mid-thought pause ("我觉得这个方案其实...") waits instead of interrupting
        assert!(!ctrl.should_commit_turn(220, 0.30));
        // Hard silence ceiling still commits eventually
        assert!(ctrl.should_commit_turn(750, 0.10));
    }
}
