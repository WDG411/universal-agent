//! Conversation, message, and live LLM SSE streaming handlers for [`GatewayApp`].

mod threads;
mod turn_prep;
mod streaming;
mod voice_rpc;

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

    pub(crate) fn format_sse_run_started(run_id: &str, message_id: &str) -> String {
        format!(
            "id: 1-0\nevent: run_started\ndata: {{\"type\":\"run_started\",\"run_id\":{},\"message_id\":{}}}\n\n",
            json_string(run_id),
            json_string(message_id),
        )
    }

    pub(crate) fn format_sse_delta(seq: usize, ev_type: &str, message_id: &str, text: &str) -> String {
        format!(
            "id: {}-0\nevent: {}\ndata: {{\"type\":{},\"message_id\":{},\"text\":{}}}\n\n",
            seq,
            ev_type,
            json_string(ev_type),
            json_string(message_id),
            json_string(text),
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

    pub(crate) fn format_sse_run_completed(
        seq: usize,
        run_id: &str,
        message_id: &str,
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
        if let Some(ttft) = ttft_ms {
            extra.push_str(&format!(",\"ttft_ms\":{}", ttft));
        }
        if let Some(dur) = duration_ms {
            extra.push_str(&format!(",\"duration_ms\":{}", dur));
        }
        format!(
            "id: {}-0\nevent: run_completed\ndata: {{\"type\":\"run_completed\",\"run_id\":{},\"message_id\":{},\"finish_reason\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(message_id),
            json_string(reason),
            extra,
        )
    }

    pub(crate) fn format_sse_tool_call_delta(
        seq: usize,
        message_id: &str,
        index: usize,
        id: Option<&str>,
        name: Option<&str>,
        arguments_delta: &str,
    ) -> String {
        let id_json = id.map(json_string).unwrap_or_else(|| "null".to_string());
        let name_json = name.map(json_string).unwrap_or_else(|| "null".to_string());
        format!(
            "id: {}-0\nevent: tool_call\ndata: {{\"type\":\"tool_call\",\"message_id\":{},\"index\":{},\"id\":{},\"name\":{},\"arguments_delta\":{}}}\n\n",
            seq,
            json_string(message_id),
            index,
            id_json,
            name_json,
            json_string(arguments_delta),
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
}
