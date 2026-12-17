//! Unified live and buffered SSE streaming handlers for [`GatewayApp`] with real hybrid RAG
//! citation emission, multi-round tool execution, `ask_human` HITL interrupt persistence, and
//! `thread_title` updates aligned across Web and Android clients.

use std::io;

use axum::body::Bytes;
use serde_json::json;

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::modules::llm_stream::{
    stream_chat_completion_to_channel, LlmStreamEvent, StreamChatMessage,
};

use super::tools::{
    build_assistant_tool_calls_message, build_tool_result_record_json, create_ask_human_hitl,
    execute_chat_tool, format_rag_tool_output, format_sources_json, parse_tool_args_object,
    CreatedInterrupt,
};
use super::PreparedChatTurn;

const MAX_TOOL_ROUNDS: usize = 4;

struct ExecutedToolRecord {
    name: String,
    args_json: String,
    result_json: String,
    status: &'static str,
}

async fn send_frame(
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>,
    frame: String,
) -> bool {
    tx.send(Ok(Bytes::from(frame))).await.is_ok()
}

impl GatewayApp {
    /// Buffered SSE wrapper reusing the exact same live execution pipeline without deadlocking.
    pub(crate) async fn handle_stream_message(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> HttpResponse {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(64);
        let producer = self.handle_stream_message_live(req, conv_id, tx);
        let collector = async move {
            let mut out = String::new();
            while let Some(item) = rx.recv().await {
                if let Ok(chunk) = item {
                    out.push_str(&String::from_utf8_lossy(&chunk));
                }
            }
            out
        };
        let (res, sse_body) = tokio::join!(producer, collector);
        match res {
            Ok(()) => HttpResponse::sse(200, sse_body),
            Err(err_resp) => err_resp,
        }
    }

    /// Canonical live incremental SSE streaming handler for `POST /api/conversations/{id}/messages:stream`
    /// and `POST /api/chat/stream`.
    ///
    /// Emits Web/Android-compatible frames: `run_start`, `node_start`, `node_end`, `token`,
    /// `tool_call`, `tool_result` (with `sources`), `interrupt`, `thread_title`, `state_update`,
    /// `error`, and `done`.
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
            kb_ids,
            rag_hits,
            router_title,
            stream_req,
            mut turn_state,
            mut visited_nodes,
        } = self.prepare_chat_stream_turn(req, conv_id).await?;

        let stream_msg_id = format!("msg_live_{}", user_msg_id.as_deref().unwrap_or("0"));
        let tracked_run_id = self
            .start_tracked_run_attempt(conv_id, &principal.user_id)
            .await;
        let run_id = tracked_run_id
            .clone()
            .unwrap_or_else(|| format!("run_{}", stream_msg_id));
        let mut seq: usize = 2;

        if !send_frame(&tx, Self::format_sse_run_start(&run_id, conv_id, &stream_msg_id)).await {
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
        if !send_frame(
            &tx,
            Self::format_sse_state_update(seq, &run_id, &["llm_stream"], &start_values),
        )
        .await
        {
            return Ok(());
        }
        seq += 1;

        let mut executed_tool_calls: Vec<ExecutedToolRecord> = Vec::new();
        if !rag_hits.is_empty() {
            let rag_tc_id = format!("tc_rag_{}", user_msg_id.as_deref().unwrap_or("0"));
            let rag_args_json = json!({ "query": user_text, "top_k": rag_hits.len() }).to_string();
            let rag_output = format_rag_tool_output(&rag_hits);
            let rag_sources_json = format_sources_json(&rag_hits);
            let result_json = build_tool_result_record_json(&rag_output, false, Some(&rag_sources_json));
            for frame in [
                Self::format_sse_node_event(seq, "node_start", &run_id, "rag", None),
                Self::format_sse_tool_call(seq + 1, &run_id, &stream_msg_id, &rag_tc_id, "knowledge_search", &rag_args_json),
                Self::format_sse_tool_result(seq + 2, &run_id, &rag_tc_id, "knowledge_search", &rag_output, false, Some(&rag_sources_json)),
                Self::format_sse_node_event(seq + 3, "node_end", &run_id, "rag", None),
            ] {
                if !send_frame(&tx, frame).await {
                    return Ok(());
                }
            }
            seq += 4;
            executed_tool_calls.push(ExecutedToolRecord {
                name: "knowledge_search".to_string(),
                args_json: rag_args_json,
                result_json,
                status: "succeeded",
            });
        }

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut total_tokens_acc: u64 = 0;
        let mut final_content = String::new();
        let mut final_reasoning = String::new();
        let mut final_finish_reason = String::from("stop");
        let mut pending_interrupt: Option<CreatedInterrupt> = None;
        let mut loop_req = stream_req.clone();
        let mut client_alive = true;
        let mut stream_err: Option<String> = None;

        for round in 0..=MAX_TOOL_ROUNDS {
            if round == MAX_TOOL_ROUNDS {
                loop_req.tools_json = None;
            }
            let node_task_id = format!("llm_round_{round}");
            if !send_frame(
                &tx,
                Self::format_sse_node_event(
                    seq,
                    "node_start",
                    &run_id,
                    "llm_stream",
                    Some(&node_task_id),
                ),
            )
            .await
            {
                client_alive = false;
                break;
            }
            seq += 1;

            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::channel::<LlmStreamEvent>(64);
            let round_tx = tx.clone();
            let round_run_id = run_id.clone();
            let round_msg_id = stream_msg_id.clone();
            let forward_fut = async {
                let mut alive = true;
                while let Some(ev) = ev_rx.recv().await {
                    let frame = match ev {
                        LlmStreamEvent::ReasoningDelta(r) if !r.is_empty() => {
                            if ttft_ms.is_none() {
                                ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                            }
                            let f = Self::format_sse_token(
                                seq,
                                &round_run_id,
                                &round_msg_id,
                                "",
                                Some(&r),
                            );
                            seq += 1;
                            Some(f)
                        }
                        LlmStreamEvent::ContentDelta(c) if !c.is_empty() => {
                            if ttft_ms.is_none() {
                                ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                            }
                            let f = Self::format_sse_token(
                                seq,
                                &round_run_id,
                                &round_msg_id,
                                &c,
                                None,
                            );
                            seq += 1;
                            Some(f)
                        }
                        // Complete tool calls are accumulated and emitted once args form a JSON object.
                        LlmStreamEvent::ToolCallDelta { .. }
                        | LlmStreamEvent::ReasoningDelta(_)
                        | LlmStreamEvent::ContentDelta(_)
                        | LlmStreamEvent::Usage { .. }
                        | LlmStreamEvent::Done { .. } => None,
                    };
                    if let Some(frame) = frame {
                        if !send_frame(&round_tx, frame).await {
                            alive = false;
                            break;
                        }
                    }
                }
                alive
            };
            let stream_fut = stream_chat_completion_to_channel(&loop_req, ev_tx);
            let (round_result, round_alive) = tokio::join!(stream_fut, forward_fut);
            client_alive = round_alive;

            let _ = send_frame(
                &tx,
                Self::format_sse_node_event(
                    seq,
                    "node_end",
                    &run_id,
                    "llm_stream",
                    Some(&node_task_id),
                ),
            )
            .await;
            seq += 1;

            let summary = match round_result {
                Ok(s) => s,
                Err(err) => {
                    stream_err = Some(err);
                    break;
                }
            };
            total_tokens_acc = total_tokens_acc.saturating_add(summary.total_tokens);
            if !summary.content.is_empty() {
                final_content.push_str(&summary.content);
            }
            if !summary.reasoning_content.is_empty() {
                if !final_reasoning.is_empty() {
                    final_reasoning.push('\n');
                }
                final_reasoning.push_str(&summary.reasoning_content);
            }
            if !client_alive {
                break;
            }
            if summary.tool_calls.is_empty() || round == MAX_TOOL_ROUNDS {
                final_finish_reason = summary.finish_reason;
                break;
            }

            loop_req.messages.push(build_assistant_tool_calls_message(
                round,
                summary.content.clone(),
                &summary.tool_calls,
            ));

            if !visited_nodes.iter().any(|n| n == "tools") {
                visited_nodes.push("tools".to_string());
            }
            let tool_node_task = format!("tools_round_{round}");
            client_alive = send_frame(
                &tx,
                Self::format_sse_node_event(seq, "node_start", &run_id, "tools", Some(&tool_node_task)),
            )
            .await;
            seq += 1;

            for tc in &summary.tool_calls {
                let tc_id = if tc.id.trim().is_empty() {
                    format!("call_{}_{}", round, tc.index)
                } else {
                    tc.id.clone()
                };
                let args_val = parse_tool_args_object(&tc.arguments);
                let args_json = args_val.to_string();
                if !send_frame(
                    &tx,
                    Self::format_sse_tool_call(
                        seq,
                        &run_id,
                        &stream_msg_id,
                        &tc_id,
                        &tc.name,
                        &args_json,
                    ),
                )
                .await
                {
                    client_alive = false;
                    break;
                }
                seq += 1;

                if tc.name == "ask_human" {
                    match create_ask_human_hitl(
                        self.pg.as_ref(),
                        &principal.user_id,
                        conv_id,
                        &run_id,
                        user_msg_id.as_deref(),
                        &tc_id,
                        &args_val,
                    )
                    .await
                    {
                        Ok(intr) => {
                            let res_text = format!("等待用户确认：{}", intr.title);
                            let result_json = json!({
                                "output": res_text,
                                "is_error": false,
                                "interrupt_id": intr.interrupt_id,
                            })
                            .to_string();
                            executed_tool_calls.push(ExecutedToolRecord {
                                name: tc.name.clone(),
                                args_json,
                                result_json,
                                status: "pending",
                            });
                            if !send_frame(
                                &tx,
                                Self::format_sse_interrupt(
                                    seq,
                                    &run_id,
                                    &intr.interrupt_id,
                                    &intr.kind,
                                    &intr.title,
                                    intr.description.as_deref(),
                                    &intr.payload_json,
                                ),
                            )
                            .await
                            {
                                client_alive = false;
                            }
                            seq += 1;
                            final_finish_reason = "interrupt".to_string();
                            pending_interrupt = Some(intr);
                            break;
                        }
                        Err(err) => {
                            let result_json = json!({
                                "output": err,
                                "is_error": true,
                            })
                            .to_string();
                            executed_tool_calls.push(ExecutedToolRecord {
                                name: tc.name.clone(),
                                args_json,
                                result_json,
                                status: "failed",
                            });
                            let _ = send_frame(
                                &tx,
                                Self::format_sse_tool_result(
                                    seq, &run_id, &tc_id, &tc.name, &err, true, None,
                                ),
                            )
                            .await;
                            seq += 1;
                            loop_req
                                .messages
                                .push(StreamChatMessage::tool_result(&tc_id, &tc.name, &err));
                        }
                    }
                    continue;
                }

                let exec = execute_chat_tool(self, &principal.user_id, &kb_ids, &tc.name, &args_val).await;
                let sources_json = (!exec.sources.is_empty()).then(|| format_sources_json(&exec.sources));
                let result_json =
                    build_tool_result_record_json(&exec.output, exec.is_error, sources_json.as_deref());
                executed_tool_calls.push(ExecutedToolRecord {
                    name: tc.name.clone(),
                    args_json,
                    result_json,
                    status: if exec.is_error { "failed" } else { "succeeded" },
                });
                if !send_frame(
                    &tx,
                    Self::format_sse_tool_result(
                        seq,
                        &run_id,
                        &tc_id,
                        &tc.name,
                        &exec.output,
                        exec.is_error,
                        sources_json.as_deref(),
                    ),
                )
                .await
                {
                    client_alive = false;
                    break;
                }
                seq += 1;
                loop_req
                    .messages
                    .push(StreamChatMessage::tool_result(&tc_id, &tc.name, &exec.output));
            }

            let _ = send_frame(
                &tx,
                Self::format_sse_node_event(seq, "node_end", &run_id, "tools", Some(&tool_node_task)),
            )
            .await;
            seq += 1;

            if pending_interrupt.is_some() || !client_alive {
                break;
            }
        }

        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        if let Some(err) = stream_err {
            self.finish_tracked_run_attempt(
                tracked_run_id.as_deref(),
                crate::modules::conversations_pg::RunTerminalStatus::Error,
                Some("UPSTREAM_LLM_ERROR"),
                Some(&err),
            )
            .await;
            if client_alive {
                let _ = send_frame(&tx, Self::format_sse_error(seq, &run_id, "UPSTREAM_LLM_ERROR", &err)).await;
            }
            return Ok(());
        }

        self.record_chat_quota_if_needed(&principal.user_id, &chosen_model_id, total_tokens_acc)
            .await;

        let persisted_content = if !final_content.trim().is_empty() {
            final_content.clone()
        } else if let Some(ref intr) = pending_interrupt {
            format!("等待你的确认：{}", intr.title)
        } else {
            String::new()
        };

        let final_msg_id = if !persisted_content.is_empty() || !executed_tool_calls.is_empty() {
            let saved_id = self
                .conversations
                .add_message_rich(
                    conv_id,
                    "assistant",
                    &persisted_content,
                    (!final_reasoning.trim().is_empty()).then_some(final_reasoning.as_str()),
                    Some(&chosen_model_id),
                    duration_ms,
                )
                .await
                .map(|m| m.id)
                .unwrap_or_else(|_| stream_msg_id.clone());
            for tc in executed_tool_calls {
                let _ = self
                    .conversations
                    .add_tool_call(
                        conv_id,
                        &saved_id,
                        &tc.name,
                        &tc.args_json,
                        Some(tc.result_json),
                        tc.status,
                    )
                    .await;
            }
            saved_id
        } else {
            stream_msg_id.clone()
        };

        if !final_content.trim().is_empty() {
            self.enqueue_post_turn_outbox(
                &principal.user_id,
                conv_id,
                &final_msg_id,
                "text",
                &user_text,
                &final_content,
            )
            .await;
        }

        let mut immediate_title: Option<String> = None;
        let auto_title_rx = if is_first_turn {
            if let Some(ref rtitle) = router_title {
                if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.parse::<i64>()) {
                    match crate::modules::conversations_pg::PgConversationExt::apply_auto_title(
                        pg, uid, conv_id, rtitle,
                    )
                    .await
                    {
                        Ok(true) => {
                            immediate_title = Some(rtitle.clone());
                            None
                        }
                        Ok(false) => None,
                        Err(_) => self.maybe_spawn_auto_title(
                            &principal.user_id,
                            conv_id,
                            &user_text,
                            &persisted_content,
                            &stream_req,
                        ),
                    }
                } else {
                    None
                }
            } else {
                self.maybe_spawn_auto_title(
                    &principal.user_id,
                    conv_id,
                    &user_text,
                    &persisted_content,
                    &stream_req,
                )
            }
        } else {
            None
        };

        visited_nodes.push("llm_stream".to_string());
        turn_state.total_tokens = total_tokens_acc;
        turn_state.finish_reason = Some(final_finish_reason.clone());
        turn_state.message_count += 1;
        turn_state.ttft_ms = ttft_ms;
        turn_state.duration_ms = duration_ms;
        let graph_status = if pending_interrupt.is_some() {
            ai_runtime::graph::GraphRunStatus::Interrupted
        } else {
            ai_runtime::graph::GraphRunStatus::Completed
        };
        let done_status_str = if pending_interrupt.is_some() {
            "interrupted"
        } else {
            "completed"
        };
        let term_status = if pending_interrupt.is_some() {
            crate::modules::conversations_pg::RunTerminalStatus::Interrupted
        } else if !client_alive {
            crate::modules::conversations_pg::RunTerminalStatus::Cancelled
        } else {
            crate::modules::conversations_pg::RunTerminalStatus::Completed
        };
        self.finish_tracked_run_attempt(tracked_run_id.as_deref(), term_status, None, None)
            .await;
        let done_values = turn_state.to_values_json(&visited_nodes, graph_status);
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "done",
            graph_status,
            "llm_stream",
            Vec::new(),
            &visited_nodes,
            done_values.clone(),
        )
        .await;

        if client_alive {
            let applied_title = if immediate_title.is_some() {
                immediate_title
            } else if let Some(rx) = auto_title_rx {
                tokio::time::timeout(std::time::Duration::from_secs(4), rx)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
            } else {
                None
            };
            if let Some(title) = applied_title {
                let _ = send_frame(
                    &tx,
                    Self::format_sse_thread_title(seq, &run_id, conv_id, &title),
                )
                .await;
                seq += 1;
            }
            if send_frame(
                &tx,
                Self::format_sse_state_update(seq, &run_id, &[], &done_values),
            )
            .await
            {
                seq += 1;
                let _ = send_frame(
                    &tx,
                    Self::format_sse_done(
                        seq,
                        &run_id,
                        done_status_str,
                        Some(&final_msg_id),
                        &final_finish_reason,
                        ttft_ms,
                        duration_ms,
                    ),
                )
                .await;
            }
        }
        Ok(())
    }
}
