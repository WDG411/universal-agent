//! Buffered and live incremental SSE streaming handlers for [`GatewayApp`].

use std::io;

use axum::body::Bytes;

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::json_string;
use crate::modules::llm_stream::{stream_chat_completion_incremental, stream_chat_completion_to_channel, LlmStreamEvent};

use super::PreparedChatTurn;

impl GatewayApp {
    pub(crate) async fn handle_stream_message(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> HttpResponse {
        let PreparedChatTurn {
            principal,
            chosen_model_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
            ..
        } = match self.prepare_chat_stream_turn(req, conv_id).await {
            Ok(v) => v,
            Err(resp) => return resp,
        };

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut events: Vec<(bool, String)> = Vec::new();
        let summary = match stream_chat_completion_incremental(&stream_req, |ev| {
            match ev {
                LlmStreamEvent::ReasoningDelta(r) => {
                    if ttft_ms.is_none() && !r.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((true, r));
                }
                LlmStreamEvent::ContentDelta(c) => {
                    if ttft_ms.is_none() && !c.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((false, c));
                }
                _ => {}
            }
            true
        })
        .await
        {
            Ok(s) => s,
            Err(err) => return HttpResponse::error(502, "UPSTREAM_LLM_ERROR", &err),
        };
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        self.record_chat_quota_if_needed(&principal.user_id, &chosen_model_id, summary.total_tokens)
            .await;

        let assistant_msg = match self
            .conversations
            .add_message(conv_id, "assistant", &summary.content)
            .await
        {
            Ok(m) => m,
            Err(e) => return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()),
        };
        self.enqueue_post_turn_outbox(
            &principal.user_id,
            conv_id,
            &assistant_msg.id,
            "text",
            &user_text,
            &summary.content,
        )
        .await;
        let auto_title_rx = if is_first_turn {
            self.maybe_spawn_auto_title(
                &principal.user_id,
                conv_id,
                &user_text,
                &summary.content,
                &stream_req,
            )
        } else {
            None
        };
        let run_id = format!("run_{}", assistant_msg.id);
        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        let mut sse = Self::format_sse_run_started(&run_id, &assistant_msg.id);
        sse.push_str(&Self::format_sse_state_update(
            2,
            &run_id,
            &["llm_stream"],
            &start_values,
        ));
        for (idx, (is_reasoning, text)) in events.iter().enumerate() {
            let ev_type = if *is_reasoning { "reasoning" } else { "delta" };
            sse.push_str(&Self::format_sse_delta(
                idx + 3,
                ev_type,
                &assistant_msg.id,
                text,
            ));
        }
        visited_nodes.push("llm_stream".to_string());
        turn_state.total_tokens = summary.total_tokens;
        turn_state.finish_reason = Some(summary.finish_reason.clone());
        turn_state.message_count += 1;
        turn_state.ttft_ms = ttft_ms;
        turn_state.duration_ms = duration_ms;
        let done_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Completed,
        );
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "done",
            ai_runtime::graph::GraphRunStatus::Completed,
            "llm_stream",
            Vec::new(),
            &visited_nodes,
            done_values.clone(),
        )
        .await;
        let mut next_seq = events.len() + 3;
        if let Some(rx) = auto_title_rx {
            if let Ok(Ok(Some(title))) =
                tokio::time::timeout(std::time::Duration::from_secs(4), rx).await
            {
                sse.push_str(&Self::format_sse_thread_title(
                    next_seq, &run_id, conv_id, &title,
                ));
                next_seq += 1;
            }
        }
        sse.push_str(&Self::format_sse_state_update(
            next_seq,
            &run_id,
            &[],
            &done_values,
        ));
        next_seq += 1;
        sse.push_str(&Self::format_sse_run_completed(
            next_seq,
            &run_id,
            &assistant_msg.id,
            &summary.finish_reason,
            ttft_ms,
            duration_ms,
        ));
        HttpResponse::sse(200, sse)
    }

    /// True incremental async SSE streaming for live connections via a Tokio mpsc channel.
    /// Returns `Ok(())` once the SSE stream finishes (or the client disconnects),
    /// or `Err(HttpResponse)` if validation/auth failed before any frame was emitted.
    pub async fn handle_stream_message_live(
        &self,
        req: &HttpRequest,
        conv_id: &str,
        tx: tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>,
    ) -> Result<(), HttpResponse> {
        let PreparedChatTurn {
            principal,
            chosen_model_id,
            user_msg_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
        } = self.prepare_chat_stream_turn(req, conv_id).await?;

        let stream_msg_id = format!("msg_live_{}", user_msg_id.as_deref().unwrap_or("0"));
        let run_id = format!("run_{}", stream_msg_id);

        let start_frame = Self::format_sse_run_started(&run_id, &stream_msg_id);
        if tx.send(Ok(Bytes::from(start_frame))).await.is_err() {
            return Ok(());
        }

        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        self.spawn_turn_checkpoint(
            conv_id,
            &run_id,
            "start",
            ai_runtime::graph::GraphRunStatus::Running,
            visited_nodes.last().map(|s| s.as_str()).unwrap_or("router"),
            vec!["llm_stream".to_string()],
            &visited_nodes,
            start_values.clone(),
        );
        let state_start_frame =
            Self::format_sse_state_update(2, &run_id, &["llm_stream"], &start_values);
        if tx.send(Ok(Bytes::from(state_start_frame))).await.is_err() {
            return Ok(());
        }

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut seq: usize = 3;
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::channel::<LlmStreamEvent>(64);
        let forward_fut = async {
            while let Some(ev) = ev_rx.recv().await {
                let frame = match ev {
                    LlmStreamEvent::ReasoningDelta(r) if !r.is_empty() => {
                        if ttft_ms.is_none() {
                            ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                        }
                        let f = Self::format_sse_delta(seq, "reasoning", &stream_msg_id, &r);
                        seq += 1;
                        Some(f)
                    }
                    LlmStreamEvent::ContentDelta(c) if !c.is_empty() => {
                        if ttft_ms.is_none() {
                            ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                        }
                        let f = Self::format_sse_delta(seq, "delta", &stream_msg_id, &c);
                        seq += 1;
                        Some(f)
                    }
                    LlmStreamEvent::ToolCallDelta {
                        index,
                        id,
                        name,
                        arguments_delta,
                    } => {
                        if ttft_ms.is_none() {
                            ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                        }
                        let f = Self::format_sse_tool_call_delta(
                            seq,
                            &stream_msg_id,
                            index,
                            id.as_deref(),
                            name.as_deref(),
                            &arguments_delta,
                        );
                        seq += 1;
                        Some(f)
                    }
                    LlmStreamEvent::ReasoningDelta(_)
                    | LlmStreamEvent::ContentDelta(_)
                    | LlmStreamEvent::Usage { .. }
                    | LlmStreamEvent::Done { .. } => None,
                };
                if let Some(frame) = frame {
                    if tx.send(Ok(Bytes::from(frame))).await.is_err() {
                        return false;
                    }
                }
            }
            true
        };
        let stream_fut = stream_chat_completion_to_channel(&stream_req, ev_tx);
        let (stream_result, client_alive) = tokio::join!(stream_fut, forward_fut);
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        match stream_result {
            Ok(summary) => {
                self.record_chat_quota_if_needed(
                    &principal.user_id,
                    &chosen_model_id,
                    summary.total_tokens,
                )
                .await;
                let final_msg_id = if !summary.content.is_empty() {
                    self.conversations
                        .add_message(conv_id, "assistant", &summary.content)
                        .await
                        .map(|m| m.id)
                        .unwrap_or_else(|_| stream_msg_id.clone())
                } else {
                    stream_msg_id.clone()
                };
                self.enqueue_post_turn_outbox(
                    &principal.user_id,
                    conv_id,
                    &final_msg_id,
                    "text",
                    &user_text,
                    &summary.content,
                )
                .await;
                let auto_title_rx = if is_first_turn {
                    self.maybe_spawn_auto_title(
                        &principal.user_id,
                        conv_id,
                        &user_text,
                        &summary.content,
                        &stream_req,
                    )
                } else {
                    None
                };
                visited_nodes.push("llm_stream".to_string());
                turn_state.total_tokens = summary.total_tokens;
                turn_state.finish_reason = Some(summary.finish_reason.clone());
                turn_state.message_count += 1;
                turn_state.ttft_ms = ttft_ms;
                turn_state.duration_ms = duration_ms;
                let done_values = turn_state.to_values_json(
                    &visited_nodes,
                    ai_runtime::graph::GraphRunStatus::Completed,
                );
                self.save_turn_checkpoint(
                    conv_id,
                    &run_id,
                    "done",
                    ai_runtime::graph::GraphRunStatus::Completed,
                    "llm_stream",
                    Vec::new(),
                    &visited_nodes,
                    done_values.clone(),
                )
                .await;
                if client_alive {
                    if let Some(rx) = auto_title_rx {
                        if let Ok(Ok(Some(title))) =
                            tokio::time::timeout(std::time::Duration::from_secs(4), rx).await
                        {
                            let title_frame =
                                Self::format_sse_thread_title(seq, &run_id, conv_id, &title);
                            seq += 1;
                            let _ = tx.send(Ok(Bytes::from(title_frame))).await;
                        }
                    }
                    let state_done_frame =
                        Self::format_sse_state_update(seq, &run_id, &[], &done_values);
                    seq += 1;
                    if tx.send(Ok(Bytes::from(state_done_frame))).await.is_ok() {
                        let done_frame = Self::format_sse_run_completed(
                            seq,
                            &run_id,
                            &final_msg_id,
                            &summary.finish_reason,
                            ttft_ms,
                            duration_ms,
                        );
                        let _ = tx.send(Ok(Bytes::from(done_frame))).await;
                    }
                }
            }
            Err(err) => {
                if client_alive {
                    let err_frame = format!(
                        "id: {}-0\nevent: error\ndata: {{\"type\":\"error\",\"run_id\":{},\"message\":{}}}\n\n",
                        seq,
                        json_string(&run_id),
                        json_string(&err),
                    );
                    let _ = tx.send(Ok(Bytes::from(err_frame))).await;
                }
            }
        }
        Ok(())
    }
}
