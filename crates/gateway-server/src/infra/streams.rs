//! Unified Redis Streams semantic `EventStreamHub` with `Last-Event-ID` resume replay.
//! Covers chat streams, `compliance_violation`, `android_release`, and `config_refresh`.

use std::fmt;
use std::sync::Arc;

/// Redis Stream entry ID in canonical `<milliseconds>-<sequence>` format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamId {
    pub ms: u64,
    pub seq: u64,
}

impl StreamId {
    pub fn parse(raw: &str) -> Result<Self, StreamError> {
        let trimmed = raw.trim();
        let mut parts = trimmed.split('-');
        let ms_str = parts
            .next()
            .ok_or_else(|| StreamError::InvalidEventId(trimmed.to_string()))?;
        let seq_str = parts
            .next()
            .ok_or_else(|| StreamError::InvalidEventId(trimmed.to_string()))?;
        if parts.next().is_some() {
            return Err(StreamError::InvalidEventId(trimmed.to_string()));
        }
        let ms = ms_str
            .parse::<u64>()
            .map_err(|_| StreamError::InvalidEventId(trimmed.to_string()))?;
        let seq = seq_str
            .parse::<u64>()
            .map_err(|_| StreamError::InvalidEventId(trimmed.to_string()))?;
        Ok(Self { ms, seq })
    }
}

impl fmt::Display for StreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.ms, self.seq)
    }
}

/// Supported event types across the unified gateway stream hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    ChatDelta,
    ChatDone,
    ComplianceViolation,
    AndroidRelease,
    ConfigRefresh,
}

impl EventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EventKind::ChatDelta => "chat_delta",
            EventKind::ChatDone => "chat_done",
            EventKind::ComplianceViolation => "compliance_violation",
            EventKind::AndroidRelease => "android_release",
            EventKind::ConfigRefresh => "config_refresh",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEvent {
    pub id: StreamId,
    pub stream_key: String,
    pub event: EventKind,
    pub data_json: String,
}

impl StreamEvent {
    /// Format as a standard Server-Sent Events (SSE) frame.
    pub fn to_sse_frame(&self) -> String {
        format!(
            "id: {}\nevent: {}\ndata: {}\n\n",
            self.id,
            self.event.as_str(),
            self.data_json
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamError {
    InvalidEventId(String),
    BackendUnavailable(String),
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamError::InvalidEventId(id) => write!(f, "invalid Last-Event-ID: '{}'", id),
            StreamError::BackendUnavailable(m) => write!(f, "redis stream error: {}", m),
        }
    }
}

impl std::error::Error for StreamError {}

/// Storage abstraction for Redis Streams (`XADD` / `XRANGE` / `XTRIM` / `PING`).
#[async_trait::async_trait]
pub trait RedisStreamBackend: Send + Sync {
    async fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError>;

    /// Return all events with `id > after_id` (or from the beginning when `after_id` is `None`).
    async fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError>;

    /// Trim stream to keep at most `max_len` newest entries.
    async fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError>;

    /// Readiness probe for `/health/ready`.
    async fn ping(&self) -> Result<(), String>;
}

/// High-level unified event hub backed by [`RedisStreamBackend`].
pub struct EventStreamHub {
    backend: Arc<dyn RedisStreamBackend>,
    max_stream_len: usize,
}

impl EventStreamHub {
    pub const STREAM_SYSTEM_UPDATES: &'static str = "stream:system:updates";
    pub const STREAM_CONFIG_REFRESH: &'static str = "stream:system:config";

    pub fn new(backend: Arc<dyn RedisStreamBackend>, max_stream_len: usize) -> Self {
        Self {
            backend,
            max_stream_len,
        }
    }

    pub fn chat_stream_key(conversation_id: &str) -> String {
        format!("stream:chat:{}", conversation_id)
    }

    pub async fn publish(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let entry = self.backend.xadd(stream_key, event, data_json).await?;
        if self.max_stream_len > 0 {
            let _ = self.backend.xtrim(stream_key, self.max_stream_len).await;
        }
        Ok(entry)
    }

    pub async fn publish_chat_delta(
        &self,
        conversation_id: &str,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        self.publish(
            &Self::chat_stream_key(conversation_id),
            EventKind::ChatDelta,
            data_json,
        )
        .await
    }

    pub async fn publish_compliance_violation(
        &self,
        conversation_id: &str,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        self.publish(
            &Self::chat_stream_key(conversation_id),
            EventKind::ComplianceViolation,
            data_json,
        )
        .await
    }

    pub async fn publish_android_release(
        &self,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        self.publish(
            Self::STREAM_SYSTEM_UPDATES,
            EventKind::AndroidRelease,
            data_json,
        )
        .await
    }

    pub async fn publish_config_refresh(
        &self,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        self.publish(
            Self::STREAM_CONFIG_REFRESH,
            EventKind::ConfigRefresh,
            data_json,
        )
        .await
    }

    /// Replay missed frames strictly after `last_event_id` for SSE reconnect resume.
    pub async fn replay_from(
        &self,
        stream_key: &str,
        last_event_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let cursor = match last_event_id {
            Some(raw) if !raw.trim().is_empty() => Some(StreamId::parse(raw)?),
            _ => None,
        };
        self.backend.xrange_after(stream_key, cursor, limit).await
    }

    /// Format replayed events as concatenated SSE frames.
    pub async fn replay_as_sse(
        &self,
        stream_key: &str,
        last_event_id: Option<&str>,
        limit: usize,
    ) -> Result<String, StreamError> {
        let events = self.replay_from(stream_key, last_event_id, limit).await?;
        let mut out = String::new();
        for ev in events {
            out.push_str(&ev.to_sse_frame());
        }
        Ok(out)
    }

    pub async fn ping(&self) -> Result<(), String> {
        self.backend.ping().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_id_parse_order_and_sse_frame_format() {
        let id1 = StreamId::parse("1700000000000-0").unwrap();
        let id2 = StreamId::parse("1700000000000-1").unwrap();
        assert!(id1 < id2);
        assert!(StreamId::parse("bad-id").is_err());
        let ev = StreamEvent {
            id: id2,
            stream_key: EventStreamHub::chat_stream_key("c1"),
            event: EventKind::ComplianceViolation,
            data_json: r#"{"status":"blocked"}"#.to_string(),
        };
        let frame = ev.to_sse_frame();
        assert!(frame.contains("id: 1700000000000-1
"));
        assert!(frame.contains("event: compliance_violation
"));
    }
}
