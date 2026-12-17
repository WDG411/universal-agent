//! Dedicated OS-thread ONNX ASR/VAD worker & barge-in episode tracker for uplink audio.

use std::time::Instant;

use tokio::sync::mpsc;

use crate::asr_pipeline::{AsrPipelineFactory, FinalUtterance};
use crate::audio::compute_rms;
use crate::rtc_control::UtteranceMetrics;
use crate::timeline::{emit_timeline_jsonl, now_unix_ms, BargeInTimelineRecord};
use crate::turn::{is_backchannel_text, DEFAULT_ECHO_RMS_FLOOR, DEFAULT_PSTN_ECHO_RMS_FLOOR};
use crate::turn_detector::{
    map_turn_prob_to_silence_decision, TurnPrediction, TurnSilenceDecision,
    MAX_TURN_AUDIO_SAMPLES_16K,
};

pub(crate) enum AsrWorkerCmd {
    Frame {
        pcm: Vec<i16>,
        frame_ms: u32,
        client_asr: bool,
        playback_active: bool,
    },
    /// Discards buffered speaker echo / non-speech burst after a false-alarm SoftPause resumes.
    ResetPlaybackEcho,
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

pub(crate) enum AsrWorkerEvent {
    FrameProcessed {
        speaking: bool,
        turn_active: bool,
        rms: f32,
        frame_ms: u32,
        partial: Option<String>,
        last_turn_prob: f32,
        final_utterance: Option<(FinalUtterance, UtteranceMetrics)>,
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
        metrics: UtteranceMetrics,
        client_asr: bool,
    },
}

/// Tracks telemetry for a single active `SoftPause` episode to measure
/// `soft_pause_to_first_partial_ms` and classify barge-in outcomes in JSONL logs.
#[derive(Debug, Default)]
pub(crate) struct BargeInEpisode {
    pub(crate) started_at: Option<Instant>,
    pub(crate) turn_id: String,
    pub(crate) first_partial_ms: Option<u32>,
    pub(crate) last_partial: String,
    pub(crate) saw_backchannel: bool,
}

impl BargeInEpisode {
    pub(crate) fn start(&mut self, turn_id: String, partial: Option<&str>) {
        self.started_at = Some(Instant::now());
        self.turn_id = turn_id;
        self.first_partial_ms = None;
        self.last_partial.clear();
        self.saw_backchannel = false;
        self.observe_partial(partial);
    }

    pub(crate) fn observe_partial(&mut self, partial: Option<&str>) {
        let Some(started) = self.started_at else {
            return;
        };
        let Some(p) = partial.map(str::trim).filter(|s| !s.is_empty()) else {
            return;
        };
        if self.first_partial_ms.is_none() {
            self.first_partial_ms = Some(started.elapsed().as_millis() as u32);
        }
        self.last_partial.clear();
        self.last_partial.push_str(p);
        if is_backchannel_text(p) {
            self.saw_backchannel = true;
        }
    }

    pub(crate) fn finish_and_emit(
        &mut self,
        room_name: &str,
        fallback_turn_id: &str,
        is_pstn: bool,
        barge_in_outcome: &'static str,
        final_text: Option<String>,
    ) {
        let duration_ms = self
            .started_at
            .take()
            .map(|s| s.elapsed().as_millis() as u32)
            .unwrap_or(0);
        let turn_id = if self.turn_id.is_empty() {
            fallback_turn_id.to_string()
        } else {
            std::mem::take(&mut self.turn_id)
        };
        let partial = std::mem::take(&mut self.last_partial);
        let first_partial_ms = self.first_partial_ms.take();
        self.saw_backchannel = false;

        emit_timeline_jsonl(&BargeInTimelineRecord {
            ts_ms: now_unix_ms(),
            kind: "barge_in",
            room: room_name.to_string(),
            turn_id,
            is_pstn,
            barge_in_outcome,
            soft_pause_to_first_partial_ms: first_partial_ms,
            soft_pause_duration_ms: duration_ms,
            partial,
            final_text,
        });
    }
}

pub(crate) fn build_utterance_metrics(
    utt: &FinalUtterance,
    last_pred: Option<&(f32, String, f32)>,
) -> UtteranceMetrics {
    UtteranceMetrics {
        vad_speech_ms: Some(utt.speech_ms),
        sensevoice_ms: utt.sensevoice_ms,
        turn_pred_prob: last_pred.map(|p| p.0),
        turn_pred_mode: last_pred.map(|p| p.1.clone()),
        turn_pred_lat_ms: last_pred.map(|p| p.2),
    }
}

pub(crate) fn spawn_asr_worker_thread(
    room_name: String,
    asr_factory: AsrPipelineFactory,
    requested_mode: Option<crate::asr_pipeline::AsrMode>,
    is_pstn_session: bool,
    neural_turn_configured: bool,
    mut cmd_rx: mpsc::Receiver<AsrWorkerCmd>,
    evt_tx: mpsc::Sender<AsrWorkerEvent>,
) {
    let builder = std::thread::Builder::new().name("voice-uplink-asr".to_string());
    let spawn_res = builder.spawn(move || {
        let mut pipeline = asr_factory.create_session(requested_mode);
        pipeline.set_silence_ceiling_ms(520);
        pipeline.set_allow_short_backchannels(is_pstn_session);
        eprintln!(
            "[voice-media] room={} uplink ASR worker thread active (mode={}, vad={}, denoiser={}, streaming_asr={}, sensevoice={}, neural_turn={})",
            room_name,
            pipeline.mode().as_str(),
            asr_factory.vad_name(),
            asr_factory.denoiser_name(),
            asr_factory.streaming_asr_ready(),
            asr_factory.sensevoice_ready(),
            neural_turn_configured,
        );

        let echo_rms_floor = if is_pstn_session {
            DEFAULT_PSTN_ECHO_RMS_FLOOR
        } else {
            DEFAULT_ECHO_RMS_FLOOR
        };
        let mut turn_gen: u64 = 1;
        let mut turn_check_fired = false;
        let mut last_turn_prob: f32 = 0.0;
        let mut last_turn_pred: Option<(f32, String, f32)> = None;

        while let Some(cmd) = cmd_rx.blocking_recv() {
            match cmd {
                AsrWorkerCmd::Frame {
                    pcm,
                    frame_ms,
                    client_asr,
                    playback_active,
                } => {
                    let rms = compute_rms(&pcm);
                    let existing_partial = pipeline.current_partial().trim();
                    let has_real_speech_partial =
                        !existing_partial.is_empty() && !is_backchannel_text(existing_partial);
                    // Suppress low-energy speaker bleed during active assistant playback before it
                    // enters Silero VAD / utterance_pcm. Once speech has already started
                    // (`pipeline.in_speech()`), keep feeding frames so brief 20-60ms syllable
                    // dips are not truncated mid-word.
                    if playback_active
                        && !client_asr
                        && rms < echo_rms_floor
                        && !pipeline.in_speech()
                        && !has_real_speech_partial
                    {
                        if evt_tx
                            .blocking_send(AsrWorkerEvent::FrameProcessed {
                                speaking: false,
                                turn_active: false,
                                rms,
                                frame_ms,
                                partial: None,
                                last_turn_prob,
                                final_utterance: None,
                                client_asr,
                            })
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    let pipe_res = pipeline.push_frame(&pcm, frame_ms);
                    let speaking = pipe_res.is_speech;
                    // Keep the latest streaming partial visible across frames while in_speech
                    // so BargeInController maintains backchannel state even on silent-delta frames.
                    let partial = if pipeline.in_speech() {
                        let cur = pipeline.current_partial().trim();
                        if !cur.is_empty() {
                            Some(cur.to_string())
                        } else {
                            pipe_res
                                .partial
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                        }
                    } else {
                        None
                    };

                    if speaking {
                        turn_gen = turn_gen.wrapping_add(1);
                        turn_check_fired = false;
                        last_turn_prob = 0.0;
                        last_turn_pred = None;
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
                        let partial_for_pred = pipeline.current_partial().to_string();
                        let pcm_16k = pipeline.recent_pcm_16k(MAX_TURN_AUDIO_SAMPLES_16K).to_vec();
                        let silence_ms = pipeline.silence_ms();
                        let _ = evt_tx.blocking_send(AsrWorkerEvent::RequestTurnPredict {
                            turn_gen,
                            partial: partial_for_pred,
                            pcm_16k,
                            silence_ms,
                        });
                    }

                    let final_with_metrics = pipe_res.final_utterance.map(|utt| {
                        let m = build_utterance_metrics(&utt, last_turn_pred.as_ref());
                        last_turn_pred = None;
                        (utt, m)
                    });

                    let turn_active = pipeline.is_turn_active();
                    if evt_tx
                        .blocking_send(AsrWorkerEvent::FrameProcessed {
                            speaking,
                            turn_active,
                            rms,
                            frame_ms,
                            partial,
                            last_turn_prob,
                            final_utterance: final_with_metrics,
                            client_asr,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                AsrWorkerCmd::ResetPlaybackEcho => {
                    turn_gen = turn_gen.wrapping_add(1);
                    turn_check_fired = false;
                    last_turn_prob = 0.0;
                    last_turn_pred = None;
                    pipeline.reset();
                    pipeline.set_silence_ceiling_ms(520);
                }
                AsrWorkerCmd::Flush { client_asr } => {
                    turn_gen = turn_gen.wrapping_add(1);
                    turn_check_fired = false;
                    pipeline.set_silence_ceiling_ms(520);
                    if let Some(utt) = pipeline.flush() {
                        last_turn_prob = 1.0;
                        let metrics = build_utterance_metrics(&utt, last_turn_pred.as_ref());
                        last_turn_pred = None;
                        if evt_tx
                            .blocking_send(AsrWorkerEvent::FinalUtterance {
                                utt,
                                metrics,
                                client_asr,
                            })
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
                    last_turn_pred = Some((pred.probability, pred.mode.clone(), pred.latency_ms));
                    match map_turn_prob_to_silence_decision(pred.probability, is_pstn_session) {
                        TurnSilenceDecision::CommitNow => {
                            eprintln!(
                                "[voice-media] room={} dual-turn EARLY COMMIT prob={:.2} (audio={:?} text={:?} mode={} ctx={} lat={:.1}ms silence={}ms) partial={:?}",
                                room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.context_turns, pred.latency_ms, silence_ms, partial
                            );
                            let utt = pipeline.commit_now();
                            turn_gen = turn_gen.wrapping_add(1);
                            turn_check_fired = false;
                            pipeline.set_silence_ceiling_ms(520);
                            if let Some(utt) = utt {
                                let metrics = build_utterance_metrics(&utt, last_turn_pred.as_ref());
                                last_turn_pred = None;
                                if evt_tx
                                    .blocking_send(AsrWorkerEvent::FinalUtterance {
                                        utt,
                                        metrics,
                                        client_asr: false,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                        TurnSilenceDecision::HoldCeilingMs(ceiling_ms) => {
                            eprintln!(
                                "[voice-media] room={} dual-turn HOLD prob={:.2} (audio={:?} text={:?} mode={} ctx={} lat={:.1}ms silence={}ms) -> ceiling={}ms partial={:?}",
                                room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.context_turns, pred.latency_ms, silence_ms, ceiling_ms, partial
                            );
                            pipeline.set_silence_ceiling_ms(ceiling_ms);
                        }
                    }
                }
            }
        }
    });
    if let Err(err) = spawn_res {
        eprintln!("[voice-media] failed to spawn uplink ASR worker thread: {}", err);
    }
}

