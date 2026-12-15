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

use crate::json::{json_string, parse_json, JsonValue};
use crate::llm::{LlmChatMessage, UpstreamChatTarget};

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

/// Events emitted incrementally as OpenAI-compatible SSE frames arrive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmStreamEvent {
    /// Separated thinking/reasoning token from `delta.reasoning_content`.
    ReasoningDelta(String),
    /// Normal assistant content token from `delta.content`.
    ContentDelta(String),
    /// Incremental tool call fragment from `delta.tool_calls[*]`.
    ToolCallDelta {
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments_delta: String,
    },
    /// Token usage statistics reported by upstream.
    Usage {
        prompt_tokens: u64,
        completion_tokens: u64,
        total_tokens: u64,
    },
    /// Stream completion marker with upstream finish reason (e.g. `stop`, `tool_calls`, `length`).
    Done { finish_reason: String },
}

/// Chat message input supporting plain messages, assistant tool calls, and tool results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamChatMessage {
    pub role: String,
    pub content: String,
    pub tool_call_id: Option<String>,
    pub name: Option<String>,
    /// Optional raw JSON array string for assistant `tool_calls` in multi-turn tool loops.
    pub tool_calls_json: Option<String>,
}

impl StreamChatMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            tool_call_id: None,
            name: None,
            tool_calls_json: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
            tool_calls_json: None,
        }
    }
}

impl From<&LlmChatMessage> for StreamChatMessage {
    fn from(m: &LlmChatMessage) -> Self {
        Self::new(m.role.clone(), m.content.clone())
    }
}

/// Request parameters for incremental OpenAI-compatible streaming chat completion.
#[derive(Debug, Clone)]
pub struct StreamChatRequest {
    pub provider: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub messages: Vec<StreamChatMessage>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub disable_thinking: bool,
    /// Optional raw JSON array string of OpenAI tool definitions.
    pub tools_json: Option<String>,
    /// Whether to request `stream_options: {"include_usage": true}`.
    pub include_usage: bool,
    /// Total curl timeout in seconds (defaults to 180 when 0).
    pub timeout_secs: u64,
}

impl StreamChatRequest {
    /// Build a [`StreamChatRequest`] from an existing [`UpstreamChatTarget`].
    pub fn from_target(
        target: &UpstreamChatTarget,
        messages: Vec<StreamChatMessage>,
        disable_thinking: bool,
    ) -> Self {
        Self {
            provider: target.provider.clone(),
            base_url: target.base_url.clone(),
            api_key: target.api_key.clone(),
            model: target.upstream_name.clone(),
            messages,
            temperature: target.temperature,
            max_tokens: target.max_tokens,
            disable_thinking,
            tools_json: None,
            include_usage: true,
            timeout_secs: 180,
        }
    }

    /// Resolve the full `/chat/completions` URL using explicit `base_url` or provider default.
    pub fn chat_completions_url(&self) -> Result<String, String> {
        let base = if self.base_url.trim().is_empty() {
            UpstreamChatTarget::default_base_url_for(&self.provider)
        } else {
            self.base_url.trim()
        };
        if base.is_empty() {
            return Err("平台未配置 Base URL".to_string());
        }
        let trimmed = base.trim_end_matches('/');
        if trimmed.ends_with("/chat/completions") {
            Ok(trimmed.to_string())
        } else {
            Ok(format!("{}/chat/completions", trimmed))
        }
    }
}

/// Reassembled tool call accumulated from incremental [`LlmStreamEvent::ToolCallDelta`] frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccumulatedToolCall {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Aggregated summary returned when [`stream_chat_completion_incremental`] finishes or is cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamChatSummary {
    pub content: String,
    pub reasoning_content: String,
    pub tool_calls: Vec<AccumulatedToolCall>,
    pub finish_reason: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cancelled: bool,
}

/// Serialize a [`StreamChatRequest`] into an OpenAI-compatible JSON request body.
pub fn build_stream_request_payload(req: &StreamChatRequest) -> String {
    let msg_json: Vec<String> = req
        .messages
        .iter()
        .map(|m| {
            let mut obj = format!(
                r#"{{"role":{},"content":{}"#,
                json_string(&m.role),
                json_string(&m.content)
            );
            if let Some(ref tc_id) = m.tool_call_id {
                if !tc_id.trim().is_empty() {
                    obj.push_str(&format!(r#","tool_call_id":{}"#, json_string(tc_id)));
                }
            }
            if let Some(ref name) = m.name {
                if !name.trim().is_empty() {
                    obj.push_str(&format!(r#","name":{}"#, json_string(name)));
                }
            }
            if let Some(ref tc_arr) = m.tool_calls_json {
                let trimmed = tc_arr.trim();
                if trimmed.starts_with('[') && trimmed.ends_with(']') {
                    obj.push_str(&format!(r#","tool_calls":{}"#, trimmed));
                }
            }
            obj.push('}');
            obj
        })
        .collect();

    let mut payload = format!(
        r#"{{"model":{},"stream":true,"messages":[{}]"#,
        json_string(&req.model),
        msg_json.join(",")
    );

    if req.include_usage {
        payload.push_str(r#","stream_options":{"include_usage":true}"#);
    }
    if let Some(temp) = req.temperature {
        payload.push_str(&format!(r#","temperature":{}"#, temp));
    }
    if let Some(mt) = req.max_tokens {
        payload.push_str(&format!(r#","max_tokens":{}"#, mt));
    }
    if req.disable_thinking {
        match req.provider.trim().to_ascii_lowercase().as_str() {
            "ollama" => payload.push_str(r#","think":false"#),
            _ => payload.push_str(r#","enable_thinking":false"#),
        }
    }
    if let Some(ref tools) = req.tools_json {
        let trimmed = tools.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed != "[]" {
            payload.push_str(&format!(r#","tools":{}"#, trimmed));
        }
    }
    payload.push('}');
    payload
}

/// Pure function that parses a single OpenAI SSE `data:` payload (without the `data:` prefix,
/// though a leading `data:` prefix is also tolerated) into zero or more [`LlmStreamEvent`]s.
///
/// Fault-tolerant: malformed JSON or empty payloads return an empty `Vec` instead of panicking.
pub fn parse_openai_sse_data_line(data: &str) -> Vec<LlmStreamEvent> {
    let trimmed = data.trim();
    let payload = trimmed
        .strip_prefix("data:")
        .map(|s| s.trim())
        .unwrap_or(trimmed);

    if payload.is_empty() {
        return Vec::new();
    }
    if payload == "[DONE]" {
        return vec![LlmStreamEvent::Done {
            finish_reason: "stop".to_string(),
        }];
    }

    let val = match parse_json(payload) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let mut events = Vec::new();
    let mut finish_reason: Option<String> = None;

    if let Some(choices) = val.get("choices").and_then(|c| c.as_array()) {
        if let Some(first) = choices.first() {
            if let Some(delta) = first.get("delta") {
                if let Some(reasoning) = delta.get_str("reasoning_content") {
                    if !reasoning.is_empty() {
                        events.push(LlmStreamEvent::ReasoningDelta(reasoning.to_string()));
                    }
                }
                if let Some(content) = delta.get_str("content") {
                    if !content.is_empty() {
                        events.push(LlmStreamEvent::ContentDelta(content.to_string()));
                    }
                }
                if let Some(tool_calls) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                    for (pos, tc) in tool_calls.iter().enumerate() {
                        let index = tc.get_u64("index").map(|n| n as usize).unwrap_or(pos);
                        let id = tc
                            .get_str("id")
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let func = tc.get("function");
                        let name = func
                            .and_then(|f| f.get_str("name"))
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let arguments_delta = func
                            .and_then(|f| f.get_str("arguments"))
                            .unwrap_or("")
                            .to_string();

                        if id.is_some() || name.is_some() || !arguments_delta.is_empty() {
                            events.push(LlmStreamEvent::ToolCallDelta {
                                index,
                                id,
                                name,
                                arguments_delta,
                            });
                        }
                    }
                }
            }

            if let Some(fr) = first.get_str("finish_reason") {
                if !fr.is_empty() {
                    finish_reason = Some(fr.to_string());
                }
            }
        }
    }

    if let Some(usage) = val.get("usage") {
        if usage.as_object().is_some() {
            let prompt_tokens = usage.get_u64("prompt_tokens").unwrap_or(0);
            let completion_tokens = usage.get_u64("completion_tokens").unwrap_or(0);
            let total_tokens = usage
                .get_u64("total_tokens")
                .unwrap_or(prompt_tokens.saturating_add(completion_tokens));
            events.push(LlmStreamEvent::Usage {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            });
        }
    }

    if let Some(fr) = finish_reason {
        events.push(LlmStreamEvent::Done { finish_reason: fr });
    }

    events
}

fn extract_upstream_error(val: &JsonValue) -> Option<String> {
    let err = val.get("error")?;
    if let Some(msg) = err.get_str("message") {
        let code = err.get_str("code").or_else(|| err.get_str("type"));
        return Some(match code {
            Some(c) if !c.is_empty() => format!("[{}] {}", c, msg),
            _ => msg.to_string(),
        });
    }
    if let Some(msg) = err.as_str() {
        return Some(msg.to_string());
    }
    Some("上游模型服务返回错误".to_string())
}

fn apply_event_to_state(
    ev: &LlmStreamEvent,
    content: &mut String,
    reasoning: &mut String,
    tool_calls_map: &mut BTreeMap<usize, AccumulatedToolCall>,
    prompt_tokens: &mut u64,
    completion_tokens: &mut u64,
    total_tokens: &mut u64,
    finish_reason: &mut String,
) {
    match ev {
        LlmStreamEvent::ReasoningDelta(s) => reasoning.push_str(s),
        LlmStreamEvent::ContentDelta(s) => content.push_str(s),
        LlmStreamEvent::ToolCallDelta {
            index,
            id,
            name,
            arguments_delta,
        } => {
            let entry = tool_calls_map
                .entry(*index)
                .or_insert_with(|| AccumulatedToolCall {
                    index: *index,
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
            if let Some(ref call_id) = id {
                entry.id = call_id.clone();
            }
            if let Some(ref fn_name) = name {
                entry.name.push_str(fn_name);
            }
            if !arguments_delta.is_empty() {
                entry.arguments.push_str(arguments_delta);
            }
        }
        LlmStreamEvent::Usage {
            prompt_tokens: pt,
            completion_tokens: ct,
            total_tokens: tt,
        } => {
            *prompt_tokens = *pt;
            *completion_tokens = *ct;
            *total_tokens = *tt;
        }
        LlmStreamEvent::Done { finish_reason: fr } => {
            if !fr.is_empty() {
                *finish_reason = fr.clone();
            }
        }
    }
}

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
mod tests {
    use super::*;

    #[test]
    fn parses_plain_content_delta() {
        let line = r#"{"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"你好，世界"},"finish_reason":null}]}"#;
        let events = parse_openai_sse_data_line(line);
        assert_eq!(
            events,
            vec![LlmStreamEvent::ContentDelta("你好，世界".to_string())]
        );
    }

    #[test]
    fn separates_reasoning_content_and_content() {
        let line = r#"{"choices":[{"index":0,"delta":{"reasoning_content":"先分析需求...","content":"结论如下"},"finish_reason":null}]}"#;
        let events = parse_openai_sse_data_line(line);
        assert_eq!(
            events,
            vec![
                LlmStreamEvent::ReasoningDelta("先分析需求...".to_string()),
                LlmStreamEvent::ContentDelta("结论如下".to_string()),
            ]
        );
    }

    #[test]
    fn parses_incremental_tool_call_fragments() {
        let chunk1 = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"search_knowledge_base","arguments":"{\"query\":"}}]},"finish_reason":null}]}"#;
        let chunk2 = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Rust 网关\"}"}}]},"finish_reason":null}]}"#;
        let chunk3 = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;

        let e1 = parse_openai_sse_data_line(chunk1);
        assert_eq!(
            e1,
            vec![LlmStreamEvent::ToolCallDelta {
                index: 0,
                id: Some("call_abc".to_string()),
                name: Some("search_knowledge_base".to_string()),
                arguments_delta: "{\"query\":".to_string(),
            }]
        );

        let e2 = parse_openai_sse_data_line(chunk2);
        assert_eq!(
            e2,
            vec![LlmStreamEvent::ToolCallDelta {
                index: 0,
                id: None,
                name: None,
                arguments_delta: "\"Rust 网关\"}".to_string(),
            }]
        );

        let e3 = parse_openai_sse_data_line(chunk3);
        assert_eq!(
            e3,
            vec![LlmStreamEvent::Done {
                finish_reason: "tool_calls".to_string()
            }]
        );

        // Verify reassembly via apply_event_to_state
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tc_map = BTreeMap::new();
        let (mut pt, mut ct, mut tt) = (0, 0, 0);
        let mut fr = String::new();
        for ev in e1.into_iter().chain(e2).chain(e3) {
            apply_event_to_state(
                &ev,
                &mut content,
                &mut reasoning,
                &mut tc_map,
                &mut pt,
                &mut ct,
                &mut tt,
                &mut fr,
            );
        }
        assert_eq!(fr, "tool_calls");
        assert_eq!(tc_map.len(), 1);
        let tc = &tc_map[&0];
        assert_eq!(tc.id, "call_abc");
        assert_eq!(tc.name, "search_knowledge_base");
        assert_eq!(tc.arguments, r#"{"query":"Rust 网关"}"#);
    }

    #[test]
    fn parses_usage_and_done_sentinel() {
        let usage_line = r#"{"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":45,"total_tokens":165}}"#;
        let events = parse_openai_sse_data_line(usage_line);
        assert_eq!(
            events,
            vec![LlmStreamEvent::Usage {
                prompt_tokens: 120,
                completion_tokens: 45,
                total_tokens: 165,
            }]
        );

        let done_events = parse_openai_sse_data_line("[DONE]");
        assert_eq!(
            done_events,
            vec![LlmStreamEvent::Done {
                finish_reason: "stop".to_string()
            }]
        );

        // Also tolerates leading `data:` prefix
        let prefixed = parse_openai_sse_data_line("data: [DONE]");
        assert_eq!(prefixed, done_events);
    }

    #[test]
    fn tolerates_invalid_json_and_empty_lines() {
        assert!(parse_openai_sse_data_line("").is_empty());
        assert!(parse_openai_sse_data_line("   ").is_empty());
        assert!(parse_openai_sse_data_line("{not valid json").is_empty());
        assert!(parse_openai_sse_data_line("null").is_empty());
        assert!(parse_openai_sse_data_line(r#"{"choices":[]}"#).is_empty());
    }

    #[test]
    fn builds_payload_with_temperature_max_tokens_and_disable_thinking() {
        let req = StreamChatRequest {
            provider: "dashscope".to_string(),
            base_url: String::new(),
            api_key: Some("sk-test".to_string()),
            model: "qwen3-235b".to_string(),
            messages: vec![StreamChatMessage::new("user", "hi")],
            temperature: Some(0.3),
            max_tokens: Some(1024),
            disable_thinking: true,
            tools_json: None,
            include_usage: true,
            timeout_secs: 60,
        };
        let payload = build_stream_request_payload(&req);
        let parsed = parse_json(&payload).expect("valid JSON payload");
        assert_eq!(parsed.get_str("model"), Some("qwen3-235b"));
        assert_eq!(parsed.get_bool("stream"), Some(true));
        assert_eq!(parsed.get("temperature").and_then(|v| v.as_f64()), Some(0.3));
        assert_eq!(parsed.get_u64("max_tokens"), Some(1024));
        assert_eq!(parsed.get_bool("enable_thinking"), Some(false));
        assert_eq!(
            req.chat_completions_url().unwrap(),
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
        );

        let ollama_req = StreamChatRequest {
            provider: "ollama".to_string(),
            ..req
        };
        let ollama_payload = build_stream_request_payload(&ollama_req);
        let parsed_ollama = parse_json(&ollama_payload).expect("valid ollama JSON");
        assert_eq!(parsed_ollama.get_bool("think"), Some(false));
        assert_eq!(parsed_ollama.get("enable_thinking"), None);
    }
}
