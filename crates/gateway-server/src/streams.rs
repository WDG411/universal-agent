//! Unified Redis Streams semantic `EventStreamHub` with `Last-Event-ID` resume replay.
//! Covers chat streams, `compliance_violation`, `android_release`, and `config_refresh`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Thread-safe in-memory Redis Streams backend for tests and local development.
pub struct InMemoryRedisStreamBackend {
    streams: RwLock<BTreeMap<String, Vec<StreamEvent>>>,
    last_ms: AtomicU64,
    last_seq: AtomicU64,
    healthy: RwLock<Result<(), String>>,
}

impl InMemoryRedisStreamBackend {
    pub fn new() -> Self {
        Self {
            streams: RwLock::new(BTreeMap::new()),
            last_ms: AtomicU64::new(0),
            last_seq: AtomicU64::new(0),
            healthy: RwLock::new(Ok(())),
        }
    }

    pub fn set_health(&self, status: Result<(), String>) {
        let mut guard = self.healthy.write().unwrap_or_else(|e| e.into_inner());
        *guard = status;
    }

    fn next_id(&self) -> StreamId {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(1);
        let prev_ms = self.last_ms.load(Ordering::SeqCst);
        if now_ms > prev_ms {
            self.last_ms.store(now_ms, Ordering::SeqCst);
            self.last_seq.store(0, Ordering::SeqCst);
            StreamId { ms: now_ms, seq: 0 }
        } else {
            let seq = self.last_seq.fetch_add(1, Ordering::SeqCst) + 1;
            StreamId { ms: prev_ms, seq }
        }
    }
}

impl Default for InMemoryRedisStreamBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl RedisStreamBackend for InMemoryRedisStreamBackend {
    async fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let mut streams = self.streams.write().unwrap_or_else(|e| e.into_inner());
        let id = self.next_id();
        let entry = StreamEvent {
            id,
            stream_key: stream_key.to_string(),
            event,
            data_json,
        };
        streams
            .entry(stream_key.to_string())
            .or_insert_with(Vec::new)
            .push(entry.clone());
        Ok(entry)
    }

    async fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let streams = self.streams.read().unwrap_or_else(|e| e.into_inner());
        let entries = match streams.get(stream_key) {
            Some(v) => v,
            None => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for ev in entries {
            let include = match after_id {
                Some(cursor) => ev.id > cursor,
                None => true,
            };
            if include {
                out.push(ev.clone());
                if limit > 0 && out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    async fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        let mut streams = self.streams.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entries) = streams.get_mut(stream_key) {
            if entries.len() > max_len {
                let drop_count = entries.len() - max_len;
                entries.drain(0..drop_count);
                return Ok(drop_count);
            }
        }
        Ok(0)
    }

    async fn ping(&self) -> Result<(), String> {
        self.healthy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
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

    #[tokio::test]
    async fn replay_with_last_event_id_and_trim() {
        let backend = Arc::new(InMemoryRedisStreamBackend::new());
        let hub = EventStreamHub::new(backend, 100);

        let e1 = hub
            .publish_chat_delta("conv_1", r#"{"delta":"hello"}"#.to_string())
            .await
            .unwrap();
        let e2 = hub
            .publish_chat_delta("conv_1", r#"{"delta":" world"}"#.to_string())
            .await
            .unwrap();
        let e3 = hub
            .publish_compliance_violation("conv_1", r#"{"status":"blocked"}"#.to_string())
            .await
            .unwrap();

        assert!(e1.id < e2.id && e2.id < e3.id);

        let resumed = hub
            .replay_from(
                &EventStreamHub::chat_stream_key("conv_1"),
                Some(&e1.id.to_string()),
                50,
            )
            .await
            .unwrap();
        assert_eq!(resumed.len(), 2);
        assert_eq!(resumed[0].id, e2.id);
        assert_eq!(resumed[1].event, EventKind::ComplianceViolation);

        let sse = hub
            .replay_as_sse(
                &EventStreamHub::chat_stream_key("conv_1"),
                Some(&e2.id.to_string()),
                50,
            )
            .await
            .unwrap();
        assert!(sse.contains("event: compliance_violation\n"));
        assert!(sse.contains(&format!("id: {}\n", e3.id)));

        assert!(hub
            .replay_from(&EventStreamHub::chat_stream_key("conv_1"), Some("bad-id"), 10)
            .await
            .is_err());
    }
}
