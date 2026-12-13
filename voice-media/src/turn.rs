//! Two-stage barge-in, semantic turn-end state machine, and per-turn voice QoS metrics.
//!
//! Design invariants:
//! - Suspected user speech while assistant is speaking triggers an immediate local `SoftPause`
//!   (30ms fade-out, zero popping) instead of prematurely cancelling generation.
//! - Sustained speech (>= `hard_cancel_confirm_ms`) or an ASR token escalates to `HardCancel`.
//! - Brief noise / coughs (< `hard_cancel_confirm_ms`) emit `ResumePlayback` without losing the current reply.
//! - End-of-turn combines short acoustic silence (180ms) with semantic turn-complete probability
//!   so the assistant neither interrupts mid-thought nor waits 750ms after a finished sentence.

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
pub enum TurnEndDecision {
    ContinueListening,
    CommitSemantic,
    CommitHardTimeout,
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

/// Per-turn voice QoS latency metrics (all values in milliseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TurnLatencyMetrics {
    /// Acoustic + semantic VAD boundary detection latency from user speech end to turn commit.
    pub vad_ms: u32,
    /// Streaming ASR finalization latency from turn commit to final transcript.
    pub asr_ms: u32,
    /// LLM time-to-first-token latency from final transcript to first assistant token.
    pub ttft_ms: u32,
    /// Time-to-first-audio latency from turn commit to first 24kHz PCM audio chunk published.
    pub ttfa_ms: u32,
    /// End-to-end turn latency from user speech end to turn completion.
    pub e2e_ms: u32,
}

/// Deterministic timestamp-based QoS tracker for a single voice turn.
#[derive(Debug, Clone, Copy, Default)]
pub struct TurnLatencyTracker {
    speech_end_ts_ms: Option<i64>,
    vad_commit_ts_ms: Option<i64>,
    asr_final_ts_ms: Option<i64>,
    first_token_ts_ms: Option<i64>,
    first_audio_ts_ms: Option<i64>,
    turn_done_ts_ms: Option<i64>,
}

impl TurnLatencyTracker {
    pub fn new(speech_end_ts_ms: i64) -> Self {
        Self {
            speech_end_ts_ms: Some(speech_end_ts_ms),
            ..Self::default()
        }
    }

    pub fn mark_vad_commit(&mut self, ts_ms: i64) {
        if self.speech_end_ts_ms.is_none() {
            self.speech_end_ts_ms = Some(ts_ms);
        }
        self.vad_commit_ts_ms = Some(ts_ms);
    }

    pub fn mark_asr_final(&mut self, ts_ms: i64) {
        self.asr_final_ts_ms = Some(ts_ms);
    }

    pub fn mark_first_llm_token(&mut self, ts_ms: i64) {
        if self.first_token_ts_ms.is_none() {
            self.first_token_ts_ms = Some(ts_ms);
        }
    }

    pub fn mark_first_tts_audio(&mut self, ts_ms: i64) {
        if self.first_audio_ts_ms.is_none() {
            self.first_audio_ts_ms = Some(ts_ms);
        }
    }

    pub fn mark_turn_done(&mut self, ts_ms: i64) {
        self.turn_done_ts_ms = Some(ts_ms);
    }

    pub fn snapshot(&self) -> TurnLatencyMetrics {
        let vad_ms = diff_ms(self.speech_end_ts_ms, self.vad_commit_ts_ms);
        let asr_ms = diff_ms(self.vad_commit_ts_ms, self.asr_final_ts_ms);
        let ttft_ms = diff_ms(self.asr_final_ts_ms, self.first_token_ts_ms);
        let ttfa_ms = diff_ms(self.vad_commit_ts_ms, self.first_audio_ts_ms);
        let e2e_ms = diff_ms(self.speech_end_ts_ms, self.turn_done_ts_ms);
        TurnLatencyMetrics {
            vad_ms,
            asr_ms,
            ttft_ms,
            ttfa_ms,
            e2e_ms,
        }
    }
}

#[inline]
fn diff_ms(start: Option<i64>, end: Option<i64>) -> u32 {
    match (start, end) {
        (Some(s), Some(e)) if e >= s => (e - s).min(u32::MAX as i64) as u32,
        _ => 0,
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

    pub fn start_speaking(&mut self) {
        self.state = PlaybackState::Speaking;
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

    /// Returns a detailed semantic turn-end decision.
    pub fn evaluate_turn_end(
        &self,
        silence_ms: u32,
        turn_complete_prob: f32,
    ) -> TurnEndDecision {
        if silence_ms >= self.cfg.hard_silence_ms {
            TurnEndDecision::CommitHardTimeout
        } else if silence_ms >= self.cfg.short_silence_ms
            && turn_complete_prob >= self.cfg.semantic_complete_threshold
        {
            TurnEndDecision::CommitSemantic
        } else {
            TurnEndDecision::ContinueListening
        }
    }

    /// Decides whether the user has finished their turn based on silence duration and semantic completeness.
    pub fn should_commit_turn(&self, silence_ms: u32, turn_complete_prob: f32) -> bool {
        !matches!(
            self.evaluate_turn_end(silence_ms, turn_complete_prob),
            TurnEndDecision::ContinueListening
        )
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
        assert_eq!(ctrl.on_frame(20, true, true), BargeInAction::HardCancel);
        assert_eq!(ctrl.state(), PlaybackState::Idle);
    }

    #[test]
    fn semantic_turn_end_commits_fast_when_complete_and_waits_when_incomplete() {
        let ctrl = BargeInController::new(TurnConfig::default());
        assert_eq!(
            ctrl.evaluate_turn_end(180, 0.85),
            TurnEndDecision::CommitSemantic
        );
        assert!(ctrl.should_commit_turn(180, 0.85));

        assert_eq!(
            ctrl.evaluate_turn_end(220, 0.30),
            TurnEndDecision::ContinueListening
        );
        assert!(!ctrl.should_commit_turn(220, 0.30));

        assert_eq!(
            ctrl.evaluate_turn_end(750, 0.10),
            TurnEndDecision::CommitHardTimeout
        );
        assert!(ctrl.should_commit_turn(750, 0.10));
    }

    #[test]
    fn latency_tracker_computes_all_qos_metrics() {
        let mut tracker = TurnLatencyTracker::new(1_000);
        tracker.mark_vad_commit(1_180);
        tracker.mark_asr_final(1_240);
        tracker.mark_first_llm_token(1_390);
        tracker.mark_first_tts_audio(1_470);
        tracker.mark_turn_done(1_920);

        let m = tracker.snapshot();
        assert_eq!(
            m,
            TurnLatencyMetrics {
                vad_ms: 180,
                asr_ms: 60,
                ttft_ms: 150,
                ttfa_ms: 290,
                e2e_ms: 920,
            }
        );
    }
}
