//! 16kHz uplink audio ingestion: Silero VAD v5 + Streaming/Offline ASR + two-stage Barge-In.
//!
//! All synchronous ONNX FFI inference (Silero VAD v5, Paraformer/Zipformer, SenseVoice) runs on a
//! dedicated OS thread per session so Tokio async workers are never stalled. Dual-signal neural
//! turn prediction (`:18202`) runs asynchronously with a monotonic `turn_gen` guard so stale
//! predictions are discarded if the user resumes speaking or the utterance has already committed.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::{AsrPipelineFactory, FinalUtterance};
use crate::audio::{compute_rms, OUTPUT_SAMPLE_RATE_HZ};
use crate::llm_client::GatewayLlmClient;
use crate::playback::PlaybackBuffer;
use crate::rtc::room_session::touch_activity;
use crate::rtc::SignalingBus;
use crate::rtc_control::{MutableSessionState, TurnTrigger};
use crate::signaling::SignalingPayload;
use crate::turn::{BargeInAction, BargeInController, TurnConfig};
use crate::turn_detector::{DualTurnDetectorClient, TurnPrediction, MAX_TURN_AUDIO_SAMPLES_16K};

enum AsrWorkerCmd {
    Frame {
        pcm: Vec<i16>,
        frame_ms: u32,
        client_asr: bool,
    },
    Flush {
        client_asr: bool,
    },
    TurnPredictResult {
        turn_gen: u64,
        pred: TurnPrediction,
        silence_ms: u32,
        partial: String,
    },
}

enum AsrWorkerEvent {
    FrameProcessed {
        speaking: bool,
        turn_active: bool,
        rms: f32,
        frame_ms: u32,
        asr_token_confirmed: bool,
        last_turn_prob: f32,
        final_utterance: Option<FinalUtterance>,
        client_asr: bool,
    },
    RequestTurnPredict {
        turn_gen: u64,
        partial: String,
        pcm_16k: Vec<i16>,
        silence_ms: u32,
    },
    FinalUtterance {
        utt: FinalUtterance,
        client_asr: bool,
    },
}

fn spawn_asr_worker_thread(
    room_name: String,
    asr_factory: AsrPipelineFactory,
    requested_mode: Option<crate::asr_pipeline::AsrMode>,
    allow_short_backchannels: bool,
    neural_turn_configured: bool,
    mut cmd_rx: mpsc::Receiver<AsrWorkerCmd>,
    evt_tx: mpsc::Sender<AsrWorkerEvent>,
) {
    let builder = std::thread::Builder::new().name("voice-uplink-asr".to_string());
    let spawn_res = builder.spawn(move || {
        let mut pipeline = asr_factory.create_session(requested_mode);
        pipeline.set_silence_ceiling_ms(520);
        pipeline.set_allow_short_backchannels(allow_short_backchannels);
        eprintln!(
            "[voice-media] room={} uplink ASR worker thread active (mode={}, vad={}, streaming_asr={}, sensevoice={}, neural_turn={})",
            room_name,
            pipeline.mode().as_str(),
            asr_factory.vad_name(),
            asr_factory.streaming_asr_ready(),
            asr_factory.sensevoice_ready(),
            neural_turn_configured,
        );

        let mut turn_gen: u64 = 1;
        let mut turn_check_fired = false;
        let mut last_turn_prob: f32 = 0.0;

        while let Some(cmd) = cmd_rx.blocking_recv() {
            match cmd {
                AsrWorkerCmd::Frame {
                    pcm,
                    frame_ms,
                    client_asr,
                } => {
                    let rms = compute_rms(&pcm);
                    let pipe_res = pipeline.push_frame(&pcm, frame_ms);
                    let speaking = pipe_res.is_speech;
                    let asr_token_confirmed = pipe_res
                        .partial
                        .as_deref()
                        .is_some_and(|t| !t.trim().is_empty());

                    if speaking {
                        turn_gen = turn_gen.wrapping_add(1);
                        turn_check_fired = false;
                        last_turn_prob = 0.0;
                        pipeline.set_silence_ceiling_ms(520);
                    } else if pipe_res.final_utterance.is_some() {
                        turn_gen = turn_gen.wrapping_add(1);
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
                        let partial = pipeline.current_partial().to_string();
                        let pcm_16k = pipeline.recent_pcm_16k(MAX_TURN_AUDIO_SAMPLES_16K).to_vec();
                        let silence_ms = pipeline.silence_ms();
                        let _ = evt_tx.blocking_send(AsrWorkerEvent::RequestTurnPredict {
                            turn_gen,
                            partial,
                            pcm_16k,
                            silence_ms,
                        });
                    }

                    let turn_active = pipeline.is_turn_active();
                    if evt_tx
                        .blocking_send(AsrWorkerEvent::FrameProcessed {
                            speaking,
                            turn_active,
                            rms,
                            frame_ms,
                            asr_token_confirmed,
                            last_turn_prob,
                            final_utterance: pipe_res.final_utterance,
                            client_asr,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                AsrWorkerCmd::Flush { client_asr } => {
                    turn_gen = turn_gen.wrapping_add(1);
                    turn_check_fired = false;
                    pipeline.set_silence_ceiling_ms(520);
                    if let Some(utt) = pipeline.flush() {
                        last_turn_prob = 1.0;
                        if evt_tx
                            .blocking_send(AsrWorkerEvent::FinalUtterance { utt, client_asr })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                AsrWorkerCmd::TurnPredictResult {
                    turn_gen: pred_gen,
                    pred,
                    silence_ms,
                    partial,
                } => {
                    // Discard stale prediction if the user resumed speaking or utterance committed.
                    if pred_gen != turn_gen || !pipeline.in_speech() {
                        continue;
                    }
                    last_turn_prob = pred.probability;
                    if pred.complete {
                        eprintln!(
                            "[voice-media] room={} dual-turn EARLY COMMIT prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) partial={:?}",
                            room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial
                        );
                        let utt = pipeline.commit_now();
                        turn_gen = turn_gen.wrapping_add(1);
                        turn_check_fired = false;
                        pipeline.set_silence_ceiling_ms(520);
                        if let Some(utt) = utt {
                            if evt_tx
                                .blocking_send(AsrWorkerEvent::FinalUtterance {
                                    utt,
                                    client_asr: false,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    } else {
                        eprintln!(
                            "[voice-media] room={} dual-turn HOLD prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) -> ceiling=1300ms partial={:?}",
                            room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial
                        );
                        pipeline.set_silence_ceiling_ms(1300);
                    }
                }
            }
        }
    });
    if let Err(err) = spawn_res {
        eprintln!("[voice-media] failed to spawn uplink ASR worker thread: {}", err);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_uplink_audio_pipeline(
    room_name: String,
    session_id: String,
    mut stream: NativeAudioStream,
    asr_factory: AsrPipelineFactory,
    turn_detector: DualTurnDetectorClient,
    llm_client: GatewayLlmClient,
    user_jwt: String,
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: mpsc::Sender<TurnTrigger>,
    speech_end_notify: Arc<Notify>,
    last_activity: Arc<Mutex<Instant>>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let (requested_mode, is_pstn_session) = session_state
            .lock()
            .map(|st| (st.asr_mode, st.is_pstn_call()))
            .unwrap_or((None, false));
        let (cmd_tx, cmd_rx) = mpsc::channel::<AsrWorkerCmd>(256);
        let (evt_tx, mut evt_rx) = mpsc::channel::<AsrWorkerEvent>(256);

        spawn_asr_worker_thread(
            room_name.clone(),
            asr_factory,
            requested_mode,
            is_pstn_session,
            turn_detector.is_neural_configured(),
            cmd_rx,
            evt_tx,
        );

        let mut barge_in = BargeInController::new(TurnConfig::default());
        let mut last_vad_emit = Instant::now();
        let mut prev_turn_active = false;
        let mut active_asr_turn_seq: u64 = 1;
        // Discard the first 100ms of a freshly subscribed WebRTC uplink track so residual
        // mic-open pops never trigger a false Turn-1 VAD onset, then emit SessionReady once
        // the ASR pipeline is 100% live and no longer dropping frames.
        const INITIAL_TRACK_SETTLE_MS: u32 = 100;
        let mut ingested_ms: u32 = 0;
        let mut session_ready_emitted = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = speech_end_notify.notified() => {
                    touch_activity(&last_activity);
                    let client_asr = session_state
                        .lock()
                        .map(|s| s.client_asr_active)
                        .unwrap_or(false);
                    let _ = cmd_tx.send(AsrWorkerCmd::Flush { client_asr }).await;
                }
                maybe_evt = evt_rx.recv() => {
                    let Some(evt) = maybe_evt else {
                        break;
                    };
                    match evt {
                        AsrWorkerEvent::RequestTurnPredict {
                            turn_gen,
                            partial,
                            pcm_16k,
                            silence_ms,
                        } => {
                            let detector = turn_detector.clone();
                            let tx = cmd_tx.clone();
                            let turn_cancel = cancel.clone();
                            tokio::spawn(async move {
                                let pred = tokio::select! {
                                    _ = turn_cancel.cancelled() => return,
                                    p = detector.predict(&partial, &pcm_16k, silence_ms) => p,
                                };
                                let _ = tx
                                    .send(AsrWorkerCmd::TurnPredictResult {
                                        turn_gen,
                                        pred,
                                        silence_ms,
                                        partial,
                                    })
                                    .await;
                            });
                        }
                        AsrWorkerEvent::FinalUtterance { utt, client_asr } => {
                            touch_activity(&last_activity);
                            if !client_asr {
                                emit_final_utterance(
                                    &room_name,
                                    &signaling,
                                    &playback,
                                    &session_state,
                                    &active_turn_cancel,
                                    &llm_client,
                                    &user_jwt,
                                    &turn_tx,
                                    &mut active_asr_turn_seq,
                                    utt,
                                )
                                .await;
                            }
                        }
                        AsrWorkerEvent::FrameProcessed {
                            speaking,
                            turn_active,
                            rms,
                            frame_ms,
                            asr_token_confirmed,
                            last_turn_prob,
                            final_utterance,
                            client_asr,
                        } => {
                            let audio_gated = session_state
                                .lock()
                                .map(|s| s.is_pstn_audio_gated())
                                .unwrap_or(false);
                            if audio_gated {
                                continue;
                            }
                            if speaking || final_utterance.is_some() {
                                touch_activity(&last_activity);
                                if speaking {
                                    if let Ok(mut st) = session_state.lock() {
                                        st.remote_speech_started = true;
                                    }
                                }
                            }

                            let state_changed = turn_active != prev_turn_active;
                            if state_changed || last_vad_emit.elapsed() >= Duration::from_millis(100) {
                                prev_turn_active = turn_active;
                                last_vad_emit = Instant::now();
                                signaling
                                    .publish(SignalingPayload::VadState {
                                        speaking: turn_active,
                                        amplitude: rms.clamp(0.0, 1.0),
                                        turn_complete_prob: if turn_active { 0.0 } else { last_turn_prob },
                                    })
                                    .await;
                            }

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
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=soft_pause rms={:.3} asr_token={}",
                                        room_name, tid, rms, asr_token_confirmed
                                    );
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
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=hard_cancel rms={:.3} asr_token={}",
                                        room_name, tid, rms, asr_token_confirmed
                                    );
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
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=resume_playback rms={:.3}",
                                        room_name, tid, rms
                                    );
                                    signaling
                                        .publish(SignalingPayload::ResumePlayback { turn_id: tid })
                                        .await;
                                }
                                BargeInAction::None => {}
                            }

                            if !client_asr {
                                if let Some(utt) = final_utterance {
                                    emit_final_utterance(
                                        &room_name,
                                        &signaling,
                                        &playback,
                                        &session_state,
                                        &active_turn_cancel,
                                        &llm_client,
                                        &user_jwt,
                                        &turn_tx,
                                        &mut active_asr_turn_seq,
                                        utt,
                                    )
                                    .await;
                                }
                            }
                        }
                    }
                }
                maybe_frame = stream.next() => {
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

                    let (client_asr, audio_gated) = session_state
                        .lock()
                        .map(|s| (s.client_asr_active, s.is_pstn_audio_gated()))
                        .unwrap_or((false, false));
                    if audio_gated {
                        continue;
                    }
                    let _ = cmd_tx.try_send(AsrWorkerCmd::Frame {
                        pcm: pcm.to_vec(),
                        frame_ms,
                        client_asr,
                    });
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn emit_final_utterance(
    room_name: &str,
    signaling: &SignalingBus,
    playback: &Arc<PlaybackBuffer>,
    session_state: &Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: &Arc<Mutex<Option<(String, CancellationToken)>>>,
    llm_client: &GatewayLlmClient,
    user_jwt: &str,
    turn_tx: &mpsc::Sender<TurnTrigger>,
    active_asr_turn_seq: &mut u64,
    utt: FinalUtterance,
) {
    let (takeover, thread_id) = {
        let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
        if st.is_pstn_audio_gated() {
            return;
        }
        st.asr_utterance_count = st.asr_utterance_count.saturating_add(1);
        (st.human_takeover, st.thread_id.clone())
    };
    let _ = (playback, active_turn_cancel);
    let tid = format!("asr-{}", *active_asr_turn_seq);
    *active_asr_turn_seq += 1;
    eprintln!(
        "[voice-media] room={} ASR final [engine={} lang={} emotion={} takeover={}]: {:?}",
        room_name, utt.engine, utt.lang, utt.emotion, takeover, utt.text
    );
    signaling
        .publish(SignalingPayload::TranscriptFinal {
            turn_id: tid,
            text: utt.text.clone(),
        })
        .await;
    if takeover {
        let client = llm_client.clone();
        let jwt = user_jwt.to_string();
        let text = utt.text;
        tokio::spawn(async move {
            client
                .commit_voice_turn(&thread_id, &jwt, Some(&text), "", None, 0)
                .await;
        });
    } else {
        let _ = turn_tx
            .send(TurnTrigger::UserUtterance {
                text: utt.text,
                from_client_text_turn: false,
            })
            .await;
    }
}
