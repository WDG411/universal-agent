//! Turn execution pipelines: greeting fast-path, PSTN direct opening, and streaming LLM -> TTS turn.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::control_tags::PstnControlTag;
use crate::greeting::is_pure_greeting;
use crate::llm_client::ChatTurnRequest;
use crate::playback::PlaybackBuffer;
use crate::pstn_policy::resolve_end_call_reason;
use crate::rtc::registry::VoiceEngine;
use crate::rtc::turn_tts::{
    drain_playback_until_done, spawn_tts_synthesis_task, TtsTaskPipeline,
};
use crate::rtc::SignalingBus;
use crate::rtc_control::{MutableSessionState, UtteranceMetrics};
use crate::signaling::{ClientControlCommand, SignalingPayload};
use crate::timeline::{emit_timeline_jsonl, now_unix_ms, TurnTimelineRecord};

use super::settlement::{settle_and_commit_turn, SettlementContext, TurnMode};

/// Self-contained parameters for a single voice assistant turn.
pub(crate) struct VoiceTurnRequest {
    pub(crate) room_name: String,
    pub(crate) signaling: SignalingBus,
    pub(crate) playback: Arc<PlaybackBuffer>,
    pub(crate) session_state: Arc<Mutex<MutableSessionState>>,
    pub(crate) turn_id: String,
    pub(crate) mode: TurnMode,
    pub(crate) thread_id: String,
    pub(crate) voice_id: String,
    pub(crate) speed: f32,
    pub(crate) models: serde_json::Map<String, serde_json::Value>,
    pub(crate) kb_ids: Vec<String>,
    pub(crate) user_jwt: String,
    pub(crate) cancel: CancellationToken,
}

/// RAII guard clearing `active_turn_cancel` when a turn finishes (only if it still holds this `turn_id`).
pub(crate) struct ActiveTurnCleanupGuard {
    pub(crate) active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    pub(crate) turn_id: String,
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


/// First valid user turn pure greeting fast-path: strictly disabled in PSTN outbound/inbound
/// mode so callee greetings like "喂？你好" always go through the PSTN task prompt.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn try_greeting_fast_path(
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

pub(crate) async fn execute_direct_opening(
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

pub(crate) async fn execute_voice_turn(engine: &VoiceEngine, req: VoiceTurnRequest) -> Result<(), String> {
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

