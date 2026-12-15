//! Gateway LLM SSE streaming client and low-latency clause splitter.
//!
//! Streams assistant delta tokens from `gateway-server` (`/api/chat/stream`),
//! forwards raw deltas to a caller-provided callback (for live subtitles), and
//! splits text into natural speech clauses optimized for minimal TTFA.

use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Maximum wait time for a single SSE chunk before aborting a hung upstream stream.
const SSE_FRAME_READ_TIMEOUT: Duration = Duration::from_secs(25);

/// Request payload for a single LLM chat turn.
#[derive(Debug, Clone)]
pub struct ChatTurnRequest {
    pub thread_id: String,
    pub user_text: String,
    pub models: serde_json::Map<String, serde_json::Value>,
    pub kb_ids: Vec<String>,
    pub user_jwt: String,
}

/// Parsed SSE event emitted by `gateway-server` `/api/chat/stream`.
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

/// Low-latency clause splitter with an aggressive first-clause threshold for fast TTFA.
#[derive(Debug, Default)]
pub struct ClauseSplitter {
    buf: String,
    first_clause_sent: bool,
}

impl ClauseSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_delta(&mut self, delta: &str) {
        self.buf.push_str(delta);
    }

    /// Pops the next ready clause if a punctuation or length boundary has been reached.
    pub fn pop_ready(&mut self) -> Option<String> {
        let clause = pop_ready_clause(&mut self.buf, !self.first_clause_sent)?;
        self.first_clause_sent = true;
        Some(clause)
    }

    /// Flushes any trailing non-empty text remaining at the end of the LLM stream.
    pub fn finish(&mut self) -> Option<String> {
        let trimmed = self.buf.trim().to_string();
        self.buf.clear();
        if trimmed.is_empty() {
            None
        } else {
            self.first_clause_sent = true;
            Some(trimmed)
        }
    }
}

/// Pops one ready speech clause from `buf` according to first-clause vs steady-state thresholds.
pub fn pop_ready_clause(buf: &mut String, is_first: bool) -> Option<String> {
    let min_chars = if is_first { 6 } else { 14 };
    let max_chars = if is_first { 24 } else { 42 };
    let mut char_count = 0usize;
    let mut split_byte = None;

    for (idx, ch) in buf.char_indices() {
        char_count += 1;
        let is_hard_punct = matches!(ch, '。' | '！' | '？' | '；' | '\n' | '!' | '?');
        let is_soft_punct = matches!(ch, '，' | '、' | ',' | ':' | '：' | ';');
        if is_hard_punct && char_count >= 2 {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
        if is_soft_punct && char_count >= min_chars {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
        if char_count >= max_chars {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
    }

    let end = split_byte?;
    let clause = buf[..end].trim().to_string();
    buf.drain(..end);
    if clause.is_empty() {
        None
    } else {
        Some(clause)
    }
}

/// Prepared upstream LLM request returned by `gateway-server` `/api/chat/voice-prepare`.
#[derive(Debug, Clone, serde::Deserialize)]
struct VoicePrepareResponse {
    url: String,
    #[serde(default)]
    api_key: String,
    payload_json: String,
    #[serde(default)]
    model_id: String,
}

/// Incremental OpenAI-compatible SSE line parser for direct keep-alive upstream streaming.
///
/// Buffers raw bytes and slices on `\n` BEFORE UTF-8 decoding so multi-byte
/// UTF-8 characters split across TCP/HTTP chunks are never corrupted into U+FFFD.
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

/// HTTP SSE client for `gateway-server` chat streaming (with direct keep-alive upstream streaming).
#[derive(Clone)]
pub struct GatewayLlmClient {
    http: reqwest::Client,
    gateway_base_url: String,
    internal_secret: String,
}

impl GatewayLlmClient {
    pub fn new(http: reqwest::Client, gateway_base_url: String, internal_secret: String) -> Self {
        Self {
            http,
            gateway_base_url,
            internal_secret,
        }
    }

    /// Asynchronously commits a voice turn (assistant reply, optional user greeting, quota) to gateway.
    pub async fn commit_voice_turn(
        &self,
        thread_id: &str,
        user_jwt: &str,
        user_text: Option<&str>,
        assistant_text: &str,
        model_id: Option<&str>,
        total_tokens: u64,
    ) {
        if self.internal_secret.is_empty() || thread_id.trim().is_empty() {
            return;
        }
        let commit_url = format!(
            "{}/api/chat/voice-commit",
            self.gateway_base_url.trim_end_matches('/')
        );
        let mut body = serde_json::Map::new();
        body.insert("thread_id".to_string(), serde_json::Value::String(thread_id.to_string()));
        body.insert(
            "assistant_text".to_string(),
            serde_json::Value::String(assistant_text.to_string()),
        );
        if let Some(ut) = user_text.filter(|s| !s.trim().is_empty()) {
            body.insert("user_text".to_string(), serde_json::Value::String(ut.to_string()));
        }
        if let Some(mid) = model_id.filter(|s| !s.trim().is_empty()) {
            body.insert("model_id".to_string(), serde_json::Value::String(mid.to_string()));
        }
        if total_tokens > 0 {
            body.insert("total_tokens".to_string(), serde_json::Value::from(total_tokens));
        }
        let res = self
            .http
            .post(&commit_url)
            .header("Authorization", format!("Bearer {}", user_jwt))
            .header("x-internal-secret", &self.internal_secret)
            .json(&serde_json::Value::Object(body))
            .send()
            .await;
        if let Err(err) = res {
            eprintln!("[voice-media] voice-commit failed (thread={}): {}", thread_id, err);
        }
    }

    /// Pre-warms the persistent HTTP/2 keep-alive connection and upstream LLM prompt cache
    /// with a side-effect-free `max_tokens=1` request (no DB message written).
    pub async fn warmup_voice_llm(
        &self,
        thread_id: &str,
        user_jwt: &str,
        models: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(String, u64), String> {
        if self.internal_secret.is_empty() || user_jwt.trim().is_empty() {
            return Err("warmup skipped: missing credentials".to_string());
        }
        let started = std::time::Instant::now();
        let prepare_url = format!(
            "{}/api/chat/voice-prepare",
            self.gateway_base_url.trim_end_matches('/')
        );
        let mut body = serde_json::Map::new();
        body.insert("thread_id".to_string(), serde_json::Value::String(thread_id.to_string()));
        body.insert("content".to_string(), serde_json::Value::String("hi".to_string()));
        body.insert("voice_mode".to_string(), serde_json::Value::Bool(true));
        body.insert("warmup".to_string(), serde_json::Value::Bool(true));
        if !models.is_empty() {
            body.insert("models".to_string(), serde_json::Value::Object(models.clone()));
        }
        let prep_resp = self
            .http
            .post(&prepare_url)
            .timeout(std::time::Duration::from_secs(10))
            .header("Authorization", format!("Bearer {}", user_jwt))
            .header("x-internal-secret", &self.internal_secret)
            .json(&serde_json::Value::Object(body))
            .send()
            .await
            .map_err(|e| format!("voice-warmup prepare failed: {}", e))?;
        if !prep_resp.status().is_success() {
            return Err(format!("voice-warmup prepare HTTP {}", prep_resp.status()));
        }
        let prepared: VoicePrepareResponse = prep_resp
            .json()
            .await
            .map_err(|e| format!("voice-warmup decode failed: {}", e))?;

        let mut up_req = self
            .http
            .post(&prepared.url)
            .timeout(std::time::Duration::from_secs(12))
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .body(prepared.payload_json);
        if !prepared.api_key.is_empty() {
            up_req = up_req.header("Authorization", format!("Bearer {}", prepared.api_key));
        }
        let up_resp = up_req
            .send()
            .await
            .map_err(|e| format!("voice-warmup upstream failed: {}", e))?;
        let status = up_resp.status();
        // Drain the tiny max_tokens=1 body so reqwest returns the connection to the HTTP/2 keep-alive pool.
        let _ = up_resp.bytes().await;
        if !status.is_success() {
            return Err(format!("voice-warmup upstream HTTP {}", status));
        }
        Ok((prepared.model_id, started.elapsed().as_millis() as u64))
    }

    /// Streams a chat turn, invoking `on_delta` for each text token and pushing
    /// speech clauses into `clause_tx`.
    ///
    /// Uses `POST /api/chat/voice-prepare` + direct upstream SSE over persistent HTTP/2
    /// keep-alive pool (eliminating per-turn `curl` subprocess cold starts), with automatic
    /// fallback to legacy `/api/chat/stream` if `voice-prepare` is unavailable.
    pub async fn stream_chat_turn<F, Fut>(
        &self,
        req: ChatTurnRequest,
        clause_tx: Option<&mpsc::Sender<String>>,
        cancel: &CancellationToken,
        mut on_delta: F,
    ) -> Result<(), String>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        if !self.internal_secret.is_empty() {
            let prepare_url = format!(
                "{}/api/chat/voice-prepare",
                self.gateway_base_url.trim_end_matches('/')
            );
            let mut body = serde_json::Map::new();
            body.insert("thread_id".to_string(), serde_json::Value::String(req.thread_id.clone()));
            body.insert("content".to_string(), serde_json::Value::String(req.user_text.clone()));
            body.insert("voice_mode".to_string(), serde_json::Value::Bool(true));
            if !req.models.is_empty() {
                body.insert("models".to_string(), serde_json::Value::Object(req.models.clone()));
            }
            if !req.kb_ids.is_empty() {
                body.insert("kb_ids".to_string(), serde_json::json!(req.kb_ids));
            }
            let prep_resp = tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                r = self.http
                    .post(&prepare_url)
                    .timeout(SSE_FRAME_READ_TIMEOUT)
                    .header("Authorization", format!("Bearer {}", req.user_jwt))
                    .header("x-internal-secret", &self.internal_secret)
                    .json(&serde_json::Value::Object(body))
                    .send() => r.map_err(|e| format!("voice-prepare request failed: {}", e))?,
            };
            if prep_resp.status().is_success() {
                let prepared: VoicePrepareResponse = prep_resp
                    .json()
                    .await
                    .map_err(|e| format!("voice-prepare decode failed: {}", e))?;
                return self
                    .stream_direct_upstream(req, prepared, clause_tx, cancel, on_delta)
                    .await;
            }
            if prep_resp.status().as_u16() != 404 {
                let status = prep_resp.status();
                let err_body = prep_resp.text().await.unwrap_or_default();
                return Err(format!("voice-prepare HTTP {}: {}", status, err_body));
            }
        }

        let chat_url = format!(
            "{}/api/chat/stream",
            self.gateway_base_url.trim_end_matches('/')
        );
        let mut body = serde_json::Map::new();
        body.insert("thread_id".to_string(), serde_json::Value::String(req.thread_id));
        body.insert("content".to_string(), serde_json::Value::String(req.user_text));
        body.insert("voice_mode".to_string(), serde_json::Value::Bool(true));
        if !req.models.is_empty() {
            body.insert("models".to_string(), serde_json::Value::Object(req.models));
        }
        if !req.kb_ids.is_empty() {
            body.insert("kb_ids".to_string(), serde_json::json!(req.kb_ids));
        }

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            r = self.http
                .post(&chat_url)
                .header("Authorization", format!("Bearer {}", req.user_jwt))
                .json(&serde_json::Value::Object(body))
                .send() => r.map_err(|e| format!("gateway chat request failed: {}", e))?,
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!("gateway chat HTTP {}: {}", status, err_body));
        }

        let mut sse_stream = resp.bytes_stream();
        let mut parser = SseLineParser::new();
        let mut splitter = clause_tx.map(|_| ClauseSplitter::new());

        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => break,
                r = tokio::time::timeout(SSE_FRAME_READ_TIMEOUT, sse_stream.next()) => r,
            };
            let chunk_res = match next_chunk {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(_) => return Err("chat stream read timeout".to_string()),
            };
            let bytes = chunk_res.map_err(|e| format!("chat stream read error: {}", e))?;
            for event in parser.push_bytes(&bytes) {
                match event {
                    SseChatEvent::Delta(delta) => {
                        on_delta(delta.clone()).await;
                        if let (Some(tx), Some(ref mut sp)) = (clause_tx, splitter.as_mut()) {
                            sp.push_delta(&delta);
                            while let Some(clause) = sp.pop_ready() {
                                if tx.send(clause).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    SseChatEvent::Error(msg) => {
                        return Err(msg);
                    }
                }
            }
        }

        if !cancel.is_cancelled() {
            if let (Some(tx), Some(ref mut sp)) = (clause_tx, splitter.as_mut()) {
                if let Some(tail) = sp.finish() {
                    let _ = tx.send(tail).await;
                }
            }
        }
        Ok(())
    }

    async fn stream_direct_upstream<F, Fut>(
        &self,
        req: ChatTurnRequest,
        prepared: VoicePrepareResponse,
        clause_tx: Option<&mpsc::Sender<String>>,
        cancel: &CancellationToken,
        mut on_delta: F,
    ) -> Result<(), String>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let mut up_req = self
            .http
            .post(&prepared.url)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .body(prepared.payload_json);
        if !prepared.api_key.is_empty() {
            up_req = up_req.header("Authorization", format!("Bearer {}", prepared.api_key));
        }

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            r = up_req.send() => r.map_err(|e| format!("direct upstream LLM request failed: {}", e))?,
        };
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!("direct upstream LLM HTTP {}: {}", status, err_body));
        }

        let mut sse_stream = resp.bytes_stream();
        let mut parser = OpenAiSseParser::new();
        let mut splitter = clause_tx.map(|_| ClauseSplitter::new());
        let mut full_reply = String::new();

        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => break,
                r = tokio::time::timeout(SSE_FRAME_READ_TIMEOUT, sse_stream.next()) => r,
            };
            let chunk_res = match next_chunk {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(_) => return Err("upstream LLM stream read timeout".to_string()),
            };
            let bytes = chunk_res.map_err(|e| format!("upstream LLM stream read error: {}", e))?;
            for event in parser.push_bytes(&bytes) {
                match event {
                    SseChatEvent::Delta(delta) => {
                        full_reply.push_str(&delta);
                        on_delta(delta.clone()).await;
                        if let (Some(tx), Some(ref mut sp)) = (clause_tx, splitter.as_mut()) {
                            sp.push_delta(&delta);
                            while let Some(clause) = sp.pop_ready() {
                                if tx.send(clause).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    SseChatEvent::Error(msg) => {
                        return Err(msg);
                    }
                }
            }
        }

        if !cancel.is_cancelled() {
            if let (Some(tx), Some(ref mut sp)) = (clause_tx, splitter.as_mut()) {
                if let Some(tail) = sp.finish() {
                    let _ = tx.send(tail).await;
                }
            }
        }

        // Only persist the assistant turn if it was NOT cancelled by barge-in or disconnect.
        if !cancel.is_cancelled() && !full_reply.trim().is_empty() {
            let client = self.clone();
            let thread_id = req.thread_id;
            let user_jwt = req.user_jwt;
            let model_id = prepared.model_id;
            let total_tokens = parser.total_tokens;
            tokio::spawn(async move {
                client
                    .commit_voice_turn(
                        &thread_id,
                        &user_jwt,
                        None,
                        &full_reply,
                        Some(&model_id),
                        total_tokens,
                    )
                    .await;
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clause_splitter_splits_first_clause_early_on_soft_and_hard_punctuation() {
        let mut splitter = ClauseSplitter::new();
        splitter.push_delta("好的，马上帮你查一下今天的天气情况。然后告诉你");

        // First clause uses min_chars=6, so "好的，" (3 chars) doesn't split yet,
        // wait: "好的，马上帮你查一下今天的天气情况。" hits '。' hard punct.
        let c1 = splitter.pop_ready().expect("first clause");
        assert_eq!(c1, "好的，马上帮你查一下今天的天气情况。");
        assert!(splitter.pop_ready().is_none());

        let tail = splitter.finish().expect("remaining tail");
        assert_eq!(tail, "然后告诉你");
        assert!(splitter.finish().is_none());
    }

    #[test]
    fn clause_splitter_splits_first_clause_at_soft_punct_when_at_least_6_chars() {
        let mut splitter = ClauseSplitter::new();
        splitter.push_delta("今天北京晴天，最高气温二十五度。");

        // 7 chars including '，' triggers early first-clause flush for low TTFA.
        let c1 = splitter.pop_ready().expect("early soft-punct first clause");
        assert_eq!(c1, "今天北京晴天，");

        let c2 = splitter.pop_ready().expect("second hard-punct clause");
        assert_eq!(c2, "最高气温二十五度。");
    }

    #[test]
    fn clause_splitter_respects_max_chars_without_punctuation() {
        let mut splitter = ClauseSplitter::new();
        splitter.push_delta("一二三四五六七八九十一二三四五六七八九十一二三四五六");

        // First clause max_chars = 24
        let c1 = splitter.pop_ready().expect("max_chars split");
        assert_eq!(c1.chars().count(), 24);
        assert_eq!(splitter.finish().as_deref(), Some("五六"));
    }

    #[test]
    fn sse_line_parser_extracts_delta_and_error_events_across_chunks() {
        let mut parser = SseLineParser::new();
        let part1 = b"event: delta\ndata: {\"text\":\"\xE4\xBD\xA0";
        let part2 = b"\xE5\xA5\xBD\"}\n\nevent: error\r\ndata: {\"type\":\"error\",\"message\":\"rate limit\"}\r\n\r\n";

        assert!(parser.push_bytes(part1).is_empty());
        let events = parser.push_bytes(part2);
        assert_eq!(
            events,
            vec![
                SseChatEvent::Delta("你好".to_string()),
                SseChatEvent::Error("rate limit".to_string()),
            ]
        );
    }

    #[test]
    fn sse_parsers_preserve_split_multibyte_utf8_characters_across_packets() {
        // '你' = [0xE4, 0xBD, 0xA0], '好' = [0xE5, 0xA5, 0xBD]
        // Split right in the middle of the 3-byte UTF-8 sequence for '你'
        let mut gw = SseLineParser::new();
        assert!(gw.push_bytes(b"event: delta\ndata: {\"text\":\"\xE4\xBD").is_empty());
        let gw_ev = gw.push_bytes(b"\xA0\xE5\xA5\xBD\"}\n\n");
        assert_eq!(gw_ev, vec![SseChatEvent::Delta("你好".to_string())]);

        let mut oa = OpenAiSseParser::new();
        assert!(oa
            .push_bytes(b"data: {\"choices\":[{\"delta\":{\"content\":\"\xE4\xBD")
            .is_empty());
        let oa_ev = oa.push_bytes(b"\xA0\xE5\xA5\xBD\"}}]}\n\n");
        assert_eq!(oa_ev, vec![SseChatEvent::Delta("你好".to_string())]);
    }
}
