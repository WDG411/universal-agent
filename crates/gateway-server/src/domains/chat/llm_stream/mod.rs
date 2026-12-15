//! Incremental async OpenAI-compatible SSE streaming client backed by `reqwest::Client`
//! and `futures_util::StreamExt`.
//!
//! Features:
//! - True line-by-line incremental SSE parsing via `reqwest::Response::bytes_stream()`.
//! - Strict separation of `delta.reasoning_content` (`ReasoningDelta`), `delta.content`
//!   (`ContentDelta`), `delta.tool_calls` (`ToolCallDelta`), `usage` (`Usage`), and `Done`.
//! - Hard cancellation: when `on_event` returns `false`, immediately breaks and drops the
//!   stream/response and returns a cancelled [`StreamChatSummary`].
//! - Full parameter passthrough: `temperature`, `max_tokens`, `disable_thinking`, and optional
//!   OpenAI `tools` JSON definitions.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;

use crate::json::parse_json;

fn stream_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(30))
            .build()
            .expect("failed to initialize llm_stream reqwest async client")
    })
}

mod parse;
pub use parse::{
    build_stream_request_payload, parse_openai_sse_data_line, AccumulatedToolCall,
    LlmStreamEvent, StreamChatMessage, StreamChatRequest, StreamChatSummary,
};
use parse::{apply_event_to_state, extract_upstream_error};


/// Streams an OpenAI-compatible `/chat/completions` response incrementally line-by-line
/// over async `reqwest::Response::bytes_stream()`.
///
/// Calls `on_event` immediately as each SSE `data:` frame is received. If `on_event` returns
/// `false`, the stream is immediately dropped (hard cancel) and a [`StreamChatSummary`] with
/// `cancelled = true` is returned.
/// Streams an OpenAI-compatible `/chat/completions` response directly into a bounded
/// `tokio::sync::mpsc::Sender<LlmStreamEvent>`, applying true async TCP backpressure
/// when the downstream SSE client is slow and cancelling immediately when the receiver drops.
pub async fn stream_chat_completion_to_channel(
    req: &StreamChatRequest,
    ev_tx: tokio::sync::mpsc::Sender<LlmStreamEvent>,
) -> Result<StreamChatSummary, String> {
    let url = req.chat_completions_url()?;
    let payload = build_stream_request_payload(req);
    let max_time = if req.timeout_secs == 0 { 180 } else { req.timeout_secs };

    let mut req_builder = stream_http_client()
        .post(&url)
        .timeout(Duration::from_secs(max_time))
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream");

    if let Some(ref key) = req.api_key {
        let k = key.trim();
        if !k.is_empty() {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", k));
        }
    }

    let resp = req_builder
        .body(payload)
        .send()
        .await
        .map_err(|e| format!("上游模型请求失败: {}", e))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if let Ok(val) = parse_json(body.trim()) {
            if let Some(err_msg) = extract_upstream_error(&val) {
                return Err(format!("上游模型报错: {}", err_msg));
            }
        }
        let snippet: String = body.trim().chars().take(240).collect();
        return Err(if snippet.is_empty() {
            format!("上游模型请求失败: HTTP {}", status.as_u16())
        } else {
            format!("上游模型请求失败 (HTTP {}): {}", status.as_u16(), snippet)
        });
    }

    let mut stream = resp.bytes_stream();
    let mut line_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut content = String::new();
    let mut reasoning_content = String::new();
    let mut tool_calls_map: BTreeMap<usize, AccumulatedToolCall> = BTreeMap::new();
    let mut prompt_tokens: u64 = 0;
    let mut completion_tokens: u64 = 0;
    let mut total_tokens: u64 = 0;
    let mut finish_reason = String::new();
    let mut done_emitted = false;
    let mut cancelled = false;
    let mut reached_done = false;
    let mut raw_non_sse = String::new();

    'outer: while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("上游模型流式读取失败: {}", e))?;
        line_buf.extend_from_slice(&chunk);
        while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
            let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&raw_line);
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with(':')
                || trimmed.starts_with("event:")
                || trimmed.starts_with("id:")
                || trimmed.starts_with("retry:")
            {
                continue;
            }
            if let Some(data_raw) = trimmed.strip_prefix("data:") {
                let data = data_raw.trim();
                if data != "[DONE]" {
                    if let Ok(val) = parse_json(data) {
                        if let Some(err_msg) = extract_upstream_error(&val) {
                            return Err(format!("上游模型报错: {}", err_msg));
                        }
                    }
                }
                for ev in parse_openai_sse_data_line(data) {
                    if matches!(ev, LlmStreamEvent::Done { .. }) {
                        if done_emitted {
                            continue;
                        }
                        done_emitted = true;
                    }
                    apply_event_to_state(
                        &ev,
                        &mut content,
                        &mut reasoning_content,
                        &mut tool_calls_map,
                        &mut prompt_tokens,
                        &mut completion_tokens,
                        &mut total_tokens,
                        &mut finish_reason,
                    );
                    if ev_tx.send(ev).await.is_err() {
                        cancelled = true;
                        break 'outer;
                    }
                }
                if data == "[DONE]" {
                    reached_done = true;
                    break 'outer;
                }
            } else {
                raw_non_sse.push_str(trimmed);
                raw_non_sse.push('\n');
            }
        }
    }

    if !cancelled && !reached_done && !line_buf.is_empty() {
        let tail = String::from_utf8_lossy(&line_buf);
        let trimmed = tail.trim();
        if let Some(data_raw) = trimmed.strip_prefix("data:") {
            let data = data_raw.trim();
            for ev in parse_openai_sse_data_line(data) {
                apply_event_to_state(
                    &ev,
                    &mut content,
                    &mut reasoning_content,
                    &mut tool_calls_map,
                    &mut prompt_tokens,
                    &mut completion_tokens,
                    &mut total_tokens,
                    &mut finish_reason,
                );
                let _ = ev_tx.send(ev).await;
            }
        } else if !trimmed.is_empty() {
            raw_non_sse.push_str(trimmed);
        }
    }

    if !cancelled && content.is_empty() && reasoning_content.is_empty() && tool_calls_map.is_empty() {
        let fallback_json = raw_non_sse.trim();
        if !fallback_json.is_empty() {
            if let Ok(val) = parse_json(fallback_json) {
                if let Some(err_msg) = extract_upstream_error(&val) {
                    return Err(format!("上游模型报错: {}", err_msg));
                }
                if let Some(c) = val
                    .get("choices")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("message"))
                    .and_then(|m| m.get_str("content"))
                {
                    content = c.to_string();
                    let _ = ev_tx.send(LlmStreamEvent::ContentDelta(content.clone())).await;
                }
            }
        }
    }

    if total_tokens == 0 {
        total_tokens = prompt_tokens.saturating_add(completion_tokens);
    }
    if finish_reason.is_empty() {
        finish_reason = if cancelled {
            "cancelled".to_string()
        } else if !tool_calls_map.is_empty() {
            "tool_calls".to_string()
        } else {
            "stop".to_string()
        };
    }

    Ok(StreamChatSummary {
        content,
        reasoning_content,
        tool_calls: tool_calls_map.into_values().collect(),
        prompt_tokens,
        completion_tokens,
        total_tokens,
        finish_reason,
        cancelled,
    })
}

pub async fn stream_chat_completion_incremental<F>(
    req: &StreamChatRequest,
    mut on_event: F,
) -> Result<StreamChatSummary, String>
where
    F: FnMut(LlmStreamEvent) -> bool,
{
    let url = req.chat_completions_url()?;
    let payload = build_stream_request_payload(req);
    let max_time = if req.timeout_secs == 0 {
        180
    } else {
        req.timeout_secs
    };

    let mut req_builder = stream_http_client()
        .post(&url)
        .timeout(Duration::from_secs(max_time))
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream");

    if let Some(ref key) = req.api_key {
        let k = key.trim();
        if !k.is_empty() {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", k));
        }
    }

    let resp = req_builder
        .body(payload)
        .send()
        .await
        .map_err(|e| format!("上游模型请求失败: {}", e))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if let Ok(val) = parse_json(body.trim()) {
            if let Some(err_msg) = extract_upstream_error(&val) {
                return Err(format!("上游模型报错: {}", err_msg));
            }
        }
        let snippet: String = body.trim().chars().take(240).collect();
        return Err(if snippet.is_empty() {
            format!("上游模型请求失败: HTTP {}", status.as_u16())
        } else {
            format!("上游模型请求失败 (HTTP {}): {}", status.as_u16(), snippet)
        });
    }

    let mut stream = resp.bytes_stream();
    let mut line_buf: Vec<u8> = Vec::with_capacity(4096);

    let mut content = String::new();
    let mut reasoning_content = String::new();
    let mut tool_calls_map: BTreeMap<usize, AccumulatedToolCall> = BTreeMap::new();
    let mut prompt_tokens: u64 = 0;
    let mut completion_tokens: u64 = 0;
    let mut total_tokens: u64 = 0;
    let mut finish_reason = String::new();
    let mut done_emitted = false;
    let mut cancelled = false;
    let mut reached_done = false;
    let mut raw_non_sse = String::new();

    let mut process_line = |line: &str| -> Result<(bool, bool), String> {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with(':')
            || trimmed.starts_with("event:")
            || trimmed.starts_with("id:")
            || trimmed.starts_with("retry:")
        {
            return Ok((false, false));
        }

        let mut line_cancelled = false;
        let mut line_done = false;
        if let Some(data_raw) = trimmed.strip_prefix("data:") {
            let data = data_raw.trim();
            if data != "[DONE]" {
                if let Ok(val) = parse_json(data) {
                    if let Some(err_msg) = extract_upstream_error(&val) {
                        return Err(format!("上游模型报错: {}", err_msg));
                    }
                }
            }

            let events = parse_openai_sse_data_line(data);
            for ev in events {
                if matches!(ev, LlmStreamEvent::Done { .. }) {
                    if done_emitted {
                        continue;
                    }
                    done_emitted = true;
                }
                apply_event_to_state(
                    &ev,
                    &mut content,
                    &mut reasoning_content,
                    &mut tool_calls_map,
                    &mut prompt_tokens,
                    &mut completion_tokens,
                    &mut total_tokens,
                    &mut finish_reason,
                );
                if !on_event(ev) {
                    line_cancelled = true;
                    break;
                }
            }

            if data == "[DONE]" {
                line_done = true;
            }
        } else {
            raw_non_sse.push_str(trimmed);
            raw_non_sse.push('\n');
        }
        Ok((line_cancelled, line_done))
    };

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("读取上游流失败: {}", e))?;
        line_buf.extend_from_slice(&chunk);
        while let Some(nl_pos) = line_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = line_buf.drain(..=nl_pos).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            let (c, d) = process_line(&line)?;
            cancelled |= c;
            reached_done |= d;
            if cancelled || reached_done {
                break;
            }
        }
        if cancelled || reached_done {
            break;
        }
    }
    if !cancelled && !reached_done && !line_buf.is_empty() {
        let line = String::from_utf8_lossy(&line_buf);
        let (c, _) = process_line(&line)?;
        cancelled |= c;
    }

    if cancelled {
        return Ok(StreamChatSummary {
            content,
            reasoning_content,
            tool_calls: tool_calls_map.into_values().collect(),
            finish_reason: "cancelled".to_string(),
            prompt_tokens,
            completion_tokens,
            total_tokens,
            cancelled: true,
        });
    }

    // Handle non-streaming JSON fallback or upstream JSON error envelope
    if content.is_empty()
        && reasoning_content.is_empty()
        && tool_calls_map.is_empty()
        && !raw_non_sse.trim().is_empty()
    {
        if let Ok(val) = parse_json(raw_non_sse.trim()) {
            if let Some(err_msg) = extract_upstream_error(&val) {
                return Err(format!("上游模型报错: {}", err_msg));
            }
            if let Some(choices) = val.get("choices").and_then(|c| c.as_array()) {
                if let Some(first) = choices.first() {
                    if let Some(msg) = first.get("message") {
                        if let Some(r) = msg.get_str("reasoning_content") {
                            if !r.is_empty() {
                                let ev = LlmStreamEvent::ReasoningDelta(r.to_string());
                                apply_event_to_state(
                                    &ev,
                                    &mut content,
                                    &mut reasoning_content,
                                    &mut tool_calls_map,
                                    &mut prompt_tokens,
                                    &mut completion_tokens,
                                    &mut total_tokens,
                                    &mut finish_reason,
                                );
                                if !on_event(ev) {
                                    cancelled = true;
                                }
                            }
                        }
                        if !cancelled {
                            if let Some(c) = msg.get_str("content") {
                                if !c.is_empty() {
                                    let ev = LlmStreamEvent::ContentDelta(c.to_string());
                                    apply_event_to_state(
                                        &ev,
                                        &mut content,
                                        &mut reasoning_content,
                                        &mut tool_calls_map,
                                        &mut prompt_tokens,
                                        &mut completion_tokens,
                                        &mut total_tokens,
                                        &mut finish_reason,
                                    );
                                    if !on_event(ev) {
                                        cancelled = true;
                                    }
                                }
                            }
                        }
                    }
                    if !cancelled {
                        if let Some(fr) = first.get_str("finish_reason") {
                            finish_reason = fr.to_string();
                        }
                    }
                }
            }
        } else {
            return Err(format!(
                "上游返回非预期响应: {}",
                raw_non_sse.chars().take(240).collect::<String>()
            ));
        }
    }

    if !cancelled
        && content.is_empty()
        && reasoning_content.is_empty()
        && tool_calls_map.is_empty()
    {
        return Err("上游模型未返回任何内容，请检查模型 ID 与 API Key".to_string());
    }

    if finish_reason.is_empty() {
        finish_reason = if cancelled {
            "cancelled".to_string()
        } else if !tool_calls_map.is_empty() {
            "tool_calls".to_string()
        } else {
            "stop".to_string()
        };
    }

    Ok(StreamChatSummary {
        content,
        reasoning_content,
        tool_calls: tool_calls_map.into_values().collect(),
        finish_reason,
        prompt_tokens,
        completion_tokens,
        total_tokens,
        cancelled,
    })
}


#[cfg(test)]
mod tests;
