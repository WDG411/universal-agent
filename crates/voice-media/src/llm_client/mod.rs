//! Gateway LLM SSE streaming client and low-latency clause splitter.
//!
//! Streams assistant delta tokens from `gateway-server` (`/api/chat/stream`),
//! forwards raw deltas to a caller-provided callback (for live subtitles), and
//! splits text into natural speech clauses optimized for minimal TTFA.

use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::control_tags::{ControlTagStreamFilter, PstnControlTag};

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
    pub system_prompt_override: Option<String>,
    pub control_tag_tx: Option<mpsc::UnboundedSender<PstnControlTag>>,
}

/// Result returned by `GatewayLlmClient::stream_chat_turn` so `turn_executor`
/// can settle and commit the assistant reply strictly AFTER playout completes
/// or is interrupted (using actual played audio progress for truncation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamChatTurnResult {
    /// True when `/api/chat/voice-prepare` succeeded and persisted the user message,
    /// meaning the caller owns calling `/api/chat/voice-commit` for the assistant reply.
    pub prepared_via_voice_prepare: bool,
    /// Accumulated spoken assistant text received before stream EOF or barge-in cancel.
    pub full_reply: String,
    /// Resolved upstream model ID from `voice-prepare` (if available).
    pub model_id: Option<String>,
    /// Total tokens reported by upstream SSE usage event (0 if interrupted early).
    pub total_tokens: u64,
}

mod sse_parsers;
pub use sse_parsers::{OpenAiSseParser, SseChatEvent, SseLineParser};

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
        system_prompt_override: Option<&str>,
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
        if let Some(sp) = system_prompt_override.filter(|s| !s.trim().is_empty()) {
            body.insert("system_prompt".to_string(), serde_json::Value::String(sp.to_string()));
        }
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
    ) -> Result<StreamChatTurnResult, String>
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
            if let Some(ref sp) = req.system_prompt_override {
                body.insert("system_prompt".to_string(), serde_json::Value::String(sp.clone()));
            }
            if !req.models.is_empty() {
                body.insert("models".to_string(), serde_json::Value::Object(req.models.clone()));
            }
            if !req.kb_ids.is_empty() {
                body.insert("kb_ids".to_string(), serde_json::json!(req.kb_ids));
            }
            let prep_resp = tokio::select! {
                _ = cancel.cancelled() => return Ok(StreamChatTurnResult::default()),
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
        if let Some(sp) = req.system_prompt_override {
            body.insert("system_prompt".to_string(), serde_json::Value::String(sp));
        }
        if !req.models.is_empty() {
            body.insert("models".to_string(), serde_json::Value::Object(req.models));
        }
        if !req.kb_ids.is_empty() {
            body.insert("kb_ids".to_string(), serde_json::json!(req.kb_ids));
        }

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Ok(StreamChatTurnResult::default()),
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
        let mut tag_filter = ControlTagStreamFilter::new();
        let mut full_reply = String::new();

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
                    SseChatEvent::Delta(raw_delta) => {
                        let filtered = tag_filter.push(&raw_delta);
                        emit_control_tags(req.control_tag_tx.as_ref(), filtered.tags);
                        if !filtered.spoken_text.is_empty() {
                            full_reply.push_str(&filtered.spoken_text);
                            on_delta(filtered.spoken_text.clone()).await;
                            push_spoken_to_clauses(clause_tx, splitter.as_mut(), &filtered.spoken_text).await;
                        }
                    }
                    SseChatEvent::Error(msg) => return Err(msg),
                }
            }
        }

        if !cancel.is_cancelled() {
            let tail_bracket = tag_filter.finish();
            if !tail_bracket.is_empty() {
                full_reply.push_str(&tail_bracket);
                on_delta(tail_bracket.clone()).await;
                if let Some(ref mut sp) = splitter {
                    sp.push_delta(&tail_bracket);
                }
            }
            flush_clause_tail(clause_tx, splitter.as_mut()).await;
        }
        Ok(StreamChatTurnResult {
            prepared_via_voice_prepare: false,
            full_reply,
            model_id: None,
            total_tokens: 0,
        })
    }

    async fn stream_direct_upstream<F, Fut>(
        &self,
        req: ChatTurnRequest,
        prepared: VoicePrepareResponse,
        clause_tx: Option<&mpsc::Sender<String>>,
        cancel: &CancellationToken,
        mut on_delta: F,
    ) -> Result<StreamChatTurnResult, String>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let model_id = (!prepared.model_id.trim().is_empty()).then_some(prepared.model_id);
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
            _ = cancel.cancelled() => {
                return Ok(StreamChatTurnResult {
                    prepared_via_voice_prepare: true,
                    full_reply: String::new(),
                    model_id,
                    total_tokens: 0,
                });
            }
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
        let mut tag_filter = ControlTagStreamFilter::new();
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
                    SseChatEvent::Delta(raw_delta) => {
                        let filtered = tag_filter.push(&raw_delta);
                        emit_control_tags(req.control_tag_tx.as_ref(), filtered.tags);
                        if !filtered.spoken_text.is_empty() {
                            full_reply.push_str(&filtered.spoken_text);
                            on_delta(filtered.spoken_text.clone()).await;
                            push_spoken_to_clauses(clause_tx, splitter.as_mut(), &filtered.spoken_text).await;
                        }
                    }
                    SseChatEvent::Error(msg) => return Err(msg),
                }
            }
        }

        if !cancel.is_cancelled() {
            let tail_bracket = tag_filter.finish();
            if !tail_bracket.is_empty() {
                full_reply.push_str(&tail_bracket);
                on_delta(tail_bracket.clone()).await;
                if let Some(ref mut sp) = splitter {
                    sp.push_delta(&tail_bracket);
                }
            }
            flush_clause_tail(clause_tx, splitter.as_mut()).await;
        }

        Ok(StreamChatTurnResult {
            prepared_via_voice_prepare: true,
            full_reply,
            model_id,
            total_tokens: parser.total_tokens,
        })
    }
}

fn emit_control_tags(
    tag_tx: Option<&mpsc::UnboundedSender<PstnControlTag>>,
    tags: Vec<PstnControlTag>,
) {
    if let Some(tx) = tag_tx {
        for tag in tags {
            let _ = tx.send(tag);
        }
    }
}

async fn push_spoken_to_clauses(
    clause_tx: Option<&mpsc::Sender<String>>,
    splitter: Option<&mut ClauseSplitter>,
    text: &str,
) {
    if let (Some(tx), Some(sp)) = (clause_tx, splitter) {
        sp.push_delta(text);
        while let Some(clause) = sp.pop_ready() {
            if tx.send(clause).await.is_err() {
                break;
            }
        }
    }
}

async fn flush_clause_tail(
    clause_tx: Option<&mpsc::Sender<String>>,
    splitter: Option<&mut ClauseSplitter>,
) {
    if let (Some(tx), Some(sp)) = (clause_tx, splitter) {
        if let Some(tail) = sp.finish() {
            let _ = tx.send(tail).await;
        }
    }
}

#[cfg(test)]
mod tests;
