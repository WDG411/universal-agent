//! Strictly serialized assistant turn executor (`GatewayLlmClient` -> `TtsClient`).
//!
//! Guarantees that before any new turn starts:
//! 1. The previous turn's `CancellationToken` is cancelled.
//! 2. The previous turn's `JoinHandle` is awaited to full exit (settling & committing its
//!    exact played/truncated assistant reply before counters are reset, preventing old/new
//!    `tts_task` interleaving or audio crosstalk).
//! 3. `PlaybackBuffer::begin_turn()` resets the playout queue and per-turn sample counters cleanly.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::control_tags::PstnControlTag;
use crate::greeting::is_pure_greeting;
use crate::llm_client::ChatTurnRequest;
use crate::playback::{PlaybackBuffer, PlaybackTurnStats};
use crate::pstn_policy::{merge_whisper_hints_into_prompt, resolve_end_call_reason};
use crate::rtc::registry::VoiceEngine;
use crate::rtc::room_session::touch_activity;
use crate::rtc::turn_tts::{
    drain_playback_until_done, spawn_tts_synthesis_task, TtsTaskPipeline,
};
use crate::rtc::SignalingBus;
use crate::rtc_control::{MutableSessionState, TurnTrigger, UtteranceMetrics};
use crate::signaling::{ClientControlCommand, SignalingPayload};
use crate::timeline::{emit_timeline_jsonl, now_unix_ms, TurnTimelineRecord};
use crate::truncation::{truncate_interrupted_reply, TruncationInput, TruncationOutcome};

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

enum TurnMode {
    Chat {
        user_text: String,
        is_first_valid_turn: bool,
        is_pstn_call: bool,
        system_prompt_override: Option<String>,
        metrics: Option<UtteranceMetrics>,
    },
    DirectOpening {
        opening_text: String,
        is_pstn_call: bool,
    },
}

/// Self-contained parameters for a single voice assistant turn.
struct VoiceTurnRequest {
    room_name: String,
    signaling: SignalingBus,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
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

/// Pure settlement decision computed after `drain_playback_until_done` across all three
/// turn execution paths (`Chat`, `GreetingFastPath`, `DirectOpening`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TurnSettlementDecision {
    pub should_commit: bool,
    pub user_text_to_commit: Option<String>,
    pub assistant_text_to_commit: String,
    pub barge_in_outcome: &'static str,
    pub effective_played_ms: u64,
    pub truncation_method: Option<&'static str>,
    pub kept_chars: Option<usize>,
    pub total_chars: Option<usize>,
}

/// Resolves what (if anything) should be persisted via `/api/chat/voice-commit` once
/// a turn completes or is cancelled by barge-in.
pub(crate) fn resolve_turn_settlement(
    cancelled: bool,
    full_reply: &str,
    playback_stats: PlaybackTurnStats,
    tts_completed: bool,
    speed: f32,
    should_commit_assistant: bool,
    commit_user_text: Option<&str>,
) -> TurnSettlementDecision {
    let trimmed_reply = full_reply.trim();
    let total_chars = (!trimmed_reply.is_empty()).then(|| trimmed_reply.chars().count());
    let user_text_owned = commit_user_text
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if !cancelled {
        let has_assistant = should_commit_assistant && !trimmed_reply.is_empty();
        let should_commit = has_assistant || user_text_owned.is_some();
        return TurnSettlementDecision {
            should_commit,
            user_text_to_commit: user_text_owned,
            assistant_text_to_commit: if has_assistant {
                trimmed_reply.to_string()
            } else {
                String::new()
            },
            barge_in_outcome: "completed",
            effective_played_ms: playback_stats.played_ms(),
            truncation_method: None,
            kept_chars: total_chars,
            total_chars,
        };
    }

    let trunc = truncate_interrupted_reply(&TruncationInput::new(
        trimmed_reply,
        playback_stats.played_samples,
        playback_stats.synthesized_samples,
        tts_completed,
        speed,
    ));

    match trunc {
        TruncationOutcome::Unheard => TurnSettlementDecision {
            should_commit: user_text_owned.is_some(),
            user_text_to_commit: user_text_owned,
            assistant_text_to_commit: String::new(),
            barge_in_outcome: "hard_cancel_before_audio",
            effective_played_ms: 0,
            truncation_method: None,
            kept_chars: Some(0),
            total_chars,
        },
        TruncationOutcome::Truncated {
            text,
            effective_played_ms,
            kept_chars,
            total_chars: tc,
            method,
        } => {
            let has_assistant = should_commit_assistant && !text.is_empty();
            TurnSettlementDecision {
                should_commit: has_assistant || user_text_owned.is_some(),
                user_text_to_commit: user_text_owned,
                assistant_text_to_commit: if has_assistant { text } else { String::new() },
                barge_in_outcome: "hard_cancel_truncated",
                effective_played_ms,
                truncation_method: Some(method),
                kept_chars: Some(kept_chars),
                total_chars: Some(tc),
            }
        }
        TruncationOutcome::Full {
            text,
            effective_played_ms,
        } => {
            let has_assistant = should_commit_assistant && !text.is_empty();
            TurnSettlementDecision {
                should_commit: has_assistant || user_text_owned.is_some(),
                user_text_to_commit: user_text_owned,
                assistant_text_to_commit: if has_assistant { text } else { String::new() },
                barge_in_outcome: "hard_cancel_full",
                effective_played_ms,
                truncation_method: Some("ratio_full"),
                kept_chars: total_chars,
                total_chars,
            }
        }
    }
}

struct SettlementContext<'a> {
    mode: &'static str,
    is_pstn: bool,
    full_reply: &'a str,
    tts_completed: bool,
    should_commit_assistant: bool,
    commit_user_text: Option<&'a str>,
    model_id: Option<&'a str>,
    total_tokens: u64,
    llm_ttft_ms: Option<u32>,
    ttfa_ms: Option<u32>,
    turn_start: Instant,
    metrics: Option<&'a UtteranceMetrics>,
    post_commit_warmup: Option<(&'static str, Option<String>)>,
}

async fn settle_and_commit_turn(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    ctx: SettlementContext<'_>,
) -> TurnSettlementDecision {
    let stats = req.playback.turn_stats();
    let cancelled = req.cancel.is_cancelled();
    let decision = resolve_turn_settlement(
        cancelled,
        ctx.full_reply,
        stats,
        ctx.tts_completed,
        req.speed,
        ctx.should_commit_assistant,
        ctx.commit_user_text,
    );

    // Record the last audible assistant text for the next turn-detector context prompt.
    let spoken_for_ctx = if !decision.assistant_text_to_commit.trim().is_empty() {
        Some(decision.assistant_text_to_commit.trim())
    } else if !cancelled && !ctx.full_reply.trim().is_empty() {
        Some(ctx.full_reply.trim())
    } else {
        None
    };
    if let Some(spoken) = spoken_for_ctx {
        if let Ok(mut st) = req.session_state.lock() {
            st.last_assistant_text = spoken.to_string();
        }
    }

    if decision.should_commit || ctx.post_commit_warmup.is_some() {
        let client = engine.llm_client.clone();
        let warmup_engine = engine.clone();
        let thread_id = req.thread_id.clone();
        let jwt = req.user_jwt.clone();
        let user_text = decision.user_text_to_commit.clone();
        let assistant_text = decision.assistant_text_to_commit.clone();
        let model_id = ctx.model_id.map(ToString::to_string);
        let total_tokens = ctx.total_tokens;
        let should_commit = decision.should_commit;
        let post_warmup = ctx.post_commit_warmup;
        let voice_id = req.voice_id.clone();
        let models = req.models.clone();

        if cancelled && should_commit {
            // Interrupted turns await DB commit (bounded to 800ms) inside the exiting turn task
            // so the next interrupting turn's `voice-prepare` always sees the truncated reply
            // in strict chronological order without blocking healthy completed turns.
            let _ = tokio::time::timeout(
                Duration::from_millis(800),
                client.commit_voice_turn(
                    &thread_id,
                    &jwt,
                    user_text.as_deref(),
                    &assistant_text,
                    model_id.as_deref(),
                    total_tokens,
                ),
            )
            .await;
            if let Some((reason, sys_prompt)) = post_warmup {
                warmup_engine.spawn_session_warmup(
                    reason,
                    thread_id,
                    jwt,
                    voice_id,
                    models,
                    sys_prompt,
                );
            }
        } else {
            tokio::spawn(async move {
                if should_commit {
                    client
                        .commit_voice_turn(
                            &thread_id,
                            &jwt,
                            user_text.as_deref(),
                            &assistant_text,
                            model_id.as_deref(),
                            total_tokens,
                        )
                        .await;
                }
                if let Some((reason, sys_prompt)) = post_warmup {
                    warmup_engine.spawn_session_warmup(
                        reason,
                        thread_id,
                        jwt,
                        voice_id,
                        models,
                        sys_prompt,
                    );
                }
            });
        }
    }

    let tts_ttfa_ms = match (ctx.ttfa_ms, ctx.llm_ttft_ms) {
        (Some(ttfa), Some(llm)) => Some(ttfa.saturating_sub(llm)),
        _ => None,
    };
    let e2e_ms = ctx.turn_start.elapsed().as_millis() as u32;

    emit_timeline_jsonl(&TurnTimelineRecord {
        ts_ms: now_unix_ms(),
        kind: "turn_summary",
        room: req.room_name.clone(),
        turn_id: req.turn_id.clone(),
        mode: ctx.mode,
        is_pstn: ctx.is_pstn,
        barge_in_outcome: decision.barge_in_outcome,
        vad_speech_ms: ctx.metrics.and_then(|m| m.vad_speech_ms),
        turn_pred_prob: ctx.metrics.and_then(|m| m.turn_pred_prob),
        turn_pred_mode: ctx.metrics.and_then(|m| m.turn_pred_mode.clone()),
        turn_pred_lat_ms: ctx.metrics.and_then(|m| m.turn_pred_lat_ms),
        sensevoice_ms: ctx.metrics.and_then(|m| m.sensevoice_ms),
        llm_ttft_ms: ctx.llm_ttft_ms,
        tts_ttfa_ms,
        ttfa_ms: ctx.ttfa_ms,
        e2e_ms,
        played_ms: stats.played_ms(),
        effective_played_ms: decision.effective_played_ms,
        synthesized_ms: stats.synthesized_ms(),
        tts_completed: ctx.tts_completed,
        truncation_method: decision.truncation_method,
        kept_chars: decision.kept_chars,
        total_chars: decision.total_chars,
        committed: decision.should_commit,
    });

    decision
}

/// Returns `true` when the remote party's very first PSTN utterance after answer is just
/// a short pickup greeting ("喂/嗯/你好/谁啊/Yeah/Hello") rather than substantive speech,
/// so the user's configured outbound `opening_line` is still spoken verbatim instead of
/// letting the LLM improvise a different opener.
pub(crate) fn is_pstn_pickup_greeting(text: &str) -> bool {
    let norm: String = text
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect();
    if norm.is_empty() || norm.chars().count() > 6 {
        return false;
    }
    matches!(
        norm.as_str(),
        "喂" | "喂喂"
            | "喂你好"
            | "喂您好"
            | "你好"
            | "您好"
            | "嗯"
            | "嗯嗯"
            | "啊"
            | "哎"
            | "唉"
            | "谁啊"
            | "谁呀"
            | "哪位"
            | "请问哪位"
            | "hello"
            | "hi"
            | "hey"
            | "yeah"
            | "yes"
            | "allo"
    )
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

/// First valid user turn pure greeting fast-path: strictly disabled in PSTN outbound/inbound
/// mode so callee greetings like "喂？你好" always go through the PSTN task prompt.
#[allow(clippy::too_many_arguments)]
async fn try_greeting_fast_path(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    user_text: &str,
    is_first_valid_turn: bool,
    is_pstn_call: bool,
    system_prompt_override: Option<String>,
    metrics: Option<&UtteranceMetrics>,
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

    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;

    let decision = settle_and_commit_turn(
        engine,
        req,
        SettlementContext {
            mode: "greeting_fast_path",
            is_pstn: false,
            full_reply: &cached.text,
            tts_completed: true,
            should_commit_assistant: true,
            commit_user_text: Some(user_text),
            model_id: None,
            total_tokens: 0,
            llm_ttft_ms: None,
            ttfa_ms: Some(ttfa_ms),
            turn_start,
            metrics,
            post_commit_warmup: Some(("greeting_fast_path", system_prompt_override)),
        },
    )
    .await;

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
    } else {
        eprintln!(
            "[voice-media] turn={} GREETING_FAST_PATH interrupted outcome={} committed={}",
            req.turn_id, decision.barge_in_outcome, decision.should_commit
        );
    }
    true
}

async fn execute_direct_opening(
    engine: &VoiceEngine,
    req: &VoiceTurnRequest,
    opening_text: &str,
    is_pstn_call: bool,
    turn_start: Instant,
) -> Result<(), String> {
    let first_audio_ms = Arc::new(AtomicU64::new(0));
    engine.cancel_in_flight_warmup();
    let TtsTaskPipeline {
        clause_tx,
        bistream_tx,
        tts_cancel: _,
        tts_task,
    } = spawn_tts_synthesis_task(
        engine,
        &req.voice_id,
        req.speed,
        &req.turn_id,
        req.playback.clone(),
        &req.cancel,
        turn_start,
        first_audio_ms.clone(),
    );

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

    let tts_completed = tts_task.await.unwrap_or(false);
    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;

    let ttfa_raw = first_audio_ms.load(Ordering::Relaxed) as u32;
    let decision = settle_and_commit_turn(
        engine,
        req,
        SettlementContext {
            mode: "direct_opening",
            is_pstn: is_pstn_call,
            full_reply: opening_text,
            tts_completed,
            should_commit_assistant: true,
            commit_user_text: None,
            model_id: None,
            total_tokens: 0,
            llm_ttft_ms: None,
            ttfa_ms: (ttfa_raw > 0).then_some(ttfa_raw),
            turn_start,
            metrics: None,
            post_commit_warmup: None,
        },
    )
    .await;

    if !req.cancel.is_cancelled() {
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        req.signaling
            .publish(SignalingPayload::TurnDone {
                turn_id: req.turn_id.clone(),
                ttfa_ms: ttfa_raw,
                e2e_ms,
            })
            .await;
    } else {
        eprintln!(
            "[voice-media] turn={} PSTN opening interrupted outcome={} committed={}",
            req.turn_id, decision.barge_in_outcome, decision.should_commit
        );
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

    let (user_text, is_first_valid_turn, is_pstn_call, system_prompt_override, metrics) =
        match &req.mode {
            TurnMode::DirectOpening {
                opening_text,
                is_pstn_call,
            } => {
                eprintln!(
                    "[voice-media] turn={} PSTN opening thread={} voice={} text={:?}",
                    req.turn_id, req.thread_id, req.voice_id, opening_text
                );
                return execute_direct_opening(
                    engine,
                    &req,
                    opening_text,
                    *is_pstn_call,
                    turn_start,
                )
                .await;
            }
            TurnMode::Chat {
                user_text,
                is_first_valid_turn,
                is_pstn_call,
                system_prompt_override,
                metrics,
            } => (
                user_text.clone(),
                *is_first_valid_turn,
                *is_pstn_call,
                system_prompt_override.clone(),
                metrics.clone(),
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
        metrics.as_ref(),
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
    } = spawn_tts_synthesis_task(
        engine,
        &req.voice_id,
        req.speed,
        &req.turn_id,
        req.playback.clone(),
        &req.cancel,
        turn_start,
        first_audio_ms.clone(),
    );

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

    let llm_out = match llm_res {
        Ok(out) => out,
        Err(err) => {
            tts_cancel.cancel();
            let _ = tts_task.await;
            let stats = req.playback.turn_stats();
            emit_timeline_jsonl(&TurnTimelineRecord {
                ts_ms: now_unix_ms(),
                kind: "turn_summary",
                room: req.room_name.clone(),
                turn_id: req.turn_id.clone(),
                mode: "chat",
                is_pstn: is_pstn_call,
                barge_in_outcome: "error",
                vad_speech_ms: metrics.as_ref().and_then(|m| m.vad_speech_ms),
                turn_pred_prob: metrics.as_ref().and_then(|m| m.turn_pred_prob),
                turn_pred_mode: metrics.as_ref().and_then(|m| m.turn_pred_mode.clone()),
                turn_pred_lat_ms: metrics.as_ref().and_then(|m| m.turn_pred_lat_ms),
                sensevoice_ms: metrics.as_ref().and_then(|m| m.sensevoice_ms),
                llm_ttft_ms: None,
                tts_ttfa_ms: None,
                ttfa_ms: None,
                e2e_ms: turn_start.elapsed().as_millis() as u32,
                played_ms: stats.played_ms(),
                effective_played_ms: 0,
                synthesized_ms: stats.synthesized_ms(),
                tts_completed: false,
                truncation_method: None,
                kept_chars: None,
                total_chars: None,
                committed: false,
            });
            return Err(err);
        }
    };

    let tts_completed = tts_task.await.unwrap_or(false);
    drain_playback_until_done(req.playback.as_ref(), &req.cancel).await;

    let llm_ttft_raw = first_llm_ms.load(Ordering::Relaxed) as u32;
    let ttfa_raw = first_audio_ms.load(Ordering::Relaxed) as u32;
    let decision = settle_and_commit_turn(
        engine,
        &req,
        SettlementContext {
            mode: "chat",
            is_pstn: is_pstn_call,
            full_reply: &llm_out.full_reply,
            tts_completed,
            should_commit_assistant: llm_out.prepared_via_voice_prepare,
            commit_user_text: None,
            model_id: llm_out.model_id.as_deref(),
            total_tokens: llm_out.total_tokens,
            llm_ttft_ms: (llm_ttft_raw > 0).then_some(llm_ttft_raw),
            ttfa_ms: (ttfa_raw > 0).then_some(ttfa_raw),
            turn_start,
            metrics: metrics.as_ref(),
            post_commit_warmup: None,
        },
    )
    .await;

    if !req.cancel.is_cancelled() {
        let tts_ttfa_ms = ttfa_raw.saturating_sub(llm_ttft_raw);
        let e2e_ms = turn_start.elapsed().as_millis() as u32;
        eprintln!(
            "[voice-media] turn={} done llm_ttft_ms={} tts_ttfa_ms={} ttfa_ms={} e2e_ms={}",
            req.turn_id, llm_ttft_raw, tts_ttfa_ms, ttfa_raw, e2e_ms
        );
        req.signaling
            .publish(SignalingPayload::TurnDone {
                turn_id: req.turn_id,
                ttfa_ms: ttfa_raw,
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
    } else {
        eprintln!(
            "[voice-media] turn={} interrupted outcome={} played_ms={} eff_ms={} committed={} reply_committed={:?}",
            req.turn_id,
            decision.barge_in_outcome,
            req.playback.turn_stats().played_ms(),
            decision.effective_played_ms,
            decision.should_commit,
            decision.assistant_text_to_commit,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::OUTPUT_SAMPLE_RATE_HZ;
    use crate::truncation::INTERRUPTED_SUFFIX;

    fn samples_ms(ms: u64) -> u64 {
        (ms * OUTPUT_SAMPLE_RATE_HZ as u64) / 1000
    }

    #[test]
    fn settlement_truncates_chat_reply_by_played_ratio_after_clear_and_resume_snapshot() {
        let pb = PlaybackBuffer::new();
        pb.begin_turn();
        // Synthesized 6000ms of audio, played 1950ms (effective = 1800ms = 30%)
        pb.push_pcm24k(&vec![4_000i16; samples_ms(6000) as usize]);
        let mut frame = vec![0i16; 480];
        let frames_for_1950ms = (samples_ms(1950) / 480) as usize; // 97 frames = 1940ms
        for _ in 0..frames_for_1950ms {
            assert!(pb.pop_frame_20ms(&mut frame));
        }

        // Simulate uplink HardCancel clearing buffer BEFORE turn_executor reads stats
        pb.clear_and_resume();
        let snap = pb.turn_stats();
        assert!(snap.played_samples > 0);

        let reply = "好的，今天北京天气晴朗，最高气温二十五度，非常适合出门散步。";
        let dec = resolve_turn_settlement(true, reply, snap, true, 1.0, true, None);
        assert!(dec.should_commit);
        assert_eq!(dec.barge_in_outcome, "hard_cancel_truncated");
        assert_eq!(dec.truncation_method, Some("ratio"));
        assert_eq!(
            dec.assistant_text_to_commit,
            format!("好的，今天北京天气晴朗{}", INTERRUPTED_SUFFIX)
        );
    }

    #[test]
    fn settlement_skips_empty_assistant_commit_when_cancelled_before_audible_playout() {
        let stats = PlaybackTurnStats {
            played_samples: samples_ms(120), // <= 150ms pipeline latency -> 0 audible
            synthesized_samples: samples_ms(4000),
        };
        let dec = resolve_turn_settlement(
            true,
            "这个价格包含上门安装和两年质保。",
            stats,
            true,
            1.0,
            true,
            None,
        );
        assert!(!dec.should_commit);
        assert!(dec.assistant_text_to_commit.is_empty());
        assert_eq!(dec.barge_in_outcome, "hard_cancel_before_audio");
    }

    #[test]
    fn settlement_handles_direct_opening_and_greeting_fast_path_interruption_consistently() {
        // 1. DirectOpening (PSTN) interrupted halfway -> commits truncated opening
        let opening = "您好，请问是张先生吗，我这边是向时的语音助手，想跟您确认一下明天下午的预约时间。";
        let stats_half = PlaybackTurnStats {
            played_samples: samples_ms(2150), // effective 2000ms / 5000ms = 40%
            synthesized_samples: samples_ms(5000),
        };
        let opening_dec =
            resolve_turn_settlement(true, opening, stats_half, true, 1.0, true, None);
        assert!(opening_dec.should_commit);
        assert_eq!(opening_dec.barge_in_outcome, "hard_cancel_truncated");
        assert!(opening_dec.assistant_text_to_commit.ends_with(INTERRUPTED_SUFFIX));
        assert!(opening_dec.assistant_text_to_commit.starts_with("您好"));

        // 2. GreetingFastPath interrupted before audio -> commits user_text only (no empty suffix)
        let stats_zero = PlaybackTurnStats {
            played_samples: samples_ms(80),
            synthesized_samples: samples_ms(2000),
        };
        let greet_dec = resolve_turn_settlement(
            true,
            "你好呀，有什么我可以帮你的？",
            stats_zero,
            true,
            1.0,
            true,
            Some("你好"),
        );
        assert!(greet_dec.should_commit);
        assert_eq!(greet_dec.user_text_to_commit.as_deref(), Some("你好"));
        assert!(greet_dec.assistant_text_to_commit.is_empty());
        assert_eq!(greet_dec.barge_in_outcome, "hard_cancel_before_audio");
    }

    #[test]
    fn pstn_pickup_greeting_matches_short_answer_words_only() {
        assert!(is_pstn_pickup_greeting("喂。"));
        assert!(is_pstn_pickup_greeting("喂？你好"));
        assert!(is_pstn_pickup_greeting("嗯"));
        assert!(is_pstn_pickup_greeting("Yeah."));
        assert!(is_pstn_pickup_greeting("谁啊？"));
        assert!(!is_pstn_pickup_greeting("喂，我是顺丰快递，你家有人吗？"));
        assert!(!is_pstn_pickup_greeting("为什么你的开场白是这个"));
    }
}
