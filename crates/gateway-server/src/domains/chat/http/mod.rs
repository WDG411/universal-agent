//! Conversation, message, and live LLM SSE streaming handlers for [`GatewayApp`].

mod rag_router;
mod streaming;
mod threads;
mod tools;
mod turn_prep;
mod voice_rpc;

#[cfg(test)]
mod chat_loop_tests;

use crate::auth::AuthPrincipal;
use crate::http::GatewayApp;
use crate::json::json_string;
use crate::modules::llm_stream::StreamChatRequest;
use crate::modules::models_ext;

/// Controls whether turn preparation persists a user message or runs as a side-effect-free warmup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnPersistMode {
    /// Validate content, persist the user message, and trim real conversation history.
    PersistUserMessage,
    /// Side-effect-free warmup: do not persist any message, append synthetic `"hi"`, and cap
    /// completion at `max_tokens = Some(1)` with `include_usage = false`.
    DryRunWarmup,
}

/// Named context for preparing a chat or voice LLM turn.
pub(crate) struct TurnPrepareContext<'a> {
    pub conv_id: &'a str,
    pub persist_mode: TurnPersistMode,
    pub force_voice_mode: bool,
}

/// Named result of preparing a chat or voice turn (replaces legacy 8-tuple).
pub(crate) struct PreparedChatTurn {
    pub principal: AuthPrincipal,
    pub chosen_model_id: String,
    pub user_msg_id: Option<String>,
    pub user_text: String,
    pub is_first_turn: bool,
    pub kb_ids: Vec<String>,
    pub rag_hits: Vec<crate::http_knowledge::RetrievalCandidate>,
    pub router_title: Option<String>,
    pub stream_req: StreamChatRequest,
    pub turn_state: ai_runtime::graph::TurnGraphState,
    pub visited_nodes: Vec<String>,
}

impl GatewayApp {
    pub(crate) fn format_sse_state_update(
        seq: usize,
        run_id: &str,
        next_nodes: &[&str],
        values_json: &str,
    ) -> String {
        let mut nodes_json = String::from("[");
        for (i, n) in next_nodes.iter().enumerate() {
            if i > 0 {
                nodes_json.push(',');
            }
            nodes_json.push_str(&json_string(n));
        }
        nodes_json.push(']');
        format!(
            "id: {}-0\nevent: state_update\ndata: {{\"run_id\":{},\"next_nodes\":{},\"values\":{}}}\n\n",
            seq,
            json_string(run_id),
            nodes_json,
            values_json,
        )
    }

    /// Canonical `run_start` frame compatible with both Web (`events.ts`) and Android (`ChatRepository.kt`).
    pub(crate) fn format_sse_run_start(run_id: &str, thread_id: &str, message_id: &str) -> String {
        format!(
            "id: 1-0\nevent: run_start\ndata: {{\"type\":\"run_start\",\"run_id\":{},\"thread_id\":{},\"message_id\":{}}}\n\n",
            json_string(run_id),
            json_string(thread_id),
            json_string(message_id),
        )
    }

    pub(crate) fn format_sse_node_event(
        seq: usize,
        ev_type: &str,
        run_id: &str,
        node: &str,
        task_id: Option<&str>,
    ) -> String {
        let task_extra = task_id
            .map(|t| format!(",\"task_id\":{}", json_string(t)))
            .unwrap_or_default();
        format!(
            "id: {}-0\nevent: {}\ndata: {{\"type\":{},\"run_id\":{},\"node\":{}{}}}\n\n",
            seq,
            ev_type,
            json_string(ev_type),
            json_string(run_id),
            json_string(node),
            task_extra,
        )
    }

    /// Canonical `token` frame carrying either content delta or reasoning delta.
    pub(crate) fn format_sse_token(
        seq: usize,
        run_id: &str,
        message_id: &str,
        content: &str,
        reasoning: Option<&str>,
    ) -> String {
        let reasoning_extra = reasoning
            .filter(|r| !r.is_empty())
            .map(|r| format!(",\"reasoning\":{}", json_string(r)))
            .unwrap_or_default();
        format!(
            "id: {}-0\nevent: token\ndata: {{\"type\":\"token\",\"run_id\":{},\"message_id\":{},\"content\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(message_id),
            json_string(content),
            reasoning_extra,
        )
    }

    pub(crate) fn format_sse_thread_title(
        seq: usize,
        run_id: &str,
        thread_id: &str,
        title: &str,
    ) -> String {
        format!(
            "id: {}-0\nevent: thread_title\ndata: {{\"type\":\"thread_title\",\"run_id\":{},\"thread_id\":{},\"title\":{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(thread_id),
            json_string(title),
        )
    }

    /// Canonical `tool_call` frame with guaranteed JSON-object `args` (strictly matches `events.ts` & Android).
    pub(crate) fn format_sse_tool_call(
        seq: usize,
        run_id: &str,
        message_id: &str,
        tool_call_id: &str,
        name: &str,
        args_json: &str,
    ) -> String {
        format!(
            "id: {}-0\nevent: tool_call\ndata: {{\"type\":\"tool_call\",\"run_id\":{},\"message_id\":{},\"tool_call_id\":{},\"name\":{},\"args\":{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(message_id),
            json_string(tool_call_id),
            json_string(name),
            args_json,
        )
    }

    /// Canonical `tool_result` frame with optional `sources` array for RAG citation cards.
    pub(crate) fn format_sse_tool_result(
        seq: usize,
        run_id: &str,
        tool_call_id: &str,
        name: &str,
        output: &str,
        is_error: bool,
        sources_json: Option<&str>,
    ) -> String {
        let sources_extra = sources_json
            .filter(|s| !s.is_empty() && *s != "[]")
            .map(|s| format!(",\"sources\":{s}"))
            .unwrap_or_default();
        format!(
            "id: {}-0\nevent: tool_result\ndata: {{\"type\":\"tool_result\",\"run_id\":{},\"tool_call_id\":{},\"name\":{},\"output\":{},\"is_error\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(tool_call_id),
            json_string(name),
            json_string(output),
            is_error,
            sources_extra,
        )
    }

    /// Canonical `interrupt` frame for `ask_human` HITL pause.
    pub(crate) fn format_sse_interrupt(
        seq: usize,
        run_id: &str,
        interrupt_id: &str,
        kind: &str,
        title: &str,
        description: Option<&str>,
        payload_json: &str,
    ) -> String {
        let desc_json = description
            .map(json_string)
            .unwrap_or_else(|| "null".to_string());
        format!(
            "id: {}-0\nevent: interrupt\ndata: {{\"type\":\"interrupt\",\"run_id\":{},\"interrupt_id\":{},\"kind\":{},\"title\":{},\"description\":{},\"payload\":{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(interrupt_id),
            json_string(kind),
            json_string(title),
            desc_json,
            payload_json,
        )
    }

    /// Canonical `done` frame (`status`: `completed` | `interrupted` | `cancelled` | `error`).
    pub(crate) fn format_sse_done(
        seq: usize,
        run_id: &str,
        status: &str,
        final_message_id: Option<&str>,
        finish_reason: &str,
        ttft_ms: Option<u64>,
        duration_ms: Option<u64>,
    ) -> String {
        let reason = if finish_reason.is_empty() {
            "stop"
        } else {
            finish_reason
        };
        let mut extra = String::new();
        if let Some(mid) = final_message_id.filter(|s| !s.is_empty()) {
            extra.push_str(&format!(",\"final_message_id\":{}", json_string(mid)));
        }
        if let Some(ttft) = ttft_ms {
            extra.push_str(&format!(",\"ttft_ms\":{}", ttft));
        }
        if let Some(dur) = duration_ms {
            extra.push_str(&format!(",\"duration_ms\":{}", dur));
        }
        format!(
            "id: {}-0\nevent: done\ndata: {{\"type\":\"done\",\"run_id\":{},\"status\":{},\"finish_reason\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(status),
            json_string(reason),
            extra,
        )
    }

    pub(crate) fn format_sse_error(seq: usize, run_id: &str, code: &str, message: &str) -> String {
        format!(
            "id: {}-0\nevent: error\ndata: {{\"type\":\"error\",\"run_id\":{},\"code\":{},\"message\":{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(code),
            json_string(message),
        )
    }

    pub(crate) fn spawn_turn_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        step_tag: &str,
        status: ai_runtime::graph::GraphRunStatus,
        current_node: &str,
        next_nodes: Vec<String>,
        visited_nodes: &[String],
        values_json: String,
    ) {
        let store = self.graph_checkpoints.clone();
        let thread_id = thread_id.to_string();
        let run_id = run_id.to_string();
        let step_tag = step_tag.to_string();
        let current_node = current_node.to_string();
        let visited_nodes = visited_nodes.to_vec();
        tokio::spawn(async move {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if let Err(err) = ai_runtime::graph::GraphCheckpointStore::save_snapshot(
                store.as_ref(),
                ai_runtime::graph::ThreadGraphSnapshot {
                    thread_id: thread_id.clone(),
                    run_id: run_id.clone(),
                    checkpoint_id: format!("ckpt_{}_{}", run_id, step_tag),
                    status,
                    current_node,
                    next_nodes,
                    visited_nodes,
                    values_json,
                    updated_at_epoch: now_secs,
                },
            )
            .await
            {
                eprintln!(
                    "[checkpoint] spawn_turn_checkpoint failed thread={} step={}: {}",
                    thread_id, step_tag, err
                );
            }
        });
    }

    pub(crate) async fn save_turn_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        step_tag: &str,
        status: ai_runtime::graph::GraphRunStatus,
        current_node: &str,
        next_nodes: Vec<String>,
        visited_nodes: &[String],
        values_json: String,
    ) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Err(err) = ai_runtime::graph::GraphCheckpointStore::save_snapshot(
            self.graph_checkpoints.as_ref(),
            ai_runtime::graph::ThreadGraphSnapshot {
                thread_id: thread_id.to_string(),
                run_id: run_id.to_string(),
                checkpoint_id: format!("ckpt_{}_{}", run_id, step_tag),
                status,
                current_node: current_node.to_string(),
                next_nodes,
                visited_nodes: visited_nodes.to_vec(),
                values_json,
                updated_at_epoch: now_secs,
            },
        )
        .await
        {
            eprintln!("[checkpoint] save_turn_checkpoint failed thread={} step={}: {}", thread_id, step_tag, err);
        }
    }

    pub(crate) async fn record_chat_quota_if_needed(
        &self,
        user_id: &str,
        model_id: &str,
        total_tokens: u64,
    ) {
        if let Some(ref pg) = self.pg {
            if total_tokens > 0 {
                let _ = models_ext::record_model_quota_usage(pg, user_id, model_id, total_tokens)
                    .await;
            }
        }
    }

    /// Enqueue asynchronous post-turn RabbitMQ outbox events:
    /// - `q.chat.compliance` for text messages (skipped on voice channel)
    /// - `q.memory.extract` for long-term user memory extraction & Redis hot-cache refresh
    pub(crate) async fn enqueue_post_turn_outbox(
        &self,
        user_id: &str,
        conv_id: &str,
        assistant_msg_id: &str,
        channel: &str,
        user_text: &str,
        assistant_text: &str,
    ) {
        let Some(ref outbox) = self.outbox else {
            return;
        };
        if channel != "voice" && !assistant_text.trim().is_empty() {
            let event_key = format!("compliance:{}:{}", conv_id, assistant_msg_id);
            let payload = crate::infra::rabbitmq_worker::ComplianceCheckPayload {
                event_key: event_key.clone(),
                user_id: user_id.to_string(),
                conversation_id: conv_id.to_string(),
                message_id: assistant_msg_id.to_string(),
                channel: channel.to_string(),
                text: assistant_text.to_string(),
            };
            if let Ok(json_str) = serde_json::to_string(&payload) {
                let _ = outbox
                    .enqueue_event(
                        &event_key,
                        crate::infra::rabbitmq_worker::QUEUE_CHAT_COMPLIANCE,
                        &json_str,
                    )
                    .await;
            }
        }
        if !user_text.trim().is_empty() && !assistant_text.trim().is_empty() {
            let event_key = format!("memory:{}:{}", conv_id, assistant_msg_id);
            let payload = crate::infra::rabbitmq_worker::MemoryExtractPayload {
                event_key: event_key.clone(),
                user_id: user_id.to_string(),
                conversation_id: conv_id.to_string(),
                user_text: user_text.to_string(),
                assistant_text: assistant_text.to_string(),
            };
            if let Ok(json_str) = serde_json::to_string(&payload) {
                let _ = outbox
                    .enqueue_event(
                        &event_key,
                        crate::infra::rabbitmq_worker::QUEUE_MEMORY_EXTRACT,
                        &json_str,
                    )
                    .await;
            }
        }
    }

    pub(super) async fn start_tracked_run_attempt(
        &self,
        conv_id: &str,
        user_id: &str,
    ) -> Option<String> {
        let (Some(pg), Ok(uid)) = (self.pg.as_ref(), user_id.trim().parse::<i64>()) else {
            return None;
        };
        crate::domains::console::http::inc_daily_metric(pg, "chat_runs", 1).await;
        crate::modules::conversations_pg::PgRunTrackingStore::new(pg.clone())
            .create_run_attempt(
                conv_id,
                uid,
                crate::modules::conversations_pg::RunOperation::Start,
                Some("v2"),
            )
            .await
            .ok()
            .map(|r| r.id)
    }

    pub(super) async fn finish_tracked_run_attempt(
        &self,
        tracked_run_id: Option<&str>,
        status: crate::modules::conversations_pg::RunTerminalStatus,
        err_code: Option<&str>,
        err_msg: Option<&str>,
    ) {
        let Some(pg) = self.pg.as_ref() else {
            return;
        };
        if let Some(rid) = tracked_run_id {
            let _ = crate::modules::conversations_pg::PgRunTrackingStore::new(pg.clone())
                .finish_run_attempt(rid, status, err_code, err_msg)
                .await;
        }
        match status {
            crate::modules::conversations_pg::RunTerminalStatus::Completed => {
                crate::domains::console::http::inc_daily_metric(pg, "chat_runs_completed", 1).await;
            }
            crate::modules::conversations_pg::RunTerminalStatus::Error => {
                crate::domains::console::http::inc_daily_metric(pg, "chat_runs_failed", 1).await;
            }
            _ => {}
        }
    }
}
