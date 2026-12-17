//! Strictly serialized assistant turn executor (`GatewayLlmClient` -> `TtsClient`).
//!
//! Guarantees that before any new turn starts:
//! 1. The previous turn's `CancellationToken` is cancelled.
//! 2. The previous turn's `JoinHandle` is awaited to full exit (settling & committing its
//!    exact played/truncated assistant reply before counters are reset, preventing old/new
//!    `tts_task` interleaving or audio crosstalk).
//! 3. `PlaybackBuffer::begin_turn()` resets the playout queue and per-turn sample counters cleanly.

mod runners;
mod settlement;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::playback::PlaybackBuffer;
use crate::pstn_policy::merge_whisper_hints_into_prompt;
use crate::rtc::registry::VoiceEngine;
use crate::rtc::room_session::touch_activity;
use crate::rtc::SignalingBus;
use crate::rtc_control::{MutableSessionState, TurnTrigger};
use crate::signaling::SignalingPayload;

use runners::{execute_voice_turn, ActiveTurnCleanupGuard, VoiceTurnRequest};
pub(crate) use settlement::{is_pstn_pickup_greeting, TurnMode};
#[cfg(test)]
pub(crate) use settlement::resolve_turn_settlement;

/// Dependencies bundled for `spawn_turn_executor`.
pub(crate) struct TurnExecutorDeps {
    pub room_name: String,
    pub engine: VoiceEngine,
    pub signaling: SignalingBus,
    pub playback: Arc<PlaybackBuffer>,
    pub session_state: Arc<Mutex<MutableSessionState>>,
    pub active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    pub last_activity: Arc<Mutex<Instant>>,
    pub user_jwt: String,
    pub turn_rx: mpsc::Receiver<TurnTrigger>,
    pub session_cancel: CancellationToken,
}


pub(crate) fn spawn_turn_executor(deps: TurnExecutorDeps) -> tokio::task::JoinHandle<()> {
    let TurnExecutorDeps {
        room_name,
        engine,
        signaling,
        playback,
        session_state,
        active_turn_cancel,
        last_activity,
        user_jwt,
        mut turn_rx,
        session_cancel,
    } = deps;

    tokio::spawn(async move {
        let mut turn_counter: u64 = 1;
        let mut valid_user_turns: u64 = 0;
        let mut opening_delivered = false;
        let mut active_turn_handle: Option<tokio::task::JoinHandle<()>> = None;

        while let Some(trigger) = tokio::select! {
            _ = session_cancel.cancelled() => None,
            item = turn_rx.recv() => item,
        } {
            touch_activity(&last_activity);

            let mode = match trigger {
                TurnTrigger::UserUtterance {
                    text,
                    from_client_text_turn,
                    metrics,
                } => {
                    let cleaned = text.trim().to_string();
                    if cleaned.is_empty() {
                        continue;
                    }
                    let (is_pstn_call, sys_override, configured_opening, skip) = {
                        let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.human_takeover || st.is_pstn_audio_gated() {
                            (
                                st.is_pstn_call(),
                                st.system_prompt_override.clone(),
                                st.opening_line.clone(),
                                true,
                            )
                        } else {
                            if from_client_text_turn {
                                st.client_asr_active = true;
                            }
                            let dup = st.last_turn_text == cleaned
                                && st.last_turn_at.elapsed() < Duration::from_secs(3);
                            let hints = if !dup {
                                st.last_turn_text = cleaned.clone();
                                st.last_turn_at = Instant::now();
                                st.opening_fired = true;
                                std::mem::take(&mut st.pending_whisper_hints)
                            } else {
                                Vec::new()
                            };
                            let prompt =
                                merge_whisper_hints_into_prompt(st.system_prompt_override.clone(), &hints);
                            (
                                st.is_pstn_call(),
                                prompt,
                                st.opening_line.clone(),
                                dup,
                            )
                        }
                    };
                    if skip {
                        continue;
                    }
                    // If outbound PSTN call has an explicit opening_line that hasn't been spoken yet,
                    // and the callee's first sound is just a pickup "喂/嗯/你好/Yeah", deliver the
                    // configured opening line verbatim instead of discarding it.
                    if is_pstn_call
                        && valid_user_turns == 0
                        && !opening_delivered
                        && !from_client_text_turn
                        && is_pstn_pickup_greeting(&cleaned)
                    {
                        if let Some(opening_text) = configured_opening
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                        {
                            opening_delivered = true;
                            valid_user_turns += 1;
                            TurnMode::DirectOpening {
                                opening_text,
                                is_pstn_call: true,
                            }
                        } else {
                            valid_user_turns += 1;
                            TurnMode::Chat {
                                user_text: cleaned,
                                is_first_valid_turn: valid_user_turns == 1,
                                is_pstn_call,
                                system_prompt_override: sys_override,
                                metrics,
                            }
                        }
                    } else {
                        valid_user_turns += 1;
                        TurnMode::Chat {
                            user_text: cleaned,
                            is_first_valid_turn: valid_user_turns == 1,
                            is_pstn_call,
                            system_prompt_override: sys_override,
                            metrics,
                        }
                    }
                }
                TurnTrigger::OpeningLine { text } => {
                    let cleaned = text.trim().to_string();
                    if cleaned.is_empty() {
                        continue;
                    }
                    let (blocked, is_pstn_call) = session_state
                        .lock()
                        .map(|s| {
                            (
                                s.human_takeover || s.is_pstn_audio_gated(),
                                s.is_pstn_call(),
                            )
                        })
                        .unwrap_or((false, false));
                    if blocked || valid_user_turns > 0 || opening_delivered {
                        continue;
                    }
                    opening_delivered = true;
                    TurnMode::DirectOpening {
                        opening_text: cleaned,
                        is_pstn_call,
                    }
                }
                TurnTrigger::WhisperSpeakNow { hint } => {
                    let (is_pstn_call, prompt, blocked) = {
                        let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.human_takeover || st.is_pstn_audio_gated() {
                            (st.is_pstn_call(), None, true)
                        } else {
                            let mut hints = std::mem::take(&mut st.pending_whisper_hints);
                            if !hints.iter().any(|h| h == &hint) {
                                hints.push(hint.clone());
                            }
                            st.opening_fired = true;
                            (
                                st.is_pstn_call(),
                                merge_whisper_hints_into_prompt(
                                    st.system_prompt_override.clone(),
                                    &hints,
                                ),
                                false,
                            )
                        }
                    };
                    if blocked {
                        continue;
                    }
                    TurnMode::Chat {
                        user_text: "（对方正在等待你继续发言，请直接按机主刚刚给的耳语指示自然说出一句第一人称口语）".to_string(),
                        is_first_valid_turn: false,
                        is_pstn_call,
                        system_prompt_override: prompt,
                        metrics: None,
                    }
                }
            };

            let turn_id = format!("t-{}", turn_counter);
            turn_counter += 1;

            let this_cancel = session_cancel.child_token();
            {
                let mut guard = active_turn_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some((_, prev)) = guard.replace((turn_id.clone(), this_cancel.clone())) {
                    prev.cancel();
                }
            }
            if let Some(prev_handle) = active_turn_handle.take() {
                let _ = prev_handle.await;
            }
            // Reset per-turn sample counters strictly AFTER previous turn has settled its snapshot.
            playback.begin_turn();

            let (thread_id, voice_id, speed, models, kb_ids) = {
                let st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.thread_id.clone(),
                    st.voice_id.clone(),
                    st.speed,
                    st.models.clone(),
                    st.kb_ids.clone(),
                )
            };

            let eng = engine.clone();
            let sig = signaling.clone();
            let tid = turn_id.clone();
            let active_ref = active_turn_cancel.clone();
            let req = VoiceTurnRequest {
                room_name: room_name.clone(),
                signaling: signaling.clone(),
                playback: playback.clone(),
                session_state: session_state.clone(),
                turn_id: turn_id.clone(),
                mode,
                thread_id,
                voice_id,
                speed,
                models,
                kb_ids,
                user_jwt: user_jwt.clone(),
                cancel: this_cancel.clone(),
            };
            active_turn_handle = Some(tokio::spawn(async move {
                let _cleanup = ActiveTurnCleanupGuard {
                    active_turn_cancel: active_ref,
                    turn_id: tid.clone(),
                };
                if let Err(err) = execute_voice_turn(&eng, req).await {
                    if !this_cancel.is_cancelled() {
                        eprintln!("[voice-media] turn={} failed: {}", tid, err);
                        sig.publish(SignalingPayload::Error {
                            code: "VOICE_TURN_ERROR".to_string(),
                            message: err,
                        })
                        .await;
                    }
                }
            }));
        }

        if let Some(handle) = active_turn_handle.take() {
            handle.abort();
        }
    })
}

