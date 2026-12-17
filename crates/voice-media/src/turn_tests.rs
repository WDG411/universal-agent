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

#[test]
fn tiered_rms_ignores_echo_resumes_medium_without_partial_and_cancels_high_energy() {
    // Tier 1: rms < 0.025 (speaker echo bleed) never triggers SoftPause or HardCancel
    let mut ctrl = BargeInController::new(TurnConfig::default());
    ctrl.start_speaking();
    for _ in 0..30 {
        assert_eq!(ctrl.on_frame_with_rms(20, true, 0.009, None), BargeInAction::None);
    }
    assert_eq!(ctrl.soft_pause_count(), 0);
    assert_eq!(ctrl.hard_cancel_count(), 0);

    // Tier 2: 0.025 <= rms < 0.045 without real speech partial resumes at 450ms instead of HardCancel
    let mut mid = BargeInController::new(TurnConfig::default());
    mid.start_speaking();
    assert_eq!(
        mid.on_frame_with_rms(20, true, 0.032, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    let mut resumed = false;
    for _ in 0..25 {
        match mid.on_frame_with_rms(20, true, 0.032, None) {
            BargeInAction::ResumePlayback => {
                resumed = true;
                break;
            }
            BargeInAction::HardCancel => panic!("medium RMS without partial must not hard cancel"),
            _ => {}
        }
    }
    assert!(resumed);
    assert_eq!(mid.hard_cancel_count(), 0);

    // Tier 2 with real speech partial escalates immediately to HardCancel
    let mut mid_speech = BargeInController::new(TurnConfig::default());
    mid_speech.start_speaking();
    assert_eq!(
        mid_speech.on_frame_with_rms(20, true, 0.032, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    assert_eq!(
        mid_speech.on_frame_with_rms(20, true, 0.032, Some("停")),
        BargeInAction::HardCancel
    );

    // Tier 3: rms >= 0.045 sustained >= 450ms allows fallback HardCancel even with empty partial
    let mut high = BargeInController::new(TurnConfig::default());
    high.start_speaking();
    assert_eq!(
        high.on_frame_with_rms(20, true, 0.06, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    let mut cancelled = false;
    for _ in 0..23 {
        if high.on_frame_with_rms(20, true, 0.06, None) == BargeInAction::HardCancel {
            cancelled = true;
            break;
        }
    }
    assert!(cancelled);
    assert_eq!(high.state(), PlaybackState::Idle);
}

#[test]
fn soft_pause_survives_brief_syllable_dip_and_pstn_allows_softer_speech() {
    let mut ctrl = BargeInController::new(TurnConfig::default());
    ctrl.start_speaking();
    assert_eq!(
        ctrl.on_frame_with_rms(20, true, 0.032, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    // 60ms brief dip (3 frames < 80ms grace) must NOT prematurely resume/reset ASR
    assert_eq!(ctrl.on_frame_with_rms(20, false, 0.008, None), BargeInAction::None);
    assert_eq!(ctrl.on_frame_with_rms(20, false, 0.008, None), BargeInAction::None);
    assert_eq!(ctrl.on_frame_with_rms(20, true, 0.009, None), BargeInAction::None);
    // Speech recovers above hysteresis sustain floor (0.0125) and emits real partial -> HardCancel
    assert_eq!(ctrl.on_frame_with_rms(20, true, 0.018, None), BargeInAction::None);
    assert_eq!(
        ctrl.on_frame_with_rms(20, true, 0.030, Some("等等")),
        BargeInAction::HardCancel
    );

    // Sustained drop >= 80ms resumes playback cleanly
    let mut drop_ctrl = BargeInController::new(TurnConfig::default());
    drop_ctrl.start_speaking();
    assert_eq!(
        drop_ctrl.on_frame_with_rms(20, true, 0.035, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    assert_eq!(drop_ctrl.on_frame_with_rms(20, false, 0.004, None), BargeInAction::None);
    assert_eq!(drop_ctrl.on_frame_with_rms(20, false, 0.004, None), BargeInAction::None);
    assert_eq!(drop_ctrl.on_frame_with_rms(20, false, 0.004, None), BargeInAction::None);
    assert_eq!(
        drop_ctrl.on_frame_with_rms(20, false, 0.004, None),
        BargeInAction::ResumePlayback
    );

    // PSTN telephony uses lower echo floor (0.010) so softer far-end speech (0.015) can barge in
    let mut pstn = BargeInController::new(TurnConfig::for_pstn());
    pstn.start_speaking();
    assert_eq!(
        pstn.on_frame_with_rms(20, true, 0.015, None),
        BargeInAction::SoftPause { fade_out_ms: 30 }
    );
    assert_eq!(
        pstn.on_frame_with_rms(20, true, 0.015, Some("喂")),
        BargeInAction::HardCancel
    );
}
