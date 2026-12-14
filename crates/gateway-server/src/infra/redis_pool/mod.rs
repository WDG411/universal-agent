//! Async pooled Redis client (`deadpool-redis` + `redis 0.27 tokio-comp`),
//! [`RedisStreamBackend`] implementation, and re-exports for [`RedisSessionStore`] and [`RedisCache`].

mod session_cache;

use std::time::Duration;

use deadpool_redis::{Config as DeadpoolRedisConfig, Connection, Pool, PoolConfig, Runtime, Timeouts};

use crate::streams::{EventKind, RedisStreamBackend, StreamError, StreamEvent, StreamId};

pub use session_cache::{RedisCache, RedisSessionStore};

const DEFAULT_REDIS_POOL_MAX_SIZE: usize = 64;
const DEFAULT_REDIS_TIMEOUT_SECS: u64 = 3;

/// Thread-safe async pooled Redis client backed by `deadpool_redis::Pool`.
#[derive(Clone)]
pub struct RedisPool {
    pool: Pool,
    client: redis::Client,
}

impl RedisPool {
    /// Open a Redis async pool from `url` (`max_size = 64`, `timeout = 3s`).
    pub fn from_url(url: &str) -> Result<Self, String> {
        let mut cfg = DeadpoolRedisConfig::from_url(url);
        cfg.pool = Some(PoolConfig {
            max_size: DEFAULT_REDIS_POOL_MAX_SIZE,
            timeouts: Timeouts {
                wait: Some(Duration::from_secs(DEFAULT_REDIS_TIMEOUT_SECS)),
                create: Some(Duration::from_secs(DEFAULT_REDIS_TIMEOUT_SECS)),
                recycle: Some(Duration::from_secs(DEFAULT_REDIS_TIMEOUT_SECS)),
            },
            ..Default::default()
        });
        let client = redis::Client::open(url)
            .map_err(|e| format!("failed to build dedicated redis client: {e}"))?;
        let pool = cfg
            .create_pool(Some(Runtime::Tokio1))
            .map_err(|e| format!("failed to build redis async pool: {e}"))?;
        Ok(Self { pool, client })
    }

    #[cfg(test)]
    pub fn from_url_lazy(url: &str) -> Result<Self, String> {
        let mut cfg = DeadpoolRedisConfig::from_url(url);
        cfg.pool = Some(PoolConfig {
            max_size: 4,
            timeouts: Timeouts {
                wait: Some(Duration::from_millis(200)),
                create: Some(Duration::from_millis(200)),
                recycle: Some(Duration::from_millis(200)),
            },
            ..Default::default()
        });
        let client = redis::Client::open(url)
            .map_err(|e| format!("failed to build lazy dedicated redis client: {e}"))?;
        let pool = cfg
            .create_pool(Some(Runtime::Tokio1))
            .map_err(|e| format!("failed to build lazy redis async pool: {e}"))?;
        Ok(Self { pool, client })
    }

    async fn conn(&self) -> Result<Connection, String> {
        self.pool
            .get()
            .await
            .map_err(|e| format!("failed to acquire redis connection from pool: {e}"))
    }

    /// Execute `PING` against a pooled async connection.
    pub async fn ping(&self) -> Result<(), String> {
        let mut conn = self.conn().await?;
        let pong: String = redis::cmd("PING")
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis PING failed: {e}"))?;
        if pong.eq_ignore_ascii_case("PONG") {
            Ok(())
        } else {
            Err(format!("unexpected redis PING response: {pong}"))
        }
    }

    /// `GET key`
    pub async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let mut conn = self.conn().await?;
        redis::cmd("GET")
            .arg(key)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis GET failed: {e}"))
    }

    /// `SET key value EX ttl_secs`
    pub async fn set_ex(&self, key: &str, value: &str, ttl_secs: u64) -> Result<(), String> {
        let mut conn = self.conn().await?;
        let ttl = ttl_secs.max(1);
        redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("EX")
            .arg(ttl)
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|e| format!("redis SET EX failed: {e}"))
    }

    /// Atomic `SET key value NX EX ttl_secs`. Returns `true` if the key was set.
    pub async fn set_nx_ex(&self, key: &str, value: &str, ttl_secs: u64) -> Result<bool, String> {
        let mut conn = self.conn().await?;
        let ttl = ttl_secs.max(1);
        let res: Option<String> = redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("NX")
            .arg("EX")
            .arg(ttl)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis SET NX EX failed: {e}"))?;
        Ok(res.is_some())
    }

    /// `TTL key` (returns remaining seconds, or -1/-2 when no TTL / key missing).
    pub async fn ttl(&self, key: &str) -> Result<i64, String> {
        let mut conn = self.conn().await?;
        redis::cmd("TTL")
            .arg(key)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis TTL failed: {e}"))
    }

    /// `DEL key`
    pub async fn del(&self, key: &str) -> Result<(), String> {
        let mut conn = self.conn().await?;
        redis::cmd("DEL")
            .arg(key)
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|e| format!("redis DEL failed: {e}"))
    }

    /// Increment counter with `INCR` and apply `EXPIRE key ttl_secs` when `count == 1`.
    pub async fn incr_with_ttl(&self, key: &str, ttl_secs: u64) -> Result<i64, String> {
        let mut conn = self.conn().await?;
        let count: i64 = redis::cmd("INCR")
            .arg(key)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis INCR failed: {e}"))?;
        if count == 1 {
            let ttl = ttl_secs.max(1);
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl)
                .query_async::<()>(&mut *conn)
                .await
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(count)
    }

    /// `SADD key member` with optional `EXPIRE key ttl_secs`.
    pub async fn sadd(&self, key: &str, member: &str, ttl_secs: Option<u64>) -> Result<(), String> {
        let mut conn = self.conn().await?;
        redis::cmd("SADD")
            .arg(key)
            .arg(member)
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|e| format!("redis SADD failed: {e}"))?;
        if let Some(ttl) = ttl_secs {
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl.max(1))
                .query_async::<()>(&mut *conn)
                .await
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(())
    }

    /// `SMEMBERS key`
    pub async fn smembers(&self, key: &str) -> Result<Vec<String>, String> {
        let mut conn = self.conn().await?;
        redis::cmd("SMEMBERS")
            .arg(key)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis SMEMBERS failed: {e}"))
    }

    /// `SREM key member`
    pub async fn srem(&self, key: &str, member: &str) -> Result<(), String> {
        let mut conn = self.conn().await?;
        redis::cmd("SREM")
            .arg(key)
            .arg(member)
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|e| format!("redis SREM failed: {e}"))
    }

    /// `HSET key field value` with optional `EXPIRE key ttl_secs`.
    pub async fn hset(
        &self,
        key: &str,
        field: &str,
        value: &str,
        ttl_secs: Option<u64>,
    ) -> Result<(), String> {
        let mut conn = self.conn().await?;
        redis::cmd("HSET")
            .arg(key)
            .arg(field)
            .arg(value)
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|e| format!("redis HSET failed: {e}"))?;
        if let Some(ttl) = ttl_secs {
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl.max(1))
                .query_async::<()>(&mut *conn)
                .await
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(())
    }

    /// `HGETALL key` returned as `(field, value)` pairs.
    pub async fn hgetall(&self, key: &str) -> Result<Vec<(String, String)>, String> {
        let mut conn = self.conn().await?;
        let flat: Vec<String> = redis::cmd("HGETALL")
            .arg(key)
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis HGETALL failed: {e}"))?;
        let mut pairs = Vec::with_capacity(flat.len() / 2);
        let mut iter = flat.into_iter();
        while let (Some(k), Some(v)) = (iter.next(), iter.next()) {
            pairs.push((k, v));
        }
        Ok(pairs)
    }

    /// Raw `XADD stream_key [MAXLEN ~ max_len] * field1 value1 ...`
    /// (used for `compliance_violation`, `stream:knowledge:<uid>`, etc.).
    pub async fn xadd_raw(
        &self,
        stream_key: &str,
        fields: &[(&str, &str)],
        max_len: Option<usize>,
    ) -> Result<String, String> {
        let mut conn = self.conn().await?;
        let mut cmd = redis::cmd("XADD");
        cmd.arg(stream_key);
        if let Some(limit) = max_len {
            if limit > 0 {
                cmd.arg("MAXLEN").arg("~").arg(limit);
            }
        }
        cmd.arg("*");
        for (field, value) in fields {
            cmd.arg(*field).arg(*value);
        }
        cmd.query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis XADD failed: {e}"))
    }

    /// Read raw Redis Stream entries (`XRANGE key start + COUNT limit`) returning `(id, Vec<(field, value)>)`.
    pub async fn xrange_raw(
        &self,
        stream_key: &str,
        after_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Vec<(String, String)>)>, String> {
        let mut conn = self.conn().await?;
        let start = match after_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => format!("({id}"),
            None => "-".to_string(),
        };
        let mut cmd = redis::cmd("XRANGE");
        cmd.arg(stream_key).arg(&start).arg("+");
        if limit > 0 {
            cmd.arg("COUNT").arg(limit);
        }
        let reply: redis::streams::StreamRangeReply = cmd
            .query_async(&mut *conn)
            .await
            .map_err(|e| format!("redis XRANGE failed: {e}"))?;
        let mut out = Vec::with_capacity(reply.ids.len());
        for entry in reply.ids {
            let mut fields = Vec::with_capacity(entry.map.len());
            for (k, v) in entry.map {
                if let Ok(val_str) = redis::from_redis_value::<String>(&v) {
                    fields.push((k, val_str));
                }
            }
            out.push((entry.id, fields));
        }
        Ok(out)
    }

    /// Open a dedicated non-pooled async Redis connection exclusively for a single
    /// long-lived SSE `XREAD BLOCK` subscriber. Never borrows from `deadpool_redis::Pool`,
    /// and dropping the returned connection immediately closes the underlying socket.
    pub async fn open_dedicated_stream_conn(
        &self,
    ) -> Result<redis::aio::MultiplexedConnection, String> {
        tokio::time::timeout(
            Duration::from_secs(DEFAULT_REDIS_TIMEOUT_SECS),
            self.client.get_multiplexed_async_connection(),
        )
        .await
        .map_err(|_| "redis dedicated stream connect timed out".to_string())?
        .map_err(|e| format!("failed to open dedicated redis stream connection: {e}"))
    }

    /// Async non-blocking Redis Stream read (`XREAD BLOCK <block_ms> COUNT <count> STREAMS <stream_key> <last_id>`)
    /// executed on a caller-owned dedicated connection (never borrowing from the shared pool).
    pub async fn xread_block_on_conn(
        conn: &mut redis::aio::MultiplexedConnection,
        stream_key: &str,
        last_id: &str,
        block_ms: usize,
        count: usize,
    ) -> Result<Vec<(String, Vec<(String, String)>)>, String> {
        let cursor = match last_id.trim() {
            "" => "$",
            id => id,
        };
        let effective_count = count.max(1);
        let read_timeout = Duration::from_millis((block_ms as u64).saturating_add(3_000));

        let mut cmd = redis::cmd("XREAD");
        cmd.arg("BLOCK")
            .arg(block_ms)
            .arg("COUNT")
            .arg(effective_count)
            .arg("STREAMS")
            .arg(stream_key)
            .arg(cursor);

        let reply: Option<redis::streams::StreamReadReply> =
            match tokio::time::timeout(read_timeout, cmd.query_async(conn)).await {
                Ok(res) => res.map_err(|e| format!("redis XREAD BLOCK failed: {e}"))?,
                Err(_) => return Ok(Vec::new()),
            };

        let Some(stream_reply) = reply else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for key in stream_reply.keys {
            for entry in key.ids {
                let mut fields = Vec::with_capacity(entry.map.len());
                for (k, v) in entry.map {
                    if let Ok(val_str) = redis::from_redis_value::<String>(&v) {
                        fields.push((k, val_str));
                    }
                }
                out.push((entry.id, fields));
            }
        }
        Ok(out)
    }

    /// Typed `XADD` appending a [`StreamEvent`] to `stream_key`.
    pub async fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let mut conn = self.conn().await.map_err(StreamError::BackendUnavailable)?;
        let raw_id: String = redis::cmd("XADD")
            .arg(stream_key)
            .arg("*")
            .arg("event")
            .arg(event.as_str())
            .arg("data")
            .arg(&data_json)
            .query_async(&mut *conn)
            .await
            .map_err(|e| StreamError::BackendUnavailable(format!("redis XADD failed: {e}")))?;
        let id = StreamId::parse(&raw_id)?;
        Ok(StreamEvent {
            id,
            stream_key: stream_key.to_string(),
            event,
            data_json,
        })
    }

    /// Typed `XRANGE` returning all events strictly after `after_id`.
    pub async fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let mut conn = self.conn().await.map_err(StreamError::BackendUnavailable)?;
        let start = match after_id {
            Some(cursor) => {
                if cursor.seq == u64::MAX {
                    format!("{}-0", cursor.ms.saturating_add(1))
                } else {
                    format!("{}-{}", cursor.ms, cursor.seq + 1)
                }
            }
            None => "-".to_string(),
        };

        let mut cmd = redis::cmd("XRANGE");
        cmd.arg(stream_key).arg(&start).arg("+");
        if limit > 0 {
            cmd.arg("COUNT").arg(limit);
        }

        let reply: redis::streams::StreamRangeReply = cmd
            .query_async(&mut *conn)
            .await
            .map_err(|e| StreamError::BackendUnavailable(format!("redis XRANGE failed: {e}")))?;

        let mut events = Vec::with_capacity(reply.ids.len());
        for entry in reply.ids {
            let id = match StreamId::parse(&entry.id) {
                Ok(parsed) => parsed,
                Err(_) => continue,
            };
            if let Some(cursor) = after_id {
                if id <= cursor {
                    continue;
                }
            }
            let event_str = match entry.get::<String>("event") {
                Some(s) => s,
                None => continue,
            };
            let event = match parse_event_kind(&event_str) {
                Some(kind) => kind,
                None => continue,
            };
            let data_json = entry.get::<String>("data").unwrap_or_default();
            events.push(StreamEvent {
                id,
                stream_key: stream_key.to_string(),
                event,
                data_json,
            });
        }
        Ok(events)
    }

    /// Typed `XTRIM MAXLEN ~ max_len`.
    pub async fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        let mut conn = self.conn().await.map_err(StreamError::BackendUnavailable)?;
        let trimmed: usize = redis::cmd("XTRIM")
            .arg(stream_key)
            .arg("MAXLEN")
            .arg("~")
            .arg(max_len)
            .query_async(&mut *conn)
            .await
            .map_err(|e| StreamError::BackendUnavailable(format!("redis XTRIM failed: {e}")))?;
        Ok(trimmed)
    }
}

fn parse_event_kind(raw: &str) -> Option<EventKind> {
    match raw.trim() {
        "chat_delta" => Some(EventKind::ChatDelta),
        "chat_done" => Some(EventKind::ChatDone),
        "compliance_violation" => Some(EventKind::ComplianceViolation),
        "android_release" => Some(EventKind::AndroidRelease),
        "config_refresh" => Some(EventKind::ConfigRefresh),
        _ => None,
    }
}

#[async_trait::async_trait]
impl RedisStreamBackend for RedisPool {
    async fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        RedisPool::xadd(self, stream_key, event, data_json).await
    }

    async fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        RedisPool::xrange_after(self, stream_key, after_id, limit).await
    }

    async fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        RedisPool::xtrim(self, stream_key, max_len).await
    }

    async fn ping(&self) -> Result<(), String> {
        RedisPool::ping(self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_event_kind_variants() {
        assert_eq!(parse_event_kind("chat_delta"), Some(EventKind::ChatDelta));
        assert_eq!(parse_event_kind("chat_done"), Some(EventKind::ChatDone));
        assert_eq!(
            parse_event_kind("compliance_violation"),
            Some(EventKind::ComplianceViolation)
        );
        assert_eq!(
            parse_event_kind("android_release"),
            Some(EventKind::AndroidRelease)
        );
        assert_eq!(
            parse_event_kind("config_refresh"),
            Some(EventKind::ConfigRefresh)
        );
        assert_eq!(parse_event_kind("unknown_event"), None);
    }
}
