//! OpenAI-compatible streaming chat DTOs, payload builder, and incremental SSE parser.

use std::collections::BTreeMap;

use crate::json::{json_string, parse_json, JsonValue};
use crate::llm::{LlmChatMessage, UpstreamChatTarget};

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

/// Single-pass OpenAI SSE `data:` parser: parses JSON once, checks for upstream `error` payloads,
/// and decodes all [`LlmStreamEvent`]s without double-parsing.
pub(super) fn parse_openai_sse_data_line_checked(
    data: &str,
) -> Result<Vec<LlmStreamEvent>, String> {
    let trimmed = data.trim();
    let payload = trimmed
        .strip_prefix("data:")
        .map(|s| s.trim())
        .unwrap_or(trimmed);

    if payload.is_empty() {
        return Ok(Vec::new());
    }
    if payload == "[DONE]" {
        return Ok(vec![LlmStreamEvent::Done {
            finish_reason: "stop".to_string(),
        }]);
    }

    let val = match parse_json(payload) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };

    if let Some(err_msg) = extract_upstream_error(&val) {
        return Err(format!("上游模型报错: {}", err_msg));
    }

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

    Ok(events)
}

/// Pure function that parses a single OpenAI SSE `data:` payload (without the `data:` prefix,
/// though a leading `data:` prefix is also tolerated) into zero or more [`LlmStreamEvent`]s.
///
/// Fault-tolerant: malformed JSON or empty payloads return an empty `Vec` instead of panicking.
pub fn parse_openai_sse_data_line(data: &str) -> Vec<LlmStreamEvent> {
    parse_openai_sse_data_line_checked(data).unwrap_or_default()
}

pub(super) fn extract_upstream_error(val: &JsonValue) -> Option<String> {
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

pub(super) fn apply_event_to_state(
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
