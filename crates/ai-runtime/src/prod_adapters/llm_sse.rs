//! OpenAI / DashScope compatible streaming SSE LLM adapter.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::agent::{
    AgentError, LlmClient, LlmEvent, LlmRequest, Role, TokenUsage, ToolCallRequest,
};
use crate::http_client::{HttpClient, HttpClientConfig, HttpError, HttpRequest};
use crate::json_lite::{obj_get, obj_get_str, obj_get_u64, parse_json, push_json_string, JsonValue};

/// Configuration for `OpenAiSseLlmClient`.
#[derive(Debug, Clone)]
pub struct OpenAiSseConfig {
    pub base_url: String,
    pub api_key: String,
    pub default_model: String,
    pub http_config: HttpClientConfig,
}

impl Default for OpenAiSseConfig {
    fn default() -> Self {
        Self {
            base_url: String::from("http://127.0.0.1:8080"),
            api_key: String::new(),
            default_model: String::from("qwen-plus"),
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production streaming SSE client targeting OpenAI / DashScope `/v1/chat/completions`.
#[derive(Debug, Clone)]
pub struct OpenAiSseLlmClient {
    config: OpenAiSseConfig,
    http: HttpClient,
}

impl OpenAiSseLlmClient {
    pub fn new(config: OpenAiSseConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn completions_url(&self) -> String {
        let trimmed = self.config.base_url.trim_end_matches('/');
        if trimmed.ends_with("/v1/chat/completions") {
            trimmed.to_string()
        } else if trimmed.ends_with("/v1") {
            format!("{}/chat/completions", trimmed)
        } else {
            format!("{}/v1/chat/completions", trimmed)
        }
    }

    fn build_request_json(&self, request: &LlmRequest) -> String {
        let model = if request.model.trim().is_empty() {
            self.config.default_model.as_str()
        } else {
            request.model.as_str()
        };

        let mut out = String::with_capacity(512);
        out.push_str("{\"model\":");
        push_json_string(&mut out, model);
        out.push_str(",\"stream\":true,\"temperature\":");
        let whole = request.temperature_tenths / 10;
        let frac = request.temperature_tenths % 10;
        out.push_str(&format!("{}.{}", whole, frac));

        if let Some(max_tok) = request.max_tokens {
            out.push_str(",\"max_tokens\":");
            out.push_str(&max_tok.to_string());
        }

        out.push_str(",\"messages\":[");
        for (i, msg) in request.messages.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"role\":");
            push_json_string(&mut out, msg.role.as_str());
            out.push_str(",\"content\":");
            push_json_string(&mut out, &msg.content);
            if msg.role == Role::Tool {
                if let Some(ref cid) = msg.tool_call_id {
                    out.push_str(",\"tool_call_id\":");
                    push_json_string(&mut out, cid);
                }
                if let Some(ref name) = msg.tool_name {
                    out.push_str(",\"name\":");
                    push_json_string(&mut out, name);
                }
            }
            out.push('}');
        }
        out.push(']');

        if !request.tools.is_empty() {
            out.push_str(",\"tools\":[");
            for (i, spec) in request.tools.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"type\":\"function\",\"function\":{\"name\":");
                push_json_string(&mut out, &spec.name);
                out.push_str(",\"description\":");
                push_json_string(&mut out, &spec.description);
                out.push_str(",\"parameters\":");
                let schema = spec.parameters_json_schema.trim();
                if schema.starts_with('{') && schema.ends_with('}') {
                    out.push_str(schema);
                } else {
                    out.push_str("{\"type\":\"object\"}");
                }
                out.push_str("}}");
            }
            out.push(']');
        }

        out.push('}');
        out
    }
}

#[derive(Default)]
struct PendingToolCall {
    call_id: String,
    name: String,
    arguments: String,
}

impl LlmClient for OpenAiSseLlmClient {
    fn stream_completion(
        &self,
        request: &LlmRequest,
        cancel: Option<&Arc<AtomicBool>>,
        on_event: &mut dyn FnMut(LlmEvent),
    ) -> Result<(), AgentError> {
        if is_flag_cancelled(cancel) {
            return Err(AgentError::Cancelled);
        }

        let body_json = self.build_request_json(request);
        let mut http_req = HttpRequest::post(self.completions_url(), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "text/event-stream");
        if !self.config.api_key.is_empty() {
            http_req = http_req.with_header(
                "Authorization",
                format!("Bearer {}", self.config.api_key),
            );
        }

        let mut pending_tools: BTreeMap<usize, PendingToolCall> = BTreeMap::new();
        let mut emitted_done = false;

        let res = self.http.stream_sse(&http_req, cancel, &mut |data| {
            if is_flag_cancelled(cancel) {
                return Err(HttpError::Cancelled);
            }
            let payload = data.trim();
            if payload.is_empty() {
                return Ok(true);
            }
            if payload == "[DONE]" {
                flush_pending_tools(&mut pending_tools, on_event);
                on_event(LlmEvent::Done);
                emitted_done = true;
                return Ok(false);
            }

            let val = parse_json(payload).map_err(|e| {
                HttpError::Protocol(format!("malformed OpenAI SSE JSON: {}", e))
            })?;
            let root = match val.as_object() {
                Some(o) => o,
                None => return Ok(true),
            };

            if let Some(usage_obj) = obj_get(root, "usage").and_then(JsonValue::as_object) {
                let prompt_tokens = obj_get_u64(usage_obj, "prompt_tokens").unwrap_or(0) as u32;
                let completion_tokens =
                    obj_get_u64(usage_obj, "completion_tokens").unwrap_or(0) as u32;
                if prompt_tokens > 0 || completion_tokens > 0 {
                    on_event(LlmEvent::Usage(TokenUsage {
                        prompt_tokens,
                        completion_tokens,
                    }));
                }
            }

            if let Some(choices) = obj_get(root, "choices").and_then(JsonValue::as_array) {
                if let Some(first) = choices.first().and_then(JsonValue::as_object) {
                    if let Some(delta) = obj_get(first, "delta").and_then(JsonValue::as_object) {
                        if let Some(content) = obj_get_str(delta, "content") {
                            if !content.is_empty() {
                                on_event(LlmEvent::Token(content.to_string()));
                            }
                        }

                        if let Some(tool_calls) =
                            obj_get(delta, "tool_calls").and_then(JsonValue::as_array)
                        {
                            for (fallback_idx, tc_val) in tool_calls.iter().enumerate() {
                                if let Some(tc_obj) = tc_val.as_object() {
                                    let idx = obj_get_u64(tc_obj, "index")
                                        .map(|n| n as usize)
                                        .unwrap_or(fallback_idx);
                                    let entry = pending_tools.entry(idx).or_default();
                                    if let Some(id) = obj_get_str(tc_obj, "id") {
                                        if !id.is_empty() {
                                            entry.call_id = id.to_string();
                                        }
                                    }
                                    if let Some(func) =
                                        obj_get(tc_obj, "function").and_then(JsonValue::as_object)
                                    {
                                        if let Some(name) = obj_get_str(func, "name") {
                                            if !name.is_empty() {
                                                entry.name.push_str(name);
                                            }
                                        }
                                        if let Some(args) = obj_get_str(func, "arguments") {
                                            entry.arguments.push_str(args);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Ok(true)
        });

        match res {
            Ok(_) => {
                if !emitted_done {
                    flush_pending_tools(&mut pending_tools, on_event);
                    on_event(LlmEvent::Done);
                }
                Ok(())
            }
            Err(HttpError::Cancelled) => Err(AgentError::Cancelled),
            Err(err) => Err(AgentError::LlmTransport(err.to_string())),
        }
    }
}

fn flush_pending_tools(
    pending: &mut BTreeMap<usize, PendingToolCall>,
    on_event: &mut dyn FnMut(LlmEvent),
) {
    let items: Vec<(usize, PendingToolCall)> = std::mem::take(pending).into_iter().collect();
    for (idx, tc) in items {
        if !tc.name.is_empty() {
            let call_id = if tc.call_id.is_empty() {
                format!("call_{}", idx)
            } else {
                tc.call_id
            };
            let arguments_json = if tc.arguments.is_empty() {
                String::from("{}")
            } else {
                tc.arguments
            };
            on_event(LlmEvent::ToolCall(ToolCallRequest {
                call_id,
                name: tc.name,
                arguments_json,
            }));
        }
    }
}

fn is_flag_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    match cancel {
        Some(flag) => flag.load(Ordering::Acquire),
        None => false,
    }
}
