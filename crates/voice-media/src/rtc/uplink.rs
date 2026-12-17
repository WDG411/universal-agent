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
use crate::rtc_control::{MutableSessionState, TurnTrigger, UtteranceMetrics};
use crate::signaling::SignalingPayload;
use crate::rtc::uplink_asr::{
    spawn_asr_worker_thread, AsrWorkerCmd, AsrWorkerEvent, BargeInEpisode,
};
use crate::turn::{
    is_backchannel_text, should_swallow_backchannel_final, BargeInAction, BargeInController,
    TurnConfig,
};
use crate::turn_detector::DualTurnDetectorClient;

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

        let turn_cfg = if is_pstn_session {
            TurnConfig::for_pstn()
        } else {
            TurnConfig::default()
        };
        let mut barge_in = BargeInController::new(turn_cfg);
        let mut barge_episode = BargeInEpisode::default();
        let mut last_vad_emit = Instant::now();
        let mut prev_turn_active = false;
        let mut active_asr_turn_seq: u64 = 1;
        // Discard the first 100ms of a freshly subscribed WebRTC uplink track so residual
        // mic-open pops never trigger a false Turn-1 VAD onset, then emit SessionReady once
        // the ASR pipeline is 100% live and no longer dropping frames.
        const INITIAL_TRACK_SETTLE_MS: u32 = 100;
        let mut ingested_ms: u32 = 0;
        let mut session_ready_emitted = false;
        // Lightweight first-5s uplink audio diagnostics (distinguishes zero-PCM capture vs codec/VAD).
        let mut diag_frames: u64 = 0;
        let mut diag_nonzero_frames: u64 = 0;
        let mut diag_peak_rms: f32 = 0.0;
        let mut diag_vad_hits: u64 = 0;
        let mut diag_logged_2s = false;
        let mut diag_logged_5s = false;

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
                            let last_assistant = session_state
                                .lock()
                                .ok()
                                .map(|st| st.last_assistant_text.clone())
                                .filter(|s| !s.trim().is_empty());
                            tokio::spawn(async move {
                                let pred = tokio::select! {
                                    _ = turn_cancel.cancelled() => return,
                                    p = detector.predict_with_context(
                                        &partial,
                                        &pcm_16k,
                                        silence_ms,
                                        last_assistant.as_deref(),
                                    ) => p,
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
                        AsrWorkerEvent::FinalUtterance {
                            utt,
                            metrics,
                            client_asr,
                        } => {
                            touch_activity(&last_activity);
                            if !client_asr {
                                emit_final_utterance(
                                    &room_name,
                                    is_pstn_session,
                                    &signaling,
                                    &playback,
                                    &mut barge_in,
                                    &mut barge_episode,
                                    &session_state,
                                    &active_turn_cancel,
                                    &llm_client,
                                    &user_jwt,
                                    &turn_tx,
                                    &mut active_asr_turn_seq,
                                    utt,
                                    metrics,
                                )
                                .await;
                            }
                        }
                        AsrWorkerEvent::FrameProcessed {
                            speaking,
                            turn_active,
                            rms,
                            frame_ms,
                            partial,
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
                            if speaking {
                                diag_vad_hits = diag_vad_hits.saturating_add(1);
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

                            barge_episode.observe_partial(partial.as_deref());
                            let asr_token_confirmed = partial.is_some();

                            let barge_action = barge_in.on_frame_with_rms(
                                frame_ms,
                                speaking,
                                rms,
                                partial.as_deref(),
                            );
                            let mut discard_echo_final = false;
                            match barge_action {
                                BargeInAction::SoftPause { fade_out_ms } => {
                                    playback.soft_pause(fade_out_ms);
                                    let tid = active_turn_cancel
                                        .lock()
                                        .ok()
                                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                                        .unwrap_or_default();
                                    barge_episode.start(tid.clone(), partial.as_deref());
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=soft_pause rms={:.3} partial={:?}",
                                        room_name, tid, rms, partial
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
                                    let outcome = if partial
                                        .as_deref()
                                        .is_some_and(|p| !is_backchannel_text(p))
                                    {
                                        "hard_cancel_real_speech"
                                    } else {
                                        "hard_cancel_high_energy"
                                    };
                                    barge_episode.finish_and_emit(
                                        &room_name,
                                        &tid,
                                        is_pstn_session,
                                        outcome,
                                        None,
                                    );
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=hard_cancel outcome={} rms={:.3} asr_token={} partial={:?}",
                                        room_name, tid, outcome, rms, asr_token_confirmed, partial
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
                                    discard_echo_final = true;
                                    // Flush buffered speaker echo / non-speech burst from ASR pipeline
                                    // so residual bleed never commits to SenseVoice as a fake user turn.
                                    let _ = cmd_tx.try_send(AsrWorkerCmd::ResetPlaybackEcho);
                                    let tid = active_turn_cancel
                                        .lock()
                                        .ok()
                                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                                        .unwrap_or_default();
                                    let outcome = if barge_episode.saw_backchannel {
                                        "backchannel_resumed"
                                    } else {
                                        "noise_resumed"
                                    };
                                    barge_episode.finish_and_emit(
                                        &room_name,
                                        &tid,
                                        is_pstn_session,
                                        outcome,
                                        None,
                                    );
                                    eprintln!(
                                        "[voice-media][barge-in] room={} turn={} action=resume_playback outcome={} rms={:.3}",
                                        room_name, tid, outcome, rms
                                    );
                                    signaling
                                        .publish(SignalingPayload::ResumePlayback { turn_id: tid })
                                        .await;
                                }
                                BargeInAction::None => {}
                            }

                            if !client_asr && !discard_echo_final {
                                if let Some((utt, metrics)) = final_utterance {
                                    emit_final_utterance(
                                        &room_name,
                                        is_pstn_session,
                                        &signaling,
                                        &playback,
                                        &mut barge_in,
                                        &mut barge_episode,
                                        &session_state,
                                        &active_turn_cancel,
                                        &llm_client,
                                        &user_jwt,
                                        &turn_tx,
                                        &mut active_asr_turn_seq,
                                        utt,
                                        metrics,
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
                    let prev_ingested_ms = ingested_ms;
                    ingested_ms = ingested_ms.saturating_add(frame_ms);
                    if !diag_logged_5s {
                        diag_frames = diag_frames.saturating_add(1);
                        let frame_rms = compute_rms(pcm);
                        if frame_rms > 0.0 {
                            diag_nonzero_frames = diag_nonzero_frames.saturating_add(1);
                            if frame_rms > diag_peak_rms {
                                diag_peak_rms = frame_rms;
                            }
                        }
                        if !diag_logged_2s && ingested_ms >= 2_000 {
                            diag_logged_2s = true;
                            eprintln!(
                                "[voice-media] room={} uplink_diag elapsed_ms={} frames={} nonzero={} peak_rms={:.4} vad_hits={}",
                                room_name, ingested_ms, diag_frames, diag_nonzero_frames, diag_peak_rms, diag_vad_hits
                            );
                        } else if ingested_ms >= 5_000 {
                            diag_logged_5s = true;
                            eprintln!(
                                "[voice-media] room={} uplink_diag elapsed_ms={} frames={} nonzero={} peak_rms={:.4} vad_hits={}",
                                room_name, ingested_ms, diag_frames, diag_nonzero_frames, diag_peak_rms, diag_vad_hits
                            );
                        }
                    }
                    if prev_ingested_ms < INITIAL_TRACK_SETTLE_MS {
                        if ingested_ms >= INITIAL_TRACK_SETTLE_MS && !session_ready_emitted {
                            session_ready_emitted = true;
                            signaling
                                .publish(SignalingPayload::SessionReady {
                                    session_id: session_id.clone(),
                                    output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                                })
                                .await;
                            eprintln!(
                                "[voice-media] room={} uplink settle complete ({}ms, frames={} nonzero={} peak_rms={:.4}), SessionReady emitted",
                                room_name, ingested_ms, diag_frames, diag_nonzero_frames, diag_peak_rms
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
                    let playback_active = playback.is_speaking() || playback.is_soft_paused();
                    let _ = cmd_tx.try_send(AsrWorkerCmd::Frame {
                        pcm: pcm.to_vec(),
                        frame_ms,
                        client_asr,
                        playback_active,
                    });
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn emit_final_utterance(
    room_name: &str,
    is_pstn_session: bool,
    signaling: &SignalingBus,
    playback: &Arc<PlaybackBuffer>,
    barge_in: &mut BargeInController,
    barge_episode: &mut BargeInEpisode,
    session_state: &Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: &Arc<Mutex<Option<(String, CancellationToken)>>>,
    llm_client: &GatewayLlmClient,
    user_jwt: &str,
    turn_tx: &mpsc::Sender<TurnTrigger>,
    active_asr_turn_seq: &mut u64,
    utt: FinalUtterance,
    metrics: UtteranceMetrics,
) {
    // Dual-end backchannel guard: ONLY swallow pure backchannels (e.g. "好的/明白/嗯嗯")
    // while the assistant is actively speaking or soft-paused, preventing serialized
    // turn_executor from killing the ongoing reply. Idle-state answers (incl. PSTN) pass through.
    let playback_active = playback.is_speaking() || playback.is_soft_paused();
    if should_swallow_backchannel_final(&utt.text, playback_active) {
        let tid = active_turn_cancel
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
            .unwrap_or_default();
        if playback.is_soft_paused() {
            barge_in.force_resume();
            playback.resume();
            signaling
                .publish(SignalingPayload::ResumePlayback {
                    turn_id: tid.clone(),
                })
                .await;
        }
        eprintln!(
            "[voice-media][barge-in] room={} turn={} swallowed backchannel final={:?} (playback_active=true)",
            room_name, tid, utt.text
        );
        barge_episode.finish_and_emit(
            room_name,
            &tid,
            is_pstn_session,
            "backchannel_final_swallowed",
            Some(utt.text),
        );
        return;
    }

    let (takeover, thread_id) = {
        let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
        if st.is_pstn_audio_gated() {
            return;
        }
        st.asr_utterance_count = st.asr_utterance_count.saturating_add(1);
        (st.human_takeover, st.thread_id.clone())
    };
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
                metrics: Some(metrics),
            })
            .await;
    }
}
