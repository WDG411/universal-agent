use voice_media::audio::{
    compute_rms, resample_16k_to_24k, FadeEnvelope, RingAudioBuffer, DEFAULT_FRAME_SAMPLES_16K,
    DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ,
};
use voice_media::signaling::{SignalingPayload, VoiceSignalingEvent};
use voice_media::turn::{BargeInAction, BargeInController, TurnConfig};
use voice_media::vad::{
    EnergyAcousticVad, HeuristicSemanticTurnDetector, TurnBoundaryConfig, TurnBoundaryEvent,
    TurnBoundaryTracker,
};

fn run_startup_self_check() -> Result<(), String> {
    // 1. Audio DSP check: 280ms pre-roll ring buffer, RMS, 16k->24k resample, 30ms fade envelope.
    let mut ring = RingAudioBuffer::default_preroll_16k();
    let frame_16k = vec![8_000i16; DEFAULT_FRAME_SAMPLES_16K];
    ring.push_frame(&frame_16k);
    if ring.len() != DEFAULT_FRAME_SAMPLES_16K || compute_rms(&frame_16k) <= 0.0 {
        return Err("audio ring buffer / RMS self-check failed".to_string());
    }
    let mut frame_24k = resample_16k_to_24k(&frame_16k);
    if frame_24k.len() != 480 {
        return Err("16k->24k resampler self-check failed".to_string());
    }
    let mut env = FadeEnvelope::default_output_24k();
    env.trigger_fade_out(30);
    env.apply_in_place(&mut frame_24k);

    // 2. VAD + Semantic Turn Boundary tracker check.
    let mut tracker = TurnBoundaryTracker::new(
        TurnBoundaryConfig::default(),
        EnergyAcousticVad::default(),
        HeuristicSemanticTurnDetector,
    );
    if tracker.process_frame(&frame_16k, 20, "你好。") != TurnBoundaryEvent::Speaking {
        return Err("VAD boundary tracker self-check failed".to_string());
    }

    // 3. Two-stage barge-in state machine check.
    let cfg = TurnConfig::default();
    let mut ctrl = BargeInController::new(cfg);
    ctrl.start_speaking();
    if ctrl.on_frame(20, true, false) != (BargeInAction::SoftPause { fade_out_ms: 30 }) {
        return Err("barge-in SoftPause self-check failed".to_string());
    }

    // 4. LiveKit DataChannel JSON signaling round-trip check.
    let ready = VoiceSignalingEvent::new(
        1,
        0,
        SignalingPayload::SessionReady {
            session_id: "self-check".to_string(),
            output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
        },
    );
    let encoded = ready.to_json();
    let decoded = VoiceSignalingEvent::from_json(&encoded).map_err(|e| e.to_string())?;
    if decoded != ready {
        return Err("signaling JSON round-trip self-check failed".to_string());
    }

    Ok(())
}

fn main() {
    if let Err(err) = run_startup_self_check() {
        eprintln!("agent-react v2 voice-media self-check FAILED: {}", err);
        std::process::exit(1);
    }

    let cfg = TurnConfig::default();
    println!(
        "agent-react v2 voice-media ready (preroll={}ms, soft_pause_fade={}ms, confirm={}ms, short_silence={}ms, hard_silence={}ms, out={}Hz)",
        DEFAULT_PREROLL_MS,
        cfg.soft_pause_fade_ms,
        cfg.hard_cancel_confirm_ms,
        cfg.short_silence_ms,
        cfg.hard_silence_ms,
        OUTPUT_SAMPLE_RATE_HZ
    );
}
