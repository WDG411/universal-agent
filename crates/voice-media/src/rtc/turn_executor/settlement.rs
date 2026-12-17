//! Pure turn settlement, barge-in truncation resolution, gateway commit, and PSTN greeting check.

use std::time::{Duration, Instant};

use crate::playback::PlaybackTurnStats;
use crate::rtc::registry::VoiceEngine;
use crate::rtc_control::UtteranceMetrics;
use crate::timeline::{emit_timeline_jsonl, now_unix_ms, TurnTimelineRecord};
use crate::truncation::{truncate_interrupted_reply, TruncationInput, TruncationOutcome};

use super::runners::VoiceTurnRequest;

pub(crate) enum TurnMode {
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

pub(crate) struct SettlementContext<'a> {
    pub(crate) mode: &'static str,
    pub(crate) is_pstn: bool,
    pub(crate) full_reply: &'a str,
    pub(crate) tts_completed: bool,
    pub(crate) should_commit_assistant: bool,
    pub(crate) commit_user_text: Option<&'a str>,
    pub(crate) model_id: Option<&'a str>,
    pub(crate) total_tokens: u64,
    pub(crate) llm_ttft_ms: Option<u32>,
    pub(crate) ttfa_ms: Option<u32>,
    pub(crate) turn_start: Instant,
    pub(crate) metrics: Option<&'a UtteranceMetrics>,
    pub(crate) post_commit_warmup: Option<(&'static str, Option<String>)>,
}

pub(crate) async fn settle_and_commit_turn(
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

