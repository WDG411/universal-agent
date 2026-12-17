//! Byte-safe incremental SSE line parsers for gateway and OpenAI-compatible streams.

/// Parsed SSE event emitted by `gateway-server` `/api/chat/stream` or upstream OpenAI SSE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseChatEvent {
    Delta(String),
    Error(String),
}

/// Incremental SSE line buffer parser for `/api/chat/stream`.
///
/// Buffers raw bytes and slices on `\n` BEFORE UTF-8 decoding so multi-byte
/// UTF-8 characters split across TCP/HTTP chunks are never corrupted into U+FFFD.
#[derive(Debug, Default)]
pub struct SseLineParser {
    line_buf: Vec<u8>,
    cur_event: String,
}

impl SseLineParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw UTF-8 bytes and returns any complete parsed events.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<SseChatEvent> {
        self.line_buf.extend_from_slice(bytes);
        let mut events = Vec::new();

        while let Some(nl_pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let line_end = if nl_pos > 0 && self.line_buf[nl_pos - 1] == b'\r' {
                nl_pos - 1
            } else {
                nl_pos
            };
            let line_cow = String::from_utf8_lossy(&self.line_buf[..line_end]);
            let raw_line = line_cow.as_ref();

            if raw_line.is_empty() {
                self.cur_event.clear();
            } else if let Some(ev_name) = raw_line.strip_prefix("event:") {
                self.cur_event.clear();
                self.cur_event.push_str(ev_name.trim());
            } else if let Some(data_str) = raw_line.strip_prefix("data:") {
                let data_str = data_str.trim();
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(data_str) {
                    let ev_type = val
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or(self.cur_event.as_str());
                    if ev_type == "delta" {
                        if let Some(delta) = val.get("text").and_then(|v| v.as_str()) {
                            if !delta.is_empty() {
                                events.push(SseChatEvent::Delta(delta.to_string()));
                            }
                        }
                    } else if ev_type == "error" {
                        let msg = val
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("模型回复异常")
                            .to_string();
                        events.push(SseChatEvent::Error(msg));
                    }
                }
            }

            self.line_buf.drain(..=nl_pos);
        }

        events
    }
}

/// Incremental OpenAI-compatible SSE line parser for direct keep-alive upstream streaming.
#[derive(Debug, Default)]
pub struct OpenAiSseParser {
    line_buf: Vec<u8>,
    pub total_tokens: u64,
}

impl OpenAiSseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<SseChatEvent> {
        self.line_buf.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(nl_pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let line_end = if nl_pos > 0 && self.line_buf[nl_pos - 1] == b'\r' {
                nl_pos - 1
            } else {
                nl_pos
            };
            let line_cow = String::from_utf8_lossy(&self.line_buf[..line_end]);
            let raw_line = line_cow.trim();
            if let Some(data_str) = raw_line.strip_prefix("data:") {
                let data_str = data_str.trim();
                if !data_str.is_empty() && data_str != "[DONE]" {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(data_str) {
                        if let Some(toks) = val
                            .get("usage")
                            .and_then(|u| u.get("total_tokens"))
                            .and_then(|n| n.as_u64())
                        {
                            self.total_tokens = toks;
                        }
                        if let Some(err_msg) = val
                            .get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(|m| m.as_str())
                        {
                            events.push(SseChatEvent::Error(err_msg.to_string()));
                        } else if let Some(delta) = val
                            .get("choices")
                            .and_then(|c| c.as_array())
                            .and_then(|arr| arr.first())
                            .and_then(|ch| ch.get("delta"))
                            .and_then(|d| d.get("content"))
                            .and_then(|s| s.as_str())
                        {
                            if !delta.is_empty() {
                                events.push(SseChatEvent::Delta(delta.to_string()));
                            }
                        }
                    }
                }
            }
            self.line_buf.drain(..=nl_pos);
        }
        events
    }
}
