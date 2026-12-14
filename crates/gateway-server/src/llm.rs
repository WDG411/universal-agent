//! Real OpenAI-compatible upstream LLM streaming client using user-configured
//! platform `base_url` + decrypted `api_key`. Zero hardcoded/fake models or replies.

use std::io::{BufRead, BufReader};
use std::sync::OnceLock;
use std::time::Duration;

use crate::json::{json_string, parse_json};

fn llm_http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(30))
            .build()
            .expect("failed to initialize llm reqwest blocking client")
    })
}

#[derive(Debug, Clone)]
pub struct LlmChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct UpstreamChatTarget {
    pub provider: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub upstream_name: String,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
}

impl UpstreamChatTarget {
    pub fn default_base_url_for(provider: &str) -> &'static str {
        match provider.trim().to_ascii_lowercase().as_str() {
            "deepseek" => "https://api.deepseek.com/v1",
            "dashscope" => "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "openai" => "https://api.openai.com/v1",
            "ollama" => "http://127.0.0.1:11434/v1",
            _ => "",
        }
    }

    pub fn chat_completions_url(&self) -> Result<String, String> {
        let base = if self.base_url.trim().is_empty() {
            Self::default_base_url_for(&self.provider)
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

/// Calls the user's configured upstream OpenAI-compatible `/chat/completions` endpoint
/// with `"stream": true`, invoking `on_delta` for each streamed text chunk and returning
/// the concatenated assistant text.
pub fn stream_chat_completion<F>(
    target: &UpstreamChatTarget,
    messages: &[LlmChatMessage],
    mut on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str),
{
    let url = target.chat_completions_url()?;
    let msg_json: Vec<String> = messages
        .iter()
        .map(|m| {
            format!(
                r#"{{"role":{},"content":{}}}"#,
                json_string(&m.role),
                json_string(&m.content)
            )
        })
        .collect();

    let mut payload = format!(
        r#"{{"model":{},"stream":true,"messages":[{}]"#,
        json_string(&target.upstream_name),
        msg_json.join(",")
    );
    if let Some(temp) = target.temperature {
        payload.push_str(&format!(r#","temperature":{}"#, temp));
    }
    if let Some(mt) = target.max_tokens {
        payload.push_str(&format!(r#","max_tokens":{}"#, mt));
    }
    payload.push('}');

    let mut req_builder = llm_http_client()
        .post(&url)
        .timeout(Duration::from_secs(120))
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream");

    if let Some(ref key) = target.api_key {
        let k = key.trim();
        if !k.is_empty() {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", k));
        }
    }

    let resp = req_builder
        .body(payload)
        .send()
        .map_err(|e| format!("上游模型请求失败: {}", e))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().unwrap_or_default();
        if let Ok(val) = parse_json(body.trim()) {
            if let Some(err_obj) = val.get("error") {
                let msg = err_obj
                    .get_str("message")
                    .unwrap_or("上游模型服务返回错误");
                return Err(format!("上游模型报错: {}", msg));
            }
        }
        let snippet: String = body.trim().chars().take(240).collect();
        return Err(if snippet.is_empty() {
            format!("上游模型请求失败: HTTP {}", status.as_u16())
        } else {
            format!("上游模型请求失败 (HTTP {}): {}", status.as_u16(), snippet)
        });
    }

    let reader = BufReader::new(resp);
    let mut full_text = String::new();
    let mut raw_non_sse = String::new();

    for line_res in reader.lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => return Err(format!("读取上游流失败: {}", e)),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(data) = trimmed.strip_prefix("data:") {
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(val) = parse_json(data) {
                if let Some(err_obj) = val.get("error") {
                    let msg = err_obj
                        .get_str("message")
                        .unwrap_or("上游模型服务返回错误");
                    return Err(format!("上游模型报错: {}", msg));
                }
                if let Some(delta_text) = extract_delta_content(&val) {
                    if !delta_text.is_empty() {
                        on_delta(delta_text);
                        full_text.push_str(delta_text);
                    }
                }
            }
        } else {
            raw_non_sse.push_str(trimmed);
            raw_non_sse.push('\n');
        }
    }

    // Handle non-streaming JSON fallback or upstream JSON error envelope
    if full_text.is_empty() && !raw_non_sse.trim().is_empty() {
        if let Ok(val) = parse_json(raw_non_sse.trim()) {
            if let Some(err_obj) = val.get("error") {
                let msg = err_obj
                    .get_str("message")
                    .unwrap_or("上游模型服务返回错误");
                return Err(format!("上游模型报错: {}", msg));
            }
            if let Some(content) = extract_message_content(&val) {
                on_delta(content);
                full_text.push_str(content);
            }
        } else {
            return Err(format!(
                "上游返回非预期响应: {}",
                raw_non_sse.chars().take(240).collect::<String>()
            ));
        }
    }

    if full_text.is_empty() {
        return Err("上游模型未返回任何内容，请检查模型 ID 与 API Key".to_string());
    }

    Ok(full_text)
}

fn extract_delta_content(val: &crate::json::JsonValue) -> Option<&str> {
    let choices = val.get("choices")?.as_array()?;
    let first = choices.first()?;
    let delta = first.get("delta")?;
    delta
        .get_str("content")
        .or_else(|| delta.get_str("reasoning_content"))
}

fn extract_message_content(val: &crate::json::JsonValue) -> Option<&str> {
    let choices = val.get("choices")?.as_array()?;
    let first = choices.first()?;
    let msg = first.get("message")?;
    msg.get_str("content")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_chat_completions_url_correctly() {
        let t = UpstreamChatTarget {
            provider: "deepseek".to_string(),
            base_url: "".to_string(),
            api_key: None,
            upstream_name: "deepseek-chat".to_string(),
            temperature: None,
            max_tokens: None,
        };
        assert_eq!(
            t.chat_completions_url().unwrap(),
            "https://api.deepseek.com/v1/chat/completions"
        );

        let custom = UpstreamChatTarget {
            provider: "custom".to_string(),
            base_url: "https://my.proxy.io/v1/".to_string(),
            api_key: Some("sk-123".to_string()),
            upstream_name: "my-model".to_string(),
            temperature: Some(0.7),
            max_tokens: Some(2048),
        };
        assert_eq!(
            custom.chat_completions_url().unwrap(),
            "https://my.proxy.io/v1/chat/completions"
        );
    }
}
