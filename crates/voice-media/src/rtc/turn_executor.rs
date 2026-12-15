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

use crate::greeting::is_pure_greeting;
use crate::llm_client::ChatTurnRequest;
use crate::playback::PlaybackBuffer;
use crate::rtc::registry::VoiceEngine;
use crate::rtc::room_session::touch_activity;
use crate::rtc::SignalingBus;
use crate::rtc_control::MutableSessionState;
use crate::signaling::SignalingPayload;
use crate::tts_client::{clean_text_for_tts, resolve_voice_route, TtsVoiceRoute};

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

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_turn_executor(
    engine: VoiceEngine,
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    last_activity: Arc<Mutex<Instant>>,
    user_jwt: String,
    mut turn_rx: mpsc::Receiver<(String, bool)>,
    session_cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut turn_counter: u64 = 1;
        let mut valid_user_turns: u64 = 0;
        let mut active_turn_handle: Option<tokio::task::JoinHandle<()>> = None;

        while let Some((user_text, from_client_text_turn)) = tokio::select! {
            _ = session_cancel.cancelled() => None,
            item = turn_rx.recv() => item,
        } {
            let cleaned = user_text.trim().to_string();
            if cleaned.is_empty() {
                continue;
            }
            touch_activity(&last_activity);

            // Deduplicate if both client on-device ASR and server ASR fire for the same utterance.
            {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                if from_client_text_turn {
                    st.client_asr_active = true;
                }
                if st.last_turn_text == cleaned
                    && st.last_turn_at.elapsed() < Duration::from_secs(3)
                {
                    continue;
                }
                st.last_turn_text = cleaned.clone();
                st.last_turn_at = Instant::now();
            }

            // Strictly serialize turns: cancel the previous turn AND await its task handle
            // to full termination BEFORE clearing the playback buffer and starting the new turn.
            let turn_id = format!("t-{}", turn_counter);
            turn_counter += 1;
            valid_user_turns += 1;
            let is_first_valid_turn = valid_user_turns == 1;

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
            let pb = playback.clone();
            let jwt = user_jwt.clone();
            let tid = turn_id.clone();
            let active_ref = active_turn_cancel.clone();
            let cancel_for_task = this_cancel.clone();
            active_turn_handle = Some(tokio::spawn(async move {
                let _cleanup = ActiveTurnCleanupGuard {
                    active_turn_cancel: active_ref,
                    turn_id: tid.clone(),
                };
                if let Err(err) = execute_voice_turn(
                    &eng,
                    sig.clone(),
                    pb,
                    tid.clone(),
                    is_first_valid_turn,
                    cleaned,
                    thread_id,
                    voice_id,
                    speed,
                    models,
                    kb_ids,
                    jwt,
                    cancel_for_task,
                )
                .await
                {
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

#[allow(clippy::too_many_arguments)]
async fn execute_voice_turn(
    engine: &VoiceEngine,
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    turn_id: String,
    is_first_valid_turn: bool,
    user_text: String,
    thread_id: String,
    voice_id: String,
    speed: f32,
    models: serde_json::Map<String, serde_json::Value>,
    kb_ids: Vec<String>,
    user_jwt: String,
    cancel: CancellationToken,
) -> Result<(), String> {
    let turn_start = Instant::now();
    let first_llm_ms = Arc::new(AtomicU64::new(0));
    let first_audio_ms = Arc::new(AtomicU64::new(0));
    eprintln!(
        "[voice-media] turn={} start thread={} voice={} text={:?}",
        turn_id, thread_id, voice_id, user_text
    );

    // Notify clients explicitly that a new assistant turn has started so turn_id gates unlock cleanly.
    signaling
        .publish(SignalingPayload::TurnStart {
            turn_id: turn_id.clone(),
        })
        .await;

    // First valid user turn pure greeting fast-path: play pre-synthesized 24kHz PCM from RAM
    // (<10ms TTFA) and persist the turn asynchronously to gateway conversation history.
    if is_first_valid_turn && is_pure_greeting(&user_text) {
        if let Some(cached) = engine.greeting_cache.pick(&voice_id, speed) {
            let ttfa_ms = turn_start.elapsed().as_millis().max(1) as u32;
            playback.push_pcm24k(&cached.pcm_24k);
            signaling
                .publish(SignalingPayload::AssistantToken {
                    turn_id: turn_id.clone(),
                    text: cached.text.clone(),
                })
                .await;

            let commit_engine = engine.clone();
            let commit_client = engine.llm_client.clone();
            let commit_thread = thread_id.clone();
            let commit_jwt = user_jwt.clone();
            let commit_user = user_text.clone();
            let commit_reply = cached.text.clone();
            let commit_voice = voice_id.clone();
            let commit_models = models.clone();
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
                );
            });

            while !cancel.is_cancelled() && playback.pending_samples() > 0 {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                }
            }
            if !cancel.is_cancelled() {
                let e2e_ms = turn_start.elapsed().as_millis() as u32;
                eprintln!(
                    "[voice-media] turn={} GREETING_FAST_PATH done ttfa_ms={} e2e_ms={} reply={:?}",
                    turn_id, ttfa_ms, e2e_ms, cached.text
                );
                signaling
                    .publish(SignalingPayload::TurnDone {
                        turn_id,
                        ttfa_ms,
                        e2e_ms,
                    })
                    .await;
            }
            return Ok(());
        }
    }

    // Cancel any in-flight background TTS warmup before opening this real turn's TTS stream.
    engine.cancel_in_flight_warmup();

    let is_cosyvoice = matches!(
        resolve_voice_route(&voice_id),
        TtsVoiceRoute::CosyVoice2 { .. }
    );

    // CosyVoice2 uses native bi-streaming WS (skipping ClauseSplitter); Edge-TTS uses clauses.
    let (clause_tx, clause_rx) = if is_cosyvoice {
        (None, None)
    } else {
        let (tx, rx) = mpsc::channel::<String>(32);
        (Some(tx), Some(rx))
    };
    let (bistream_tx, bistream_rx) = if is_cosyvoice {
        let (tx, rx) = mpsc::channel::<String>(128);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let tts_client = engine.tts_client.clone();
    let tts_voice = voice_id.clone();
    let tts_playback = playback.clone();
    let tts_cancel = cancel.child_token();
    let tts_cancel_task = tts_cancel.clone();
    let tts_ttfa = first_audio_ms.clone();
    let tts_turn_id = turn_id.clone();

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
                    &tts_ttfa,
                )
                .await
            {
                if !tts_cancel_task.is_cancelled() {
                    eprintln!(
                        "[voice-media] turn={} cosyvoice bistream failed: {}",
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
                    &tts_ttfa,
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

    let llm_req = ChatTurnRequest {
        thread_id,
        user_text,
        models,
        kb_ids,
        user_jwt,
    };
    let delta_sig = signaling.clone();
    let delta_turn_id = turn_id.clone();
    let delta_llm_ttft = first_llm_ms.clone();
    let delta_bistream_tx = bistream_tx.clone();

    let llm_res = engine
        .llm_client
        .stream_chat_turn(llm_req, clause_tx.as_ref(), &cancel, move |delta| {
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

    // On LLM error, immediately cancel and reap `tts_task` so no background TTS leaks.
    if let Err(err) = llm_res {
        tts_cancel.cancel();
        let _ = tts_task.await;
        return Err(err);
    }

    // Wait for TTS synthesis to finish enqueueing all audio frames.
    let _ = tts_task.await;

    // Wait for audio pacer to finish playing out buffered samples (unless cancelled).
    while !cancel.is_cancelled() && playback.pending_samples() > 0 {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
        }
    }

    if !cancel.is_cancelled() {
        let llm_ttft_ms = first_llm_ms.load(Ordering::Relaxed) as u32;
        let ttfa_ms = first_audio_ms.load(Ordering::Relaxed) as u32;
        let tts_ttfa_ms = ttfa_ms.saturating_sub(llm_ttft_ms);
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        eprintln!(
            "[voice-media] turn={} done llm_ttft_ms={} tts_ttfa_ms={} ttfa_ms={} e2e_ms={}",
            turn_id, llm_ttft_ms, tts_ttfa_ms, ttfa_ms, e2e_ms
        );
        signaling
            .publish(SignalingPayload::TurnDone {
                turn_id,
                ttfa_ms,
                e2e_ms,
            })
            .await;
    }
    Ok(())
}
