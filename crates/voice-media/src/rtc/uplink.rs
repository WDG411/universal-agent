//! 16kHz uplink audio ingestion: Silero VAD v5 + Streaming/Offline ASR + two-stage Barge-In.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::{AsrPipelineFactory, FinalUtterance};
use crate::audio::{compute_rms, OUTPUT_SAMPLE_RATE_HZ};
use crate::playback::PlaybackBuffer;
use crate::rtc::room_session::touch_activity;
use crate::rtc::SignalingBus;
use crate::rtc_control::MutableSessionState;
use crate::signaling::SignalingPayload;
use crate::turn::{BargeInAction, BargeInController, TurnConfig};
use crate::turn_detector::{DualTurnDetectorClient, MAX_TURN_AUDIO_SAMPLES_16K};

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_uplink_audio_pipeline(
    room_name: String,
    session_id: String,
    mut stream: NativeAudioStream,
    asr_factory: AsrPipelineFactory,
    turn_detector: DualTurnDetectorClient,
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: mpsc::Sender<(String, bool)>,
    speech_end_notify: Arc<Notify>,
    last_activity: Arc<Mutex<Instant>>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let requested_mode = session_state.lock().ok().and_then(|st| st.asr_mode);
        let mut pipeline = asr_factory.create_session(requested_mode);
        pipeline.set_silence_ceiling_ms(520);
        eprintln!(
            "[voice-media] room={} uplink ASR pipeline active (mode={}, vad={}, streaming_asr={}, sensevoice={}, neural_turn={})",
            room_name,
            pipeline.mode().as_str(),
            asr_factory.vad_name(),
            asr_factory.streaming_asr_ready(),
            asr_factory.sensevoice_ready(),
            turn_detector.is_neural_configured(),
        );

        let mut barge_in = BargeInController::new(TurnConfig::default());
        let mut last_vad_emit = Instant::now();
        let mut prev_turn_active = false;
        let mut active_asr_turn_seq: u64 = 1;
        let mut turn_check_fired = false;
        let mut last_turn_prob: f32 = 0.0;
        // Discard the first 100ms of a freshly subscribed WebRTC uplink track so residual
        // mic-open pops never trigger a false Turn-1 VAD onset, then emit SessionReady once
        // the ASR pipeline is 100% live and no longer dropping frames.
        const INITIAL_TRACK_SETTLE_MS: u32 = 100;
        let mut ingested_ms: u32 = 0;
        let mut session_ready_emitted = false;

        loop {
            let maybe_frame = tokio::select! {
                _ = cancel.cancelled() => break,
                _ = speech_end_notify.notified() => {
                    touch_activity(&last_activity);
                    let client_asr = session_state
                        .lock()
                        .map(|s| s.client_asr_active)
                        .unwrap_or(false);
                    if let Some(utt) = pipeline.flush() {
                        if !client_asr {
                            emit_final_utterance(
                                &room_name,
                                &signaling,
                                &turn_tx,
                                &mut active_asr_turn_seq,
                                utt,
                            )
                            .await;
                        }
                    }
                    continue;
                }
                f = stream.next() => f,
            };

            let Some(frame) = maybe_frame else {
                break;
            };

            let pcm: &[i16] = frame.data.as_ref();
            if pcm.is_empty() {
                continue;
            }
            let frame_ms = ((pcm.len() as u64 * 1000) / 16_000).max(10) as u32;
            if ingested_ms < INITIAL_TRACK_SETTLE_MS {
                ingested_ms = ingested_ms.saturating_add(frame_ms);
                if ingested_ms >= INITIAL_TRACK_SETTLE_MS && !session_ready_emitted {
                    session_ready_emitted = true;
                    signaling
                        .publish(SignalingPayload::SessionReady {
                            session_id: session_id.clone(),
                            output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                        })
                        .await;
                    eprintln!(
                        "[voice-media] room={} uplink settle complete ({}ms), SessionReady emitted",
                        room_name, ingested_ms
                    );
                }
                continue;
            }
            if !session_ready_emitted {
                session_ready_emitted = true;
                signaling
                    .publish(SignalingPayload::SessionReady {
                        session_id: session_id.clone(),
                        output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                    })
                    .await;
            }

            let client_asr = session_state
                .lock()
                .map(|s| s.client_asr_active)
                .unwrap_or(false);

            // Run decoupled Silero VAD v5 + Streaming / SenseVoice pipeline.
            let mut pipe_res = pipeline.push_frame(pcm, frame_ms);
            let speaking = pipe_res.is_speech;
            if speaking || pipe_res.final_utterance.is_some() {
                touch_activity(&last_activity);
            }
            if speaking {
                turn_check_fired = false;
                last_turn_prob = 0.0;
                pipeline.set_silence_ceiling_ms(520);
            } else if pipe_res.final_utterance.is_some() {
                turn_check_fired = false;
                last_turn_prob = 1.0;
                pipeline.set_silence_ceiling_ms(520);
            } else if !client_asr
                && pipeline.in_speech()
                && pipeline.speech_ms() >= 120
                && pipeline.silence_ms() >= 200
                && !turn_check_fired
            {
                turn_check_fired = true;
                let partial_snapshot = pipeline.current_partial().to_string();
                let pcm_snapshot = pipeline.recent_pcm_16k(MAX_TURN_AUDIO_SAMPLES_16K).to_vec();
                let silence_ms = pipeline.silence_ms();
                let pred = turn_detector
                    .predict(&partial_snapshot, &pcm_snapshot, silence_ms)
                    .await;
                last_turn_prob = pred.probability;
                if pred.complete {
                    eprintln!(
                        "[voice-media] room={} dual-turn EARLY COMMIT prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) partial={:?}",
                        room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial_snapshot
                    );
                    pipe_res.final_utterance = pipeline.commit_now();
                    turn_check_fired = false;
                    pipeline.set_silence_ceiling_ms(520);
                } else {
                    eprintln!(
                        "[voice-media] room={} dual-turn HOLD prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) -> ceiling=1300ms partial={:?}",
                        room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial_snapshot
                    );
                    pipeline.set_silence_ceiling_ms(1300);
                }
            }
            let asr_token_confirmed = pipe_res
                .partial
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());

            // Server-authoritative utterance state machine:
            // emit immediately on state transitions; otherwise throttle `amplitude` at ~10Hz.
            let turn_active = pipeline.is_turn_active();
            let state_changed = turn_active != prev_turn_active;
            if state_changed || last_vad_emit.elapsed() >= Duration::from_millis(100) {
                prev_turn_active = turn_active;
                last_vad_emit = Instant::now();
                let rms = compute_rms(pcm);
                signaling
                    .publish(SignalingPayload::VadState {
                        speaking: turn_active,
                        amplitude: rms.clamp(0.0, 1.0),
                        turn_complete_prob: if turn_active { 0.0 } else { last_turn_prob },
                    })
                    .await;
            }

            // Two-stage barge-in handling when assistant is currently speaking.
            // `start_speaking()` ONLY transitions `Idle -> Speaking` and never overwrites
            // `SoftPaused`; `finish_speaking()` only runs once playback is neither speaking
            // nor soft-paused, eliminating 50Hz SoftPause floods and cough deadlocks.
            if playback.is_speaking() {
                barge_in.start_speaking();
            } else if !playback.is_soft_paused() {
                barge_in.finish_speaking();
            }
            match barge_in.on_frame(frame_ms, speaking, asr_token_confirmed) {
                BargeInAction::SoftPause { fade_out_ms } => {
                    playback.soft_pause(fade_out_ms);
                    let tid = active_turn_cancel
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                        .unwrap_or_default();
                    signaling
                        .publish(SignalingPayload::SoftPause {
                            turn_id: tid,
                            fade_out_ms,
                        })
                        .await;
                }
                BargeInAction::HardCancel => {
                    playback.clear_and_resume();
                    let tid = {
                        let mut g = active_turn_cancel
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if let Some((id, tok)) = g.take() {
                            tok.cancel();
                            id
                        } else {
                            String::new()
                        }
                    };
                    signaling
                        .publish(SignalingPayload::HardCancel {
                            turn_id: tid,
                            reason: "user_barge_in".to_string(),
                        })
                        .await;
                }
                BargeInAction::ResumePlayback => {
                    playback.resume();
                    let tid = active_turn_cancel
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                        .unwrap_or_default();
                    signaling
                        .publish(SignalingPayload::ResumePlayback { turn_id: tid })
                        .await;
                }
                BargeInAction::None => {}
            }

            // Skip server ASR dispatch if client explicitly drives turns via `text_turn`.
            if client_asr {
                continue;
            }

            if let Some(utt) = pipe_res.final_utterance {
                emit_final_utterance(
                    &room_name,
                    &signaling,
                    &turn_tx,
                    &mut active_asr_turn_seq,
                    utt,
                )
                .await;
            }
        }
    });
}

async fn emit_final_utterance(
    room_name: &str,
    signaling: &SignalingBus,
    turn_tx: &mpsc::Sender<(String, bool)>,
    active_asr_turn_seq: &mut u64,
    utt: FinalUtterance,
) {
    let tid = format!("asr-{}", *active_asr_turn_seq);
    *active_asr_turn_seq += 1;
    eprintln!(
        "[voice-media] room={} ASR final [engine={} lang={} emotion={}]: {:?}",
        room_name, utt.engine, utt.lang, utt.emotion, utt.text
    );
    signaling
        .publish(SignalingPayload::TranscriptFinal {
            turn_id: tid,
            text: utt.text.clone(),
        })
        .await;
    let _ = turn_tx.send((utt.text, false)).await;
}
