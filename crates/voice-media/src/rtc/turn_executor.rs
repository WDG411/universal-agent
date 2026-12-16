//! Strictly serialized assistant turn executor (`GatewayLlmClient` -> `TtsClient`).
//!
//! Guarantees that before any new turn starts:
//! 1. The previous turn's `CancellationToken` is cancelled.
//! 2. The previous turn's `JoinHandle` is awaited to full exit (preventing old/new `tts_task`
//!    interleaving or audio crosstalk).
//! 3. `PlaybackBuffer::clear_and_resume()` resets the playout queue cleanly.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::control_tags::PstnControlTag;
use crate::greeting::is_pure_greeting;
use crate::llm_client::ChatTurnRequest;
use crate::playback::PlaybackBuffer;
use crate::pstn_policy::{merge_whisper_hints_into_prompt, resolve_end_call_reason};
use crate::rtc::registry::VoiceEngine;
use crate::rtc::room_session::touch_activity;
use crate::rtc::SignalingBus;
use crate::rtc_control::{MutableSessionState, TurnTrigger};
use crate::signaling::{ClientControlCommand, SignalingPayload};
use crate::tts_client::{clean_text_for_tts, resolve_voice_route, TtsVoiceRoute};

/// Dependencies bundled for `spawn_turn_executor`.
pub(crate) struct TurnExecutorDeps {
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

enum TurnMode {
    Chat {
        user_text: String,
        is_first_valid_turn: bool,
        is_pstn_call: bool,
        system_prompt_override: Option<String>,
    },
    DirectOpening {
        opening_text: String,
    },
}

/// Self-contained parameters for a single voice assistant turn.
struct VoiceTurnRequest {
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    turn_id: String,
    mode: TurnMode,
    thread_id: String,
    voice_id: String,
    speed: f32,
    models: serde_json::Map<String, serde_json::Value>,
    kb_ids: Vec<String>,
    user_jwt: String,
    cancel: CancellationToken,
}

/// RAII guard clearing `active_turn_cancel` when a turn finishes (only if it still holds this `turn_id`).
struct ActiveTurnCleanupGuard {
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_id: String,
}

impl Drop for ActiveTurnCleanupGuard {
    fn drop(&mut self) {
        let mut guard = self
            .active_turn_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard
            .as_ref()
            .is_some_and(|(id, _)| id == &self.turn_id)
        {
            *guard = None;
        }
    }
}

pub(crate) fn spawn_turn_executor(deps: TurnExecutorDeps) -> tokio::task::JoinHandle<()> {
    let TurnExecutorDeps {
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
                } => {
                    let cleaned = text.trim().to_string();
                    if cleaned.is_empty() {
                        continue;
                    }
                    let (is_pstn_call, sys_override, skip) = {
                        let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.human_takeover || st.is_pstn_audio_gated() {
                            (st.is_pstn_call(), st.system_prompt_override.clone(), true)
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
                            (st.is_pstn_call(), prompt, dup)
                        }
                    };
                    if skip {
                        continue;
                    }
                    valid_user_turns += 1;
                    TurnMode::Chat {
                        user_text: cleaned,
                        is_first_valid_turn: valid_user_turns == 1,
                        is_pstn_call,
                        system_prompt_override: sys_override,
                    }
                }
                TurnTrigger::OpeningLine { text } => {
                    let cleaned = text.trim().to_string();
                    if cleaned.is_empty() {
                        continue;
                    }
                    let blocked = session_state
                        .lock()
                        .map(|s| s.human_takeover || s.is_pstn_audio_gated() || s.remote_speech_started)
                        .unwrap_or(false);
                    if blocked || valid_user_turns > 0 {
                        continue;
                    }
                    TurnMode::DirectOpening {
                        opening_text: cleaned,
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
            playback.clear_and_resume();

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
                signaling: signaling.clone(),
                playback: playback.clone(),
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

async fn drain_playback_until_done(playback: &PlaybackBuffer, cancel: &CancellationToken) {
    while !cancel.is_cancelled() && playback.pending_samples() > 0 {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
        }
    }
}

/// First valid user turn pure greeting fast-path: strictly disabled in PSTN outbound/inbound
/// mode so callee greetings like "喂？你好" always go through the PSTN task prompt.
async fn try_greeting_fast_path(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    user_text: &str,
    is_first_valid_turn: bool,
    is_pstn_call: bool,
    system_prompt_override: Option<String>,
    turn_start: Instant,
) -> bool {
    if is_pstn_call || !is_first_valid_turn || !is_pure_greeting(user_text) {
        return false;
    }
    let Some(cached) = engine.greeting_cache.pick(&req.voice_id, req.speed) else {
        return false;
    };

    let ttfa_ms = turn_start.elapsed().as_millis().max(1) as u32;
    req.playback.push_pcm24k(&cached.pcm_24k);
    req.signaling
        .publish(SignalingPayload::AssistantToken {
            turn_id: req.turn_id.clone(),
            text: cached.text.clone(),
        })
        .await;

    let commit_engine = engine.clone();
    let commit_client = engine.llm_client.clone();
    let commit_thread = req.thread_id.clone();
    let commit_jwt = req.user_jwt.clone();
    let commit_user = user_text.to_string();
    let commit_reply = cached.text.clone();
    let commit_voice = req.voice_id.clone();
    let commit_models = req.models.clone();
    tokio::spawn(async move {
        commit_client
            .commit_voice_turn(
                &commit_thread,
                &commit_jwt,
                Some(&commit_user),
                &commit_reply,
                None,
                0,
            )
            .await;
        commit_engine.spawn_session_warmup(
            "greeting_fast_path",
            commit_thread,
            commit_jwt,
            commit_voice,
            commit_models,
            system_prompt_override,
        );
    });

    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;
    if !req.cancel.is_cancelled() {
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        eprintln!(
            "[voice-media] turn={} GREETING_FAST_PATH done ttfa_ms={} e2e_ms={} reply={:?}",
            req.turn_id, ttfa_ms, e2e_ms, cached.text
        );
        req.signaling
            .publish(SignalingPayload::TurnDone {
                turn_id: req.turn_id.clone(),
                ttfa_ms,
                e2e_ms,
            })
            .await;
    }
    true
}

struct TtsTaskPipeline {
    clause_tx: Option<mpsc::Sender<String>>,
    bistream_tx: Option<mpsc::Sender<String>>,
    tts_cancel: CancellationToken,
    tts_task: tokio::task::JoinHandle<()>,
}

fn spawn_tts_synthesis_task(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    turn_start: Instant,
    first_audio_ms: Arc<AtomicU64>,
) -> TtsTaskPipeline {
    let is_local_bistream = matches!(
        resolve_voice_route(&req.voice_id),
        TtsVoiceRoute::CosyVoice2 { .. }
    );

    let (clause_tx, clause_rx) = if is_local_bistream {
        (None, None)
    } else {
        let (tx, rx) = mpsc::channel::<String>(32);
        (Some(tx), Some(rx))
    };
    let (bistream_tx, bistream_rx) = if is_local_bistream {
        let (tx, rx) = mpsc::channel::<String>(128);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let tts_client = engine.tts_client.clone();
    let tts_voice = req.voice_id.clone();
    let speed = req.speed;
    let tts_playback = req.playback.clone();
    let tts_cancel = req.cancel.child_token();
    let tts_cancel_task = tts_cancel.clone();
    let tts_turn_id = req.turn_id.clone();

    let tts_task = tokio::spawn(async move {
        if let Some(text_rx) = bistream_rx {
            if let Err(err) = tts_client
                .stream_bistream(
                    &tts_voice,
                    speed,
                    text_rx,
                    tts_playback.as_ref(),
                    &tts_cancel_task,
                    turn_start,
                    &first_audio_ms,
                )
                .await
            {
                if !tts_cancel_task.is_cancelled() {
                    eprintln!(
                        "[voice-media] turn={} local bistream tts failed: {}",
                        tts_turn_id, err
                    );
                }
            }
            return;
        }
        let Some(mut clause_rx) = clause_rx else {
            return;
        };
        while let Some(clause) = tokio::select! {
            _ = tts_cancel_task.cancelled() => None,
            c = clause_rx.recv() => c,
        } {
            let spoken = clean_text_for_tts(&clause);
            if spoken.is_empty() {
                continue;
            }
            if let Err(err) = tts_client
                .stream_clause(
                    &tts_voice,
                    speed,
                    &spoken,
                    tts_playback.as_ref(),
                    &tts_cancel_task,
                    turn_start,
                    &first_audio_ms,
                )
                .await
            {
                if !tts_cancel_task.is_cancelled() {
                    eprintln!(
                        "[voice-media] turn={} tts clause failed: {}",
                        tts_turn_id, err
                    );
                }
                break;
            }
        }
    });

    TtsTaskPipeline {
        clause_tx,
        bistream_tx,
        tts_cancel,
        tts_task,
    }
}

async fn execute_direct_opening(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    opening_text: &str,
    turn_start: Instant,
) -> Result<(), String> {
    let first_audio_ms = Arc::new(AtomicU64::new(0));
    engine.cancel_in_flight_warmup();
    let TtsTaskPipeline {
        clause_tx,
        bistream_tx,
        tts_cancel: _,
        tts_task,
    } = spawn_tts_synthesis_task(engine, req, turn_start, first_audio_ms.clone());

    if let Some(ref tx) = bistream_tx {
        let _ = tx.send(opening_text.to_string()).await;
    }
    if let Some(ref tx) = clause_tx {
        let _ = tx.send(opening_text.to_string()).await;
    }
    drop(bistream_tx);
    drop(clause_tx);

    req.signaling
        .publish(SignalingPayload::AssistantToken {
            turn_id: req.turn_id.clone(),
            text: opening_text.to_string(),
        })
        .await;

    let _ = tts_task.await;
    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;

    if !req.cancel.is_cancelled() {
        let client = engine.llm_client.clone();
        let thread_id = req.thread_id.clone();
        let jwt = req.user_jwt.clone();
        let reply = opening_text.to_string();
        tokio::spawn(async move {
            client
                .commit_voice_turn(&thread_id, &jwt, None, &reply, None, 0)
                .await;
        });
        let ttfa_ms = first_audio_ms.load(Ordering::Relaxed) as u32;
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        req.signaling
            .publish(SignalingPayload::TurnDone {
                turn_id: req.turn_id.clone(),
                ttfa_ms,
                e2e_ms,
            })
            .await;
    }
    Ok(())
}

async fn execute_voice_turn(engine: &VoiceEngine, req: VoiceTurnRequest) -> Result<(), String> {
    let turn_start = Instant::now();
    req.signaling
        .publish(SignalingPayload::TurnStart {
            turn_id: req.turn_id.clone(),
        })
        .await;

    let (user_text, is_first_valid_turn, is_pstn_call, system_prompt_override) = match &req.mode {
        TurnMode::DirectOpening { opening_text } => {
            eprintln!(
                "[voice-media] turn={} PSTN opening thread={} voice={} text={:?}",
                req.turn_id, req.thread_id, req.voice_id, opening_text
            );
            return execute_direct_opening(engine, &req, opening_text, turn_start).await;
        }
        TurnMode::Chat {
            user_text,
            is_first_valid_turn,
            is_pstn_call,
            system_prompt_override,
        } => (
            user_text.clone(),
            *is_first_valid_turn,
            *is_pstn_call,
            system_prompt_override.clone(),
        ),
    };

    let first_llm_ms = Arc::new(AtomicU64::new(0));
    let first_audio_ms = Arc::new(AtomicU64::new(0));
    eprintln!(
        "[voice-media] turn={} start thread={} voice={} pstn={} text={:?}",
        req.turn_id, req.thread_id, req.voice_id, is_pstn_call, user_text
    );

    if try_greeting_fast_path(
        engine,
        &req,
        &user_text,
        is_first_valid_turn,
        is_pstn_call,
        system_prompt_override.clone(),
        turn_start,
    )
    .await
    {
        return Ok(());
    }

    engine.cancel_in_flight_warmup();

    let TtsTaskPipeline {
        clause_tx,
        bistream_tx,
        tts_cancel,
        tts_task,
    } = spawn_tts_synthesis_task(engine, &req, turn_start, first_audio_ms.clone());

    let (tag_tx, mut tag_rx) = mpsc::unbounded_channel::<PstnControlTag>();
    let end_call_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let end_call_slot = end_call_reason.clone();
    let tag_sig = req.signaling.clone();
    let tag_task = tokio::spawn(async move {
        while let Some(tag) = tag_rx.recv().await {
            match tag {
                PstnControlTag::Dtmf(digit) => {
                    tag_sig
                        .publish_command(&ClientControlCommand::SendDtmf {
                            digits: digit.to_string(),
                        })
                        .await;
                }
                PstnControlTag::EndCall { reason } => {
                    let mapped = resolve_end_call_reason(reason.as_deref()).to_string();
                    if let Ok(mut slot) = end_call_slot.lock() {
                        *slot = Some(mapped);
                    }
                }
            }
        }
    });

    let llm_req = ChatTurnRequest {
        thread_id: req.thread_id.clone(),
        user_text,
        models: req.models.clone(),
        kb_ids: req.kb_ids.clone(),
        user_jwt: req.user_jwt.clone(),
        system_prompt_override,
        control_tag_tx: Some(tag_tx),
    };
    let delta_sig = req.signaling.clone();
    let delta_turn_id = req.turn_id.clone();
    let delta_llm_ttft = first_llm_ms.clone();
    let delta_bistream_tx = bistream_tx.clone();

    let llm_res = engine
        .llm_client
        .stream_chat_turn(llm_req, clause_tx.as_ref(), &req.cancel, move |delta| {
            let _ = delta_llm_ttft.compare_exchange(
                0,
                turn_start.elapsed().as_millis() as u64,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            let sig = delta_sig.clone();
            let tid = delta_turn_id.clone();
            let bs_tx = delta_bistream_tx.clone();
            async move {
                if let Some(tx) = bs_tx {
                    let _ = tx.send(delta.clone()).await;
                }
                sig.publish(SignalingPayload::AssistantToken {
                    turn_id: tid,
                    text: delta,
                })
                .await;
            }
        })
        .await;

    drop(bistream_tx);
    drop(clause_tx);
    let _ = tag_task.await;

    if let Err(err) = llm_res {
        tts_cancel.cancel();
        let _ = tts_task.await;
        return Err(err);
    }

    let _ = tts_task.await;
    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;

    if !req.cancel.is_cancelled() {
        let llm_ttft_ms = first_llm_ms.load(Ordering::Relaxed) as u32;
        let ttfa_ms = first_audio_ms.load(Ordering::Relaxed) as u32;
        let tts_ttfa_ms = ttfa_ms.saturating_sub(llm_ttft_ms);
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        eprintln!(
            "[voice-media] turn={} done llm_ttft_ms={} tts_ttfa_ms={} ttfa_ms={} e2e_ms={}",
            req.turn_id, llm_ttft_ms, tts_ttfa_ms, ttfa_ms, e2e_ms
        );
        req.signaling
            .publish(SignalingPayload::TurnDone {
                turn_id: req.turn_id,
                ttfa_ms,
                e2e_ms,
            })
            .await;

        let final_hangup_reason = end_call_reason.lock().ok().and_then(|g| g.clone());
        if let Some(reason) = final_hangup_reason {
            tokio::select! {
                _ = req.cancel.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_millis(400)) => {
                    req.signaling
                        .publish_command(&ClientControlCommand::HangupCall {
                            reason: Some(reason),
                        })
                        .await;
                }
            }
        }
    }
    Ok(())
}
