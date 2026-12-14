//! Buffered and live incremental HTTP/1.1 SSE streaming handlers for [`GatewayApp`].

use std::io::Write;
use std::net::TcpStream;

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::http_server::write_http_chunk;
use crate::json::json_string;
use crate::modules::llm_stream::{stream_chat_completion_incremental, LlmStreamEvent};

use super::PreparedChatTurn;

impl GatewayApp {
    pub(crate) fn handle_stream_message(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let PreparedChatTurn {
            principal,
            chosen_model_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
            ..
        } = match self.prepare_chat_stream_turn(req, conv_id) {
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
        }) {
            Ok(s) => s,
            Err(err) => return HttpResponse::error(502, "UPSTREAM_LLM_ERROR", &err),
        };
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        self.record_chat_quota_if_needed(&principal.user_id, &chosen_model_id, summary.total_tokens);

        let assistant_msg = match self
            .conversations
            .add_message(conv_id, "assistant", &summary.content)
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
        );
        if is_first_turn {
            self.maybe_spawn_auto_title(
                &principal.user_id,
                conv_id,
                &user_text,
                &summary.content,
                &stream_req,
            );
        }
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
        );
        sse.push_str(&Self::format_sse_state_update(
            events.len() + 3,
            &run_id,
            &[],
            &done_values,
        ));
        sse.push_str(&Self::format_sse_run_completed(
            events.len() + 4,
            &run_id,
            &assistant_msg.id,
            &summary.finish_reason,
            ttft_ms,
            duration_ms,
        ));
        HttpResponse::sse(200, sse)
    }

    /// True incremental HTTP/1.1 chunked SSE streaming for live TCP connections.
    /// Returns `Ok(())` once the chunked SSE response has been written to `stream`,
    /// or `Err(HttpResponse)` if validation/auth failed before headers were sent.
    pub(crate) fn handle_stream_message_live(
        &self,
        req: &HttpRequest,
        conv_id: &str,
        stream: &mut TcpStream,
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
        } = self.prepare_chat_stream_turn(req, conv_id)?;

        let stream_msg_id = format!("msg_live_{}", user_msg_id.as_deref().unwrap_or("0"));
        let run_id = format!("run_{}", stream_msg_id);
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        if stream.write_all(headers.as_bytes()).is_err() || stream.flush().is_err() {
            return Ok(());
        }

        let start_frame = Self::format_sse_run_started(&run_id, &stream_msg_id);
        if write_http_chunk(stream, &start_frame).is_err() {
            return Ok(());
        }

        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        self.save_turn_checkpoint(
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
        if write_http_chunk(stream, &state_start_frame).is_err() {
            return Ok(());
        }

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut seq: usize = 3;
        let mut client_alive = true;
        let stream_result = stream_chat_completion_incremental(&stream_req, |ev| {
            let maybe_frame = match ev {
                LlmStreamEvent::ReasoningDelta(r) if !r.is_empty() => Some(("reasoning", r)),
                LlmStreamEvent::ContentDelta(c) if !c.is_empty() => Some(("delta", c)),
                _ => None,
            };
            if let Some((ev_type, text)) = maybe_frame {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                }
                let frame = Self::format_sse_delta(seq, ev_type, &stream_msg_id, &text);
                seq += 1;
                if write_http_chunk(stream, &frame).is_err() {
                    client_alive = false;
                    return false;
                }
            }
            true
        });
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        match stream_result {
            Ok(summary) => {
                self.record_chat_quota_if_needed(
                    &principal.user_id,
                    &chosen_model_id,
                    summary.total_tokens,
                );
                let final_msg_id = if !summary.content.is_empty() {
                    self.conversations
                        .add_message(conv_id, "assistant", &summary.content)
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
                );
                if is_first_turn {
                    self.maybe_spawn_auto_title(
                        &principal.user_id,
                        conv_id,
                        &user_text,
                        &summary.content,
                        &stream_req,
                    );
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
                );
                if client_alive {
                    let state_done_frame =
                        Self::format_sse_state_update(seq, &run_id, &[], &done_values);
                    seq += 1;
                    let _ = write_http_chunk(stream, &state_done_frame);
                    let done_frame = Self::format_sse_run_completed(
                        seq,
                        &run_id,
                        &final_msg_id,
                        &summary.finish_reason,
                        ttft_ms,
                        duration_ms,
                    );
                    let _ = write_http_chunk(stream, &done_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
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
                    let _ = write_http_chunk(stream, &err_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        Ok(())
    }
}
