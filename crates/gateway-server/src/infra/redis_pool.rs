//! Pooled Redis client (`r2d2` + `redis 0.27`), [`RedisStreamBackend`] implementation,
//! persistent [`RedisSessionStore`], and high-level [`RedisCache`] / rate-limiter wrapper.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::auth::{InMemorySessionStore, Role, SessionRecord, SessionStore};
use crate::crypto::{constant_time_eq, unix_now_secs};
use crate::streams::{EventKind, RedisStreamBackend, StreamError, StreamEvent, StreamId};

const DEFAULT_REVOKED_TTL_SECS: u64 = 7 * 24 * 3600;
const USER_MEMORY_TTL_SECS: u64 = 30 * 24 * 3600;

/// Thread-safe pooled Redis client backed by `r2d2::Pool<redis::Client>`.
#[derive(Clone)]
pub struct RedisPool {
    pool: r2d2::Pool<redis::Client>,
}

impl RedisPool {
    /// Open a Redis client from `url` and build an `r2d2` connection pool
    /// (`max_size = 16`, `connection_timeout = 3s`).
    pub fn from_url(url: &str) -> Result<Self, String> {
        let client = redis::Client::open(url)
            .map_err(|e| format!("failed to open redis client: {e}"))?;
        let pool = r2d2::Pool::builder()
            .max_size(16)
            .connection_timeout(Duration::from_secs(3))
            .build(client)
            .map_err(|e| format!("failed to build redis connection pool: {e}"))?;
        Ok(Self { pool })
    }

    fn conn(&self) -> Result<r2d2::PooledConnection<redis::Client>, String> {
        self.pool
            .get()
            .map_err(|e| format!("failed to acquire redis connection from pool: {e}"))
    }

    /// Execute `PING` against a pooled connection.
    pub fn ping(&self) -> Result<(), String> {
        let mut conn = self.conn()?;
        let pong: String = redis::cmd("PING")
            .query(&mut *conn)
            .map_err(|e| format!("redis PING failed: {e}"))?;
        if pong.eq_ignore_ascii_case("PONG") {
            Ok(())
        } else {
            Err(format!("unexpected redis PING response: {pong}"))
        }
    }

    /// `GET key`
    pub fn get(&self, key: &str) -> Result<Option<String>, String> {
        let mut conn = self.conn()?;
        redis::cmd("GET")
            .arg(key)
            .query(&mut *conn)
            .map_err(|e| format!("redis GET failed: {e}"))
    }

    /// `SET key value EX ttl_secs`
    pub fn set_ex(&self, key: &str, value: &str, ttl_secs: u64) -> Result<(), String> {
        let mut conn = self.conn()?;
        let ttl = ttl_secs.max(1);
        redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("EX")
            .arg(ttl)
            .query::<()>(&mut *conn)
            .map_err(|e| format!("redis SET EX failed: {e}"))
    }

    /// Atomic `SET key value NX EX ttl_secs`. Returns `true` if the key was set.
    pub fn set_nx_ex(&self, key: &str, value: &str, ttl_secs: u64) -> Result<bool, String> {
        let mut conn = self.conn()?;
        let ttl = ttl_secs.max(1);
        let res: Option<String> = redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("NX")
            .arg("EX")
            .arg(ttl)
            .query(&mut *conn)
            .map_err(|e| format!("redis SET NX EX failed: {e}"))?;
        Ok(res.is_some())
    }

    /// `DEL key`
    pub fn del(&self, key: &str) -> Result<(), String> {
        let mut conn = self.conn()?;
        redis::cmd("DEL")
            .arg(key)
            .query::<()>(&mut *conn)
            .map_err(|e| format!("redis DEL failed: {e}"))
    }

    /// Increment counter with `INCR` and apply `EXPIRE key ttl_secs` when `count == 1`.
    pub fn incr_with_ttl(&self, key: &str, ttl_secs: u64) -> Result<i64, String> {
        let mut conn = self.conn()?;
        let count: i64 = redis::cmd("INCR")
            .arg(key)
            .query(&mut *conn)
            .map_err(|e| format!("redis INCR failed: {e}"))?;
        if count == 1 {
            let ttl = ttl_secs.max(1);
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl)
                .query::<()>(&mut *conn)
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(count)
    }

    /// `SADD key member` with optional `EXPIRE key ttl_secs`.
    pub fn sadd(&self, key: &str, member: &str, ttl_secs: Option<u64>) -> Result<(), String> {
        let mut conn = self.conn()?;
        redis::cmd("SADD")
            .arg(key)
            .arg(member)
            .query::<()>(&mut *conn)
            .map_err(|e| format!("redis SADD failed: {e}"))?;
        if let Some(ttl) = ttl_secs {
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl.max(1))
                .query::<()>(&mut *conn)
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(())
    }

    /// `SMEMBERS key`
    pub fn smembers(&self, key: &str) -> Result<Vec<String>, String> {
        let mut conn = self.conn()?;
        redis::cmd("SMEMBERS")
            .arg(key)
            .query(&mut *conn)
            .map_err(|e| format!("redis SMEMBERS failed: {e}"))
    }

    /// `SREM key member`
    pub fn srem(&self, key: &str, member: &str) -> Result<(), String> {
        let mut conn = self.conn()?;
        redis::cmd("SREM")
            .arg(key)
            .arg(member)
            .query::<()>(&mut *conn)
            .map_err(|e| format!("redis SREM failed: {e}"))
    }

    /// `HSET key field value` with optional `EXPIRE key ttl_secs`.
    pub fn hset(
        &self,
        key: &str,
        field: &str,
        value: &str,
        ttl_secs: Option<u64>,
    ) -> Result<(), String> {
        let mut conn = self.conn()?;
        redis::cmd("HSET")
            .arg(key)
            .arg(field)
            .arg(value)
            .query::<()>(&mut *conn)
            .map_err(|e| format!("redis HSET failed: {e}"))?;
        if let Some(ttl) = ttl_secs {
            redis::cmd("EXPIRE")
                .arg(key)
                .arg(ttl.max(1))
                .query::<()>(&mut *conn)
                .map_err(|e| format!("redis EXPIRE failed: {e}"))?;
        }
        Ok(())
    }

    /// `HGETALL key` returned as `(field, value)` pairs.
    pub fn hgetall(&self, key: &str) -> Result<Vec<(String, String)>, String> {
        let mut conn = self.conn()?;
        let flat: Vec<String> = redis::cmd("HGETALL")
            .arg(key)
            .query(&mut *conn)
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
    pub fn xadd_raw(
        &self,
        stream_key: &str,
        fields: &[(&str, &str)],
        max_len: Option<usize>,
    ) -> Result<String, String> {
        let mut conn = self.conn()?;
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
        cmd.query(&mut *conn)
            .map_err(|e| format!("redis XADD failed: {e}"))
    }

    /// Read raw Redis Stream entries (`XRANGE key start + COUNT limit`) returning `(id, Vec<(field, value)>)`.
    pub fn xrange_raw(
        &self,
        stream_key: &str,
        after_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Vec<(String, String)>)>, String> {
        let mut conn = self.conn()?;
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
            .query(&mut *conn)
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

impl RedisStreamBackend for RedisPool {
    fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let mut conn = self.conn().map_err(StreamError::BackendUnavailable)?;
        let raw_id: String = redis::cmd("XADD")
            .arg(stream_key)
            .arg("*")
            .arg("event")
            .arg(event.as_str())
            .arg("data")
            .arg(&data_json)
            .query(&mut *conn)
            .map_err(|e| StreamError::BackendUnavailable(format!("redis XADD failed: {e}")))?;
        let id = StreamId::parse(&raw_id)?;
        Ok(StreamEvent {
            id,
            stream_key: stream_key.to_string(),
            event,
            data_json,
        })
    }

    fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let mut conn = self.conn().map_err(StreamError::BackendUnavailable)?;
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
            .query(&mut *conn)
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

    fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        let mut conn = self.conn().map_err(StreamError::BackendUnavailable)?;
        let trimmed: usize = redis::cmd("XTRIM")
            .arg(stream_key)
            .arg("MAXLEN")
            .arg("~")
            .arg(max_len)
            .query(&mut *conn)
            .map_err(|e| StreamError::BackendUnavailable(format!("redis XTRIM failed: {e}")))?;
        Ok(trimmed)
    }

    fn ping(&self) -> Result<(), String> {
        RedisPool::ping(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSession {
    session_id: String,
    user_id: String,
    role: String,
    issued_at: u64,
    expires_at: u64,
    revoked_at: Option<u64>,
}

impl From<&SessionRecord> for StoredSession {
    fn from(s: &SessionRecord) -> Self {
        Self {
            session_id: s.session_id.clone(),
            user_id: s.user_id.clone(),
            role: s.role.as_str().to_string(),
            issued_at: s.issued_at,
            expires_at: s.expires_at,
            revoked_at: s.revoked_at,
        }
    }
}

impl StoredSession {
    fn into_record(self) -> SessionRecord {
        SessionRecord {
            session_id: self.session_id,
            user_id: self.user_id,
            role: Role::parse(&self.role).unwrap_or(Role::User),
            issued_at: self.issued_at,
            expires_at: self.expires_at,
            revoked_at: self.revoked_at,
        }
    }
}

/// Redis-backed revocable [`SessionStore`] with an [`InMemorySessionStore`] fallback
/// for graceful degradation during transient Redis blips.
pub struct RedisSessionStore {
    pool: RedisPool,
    fallback: InMemorySessionStore,
}

impl RedisSessionStore {
    pub fn new(pool: RedisPool) -> Self {
        Self {
            pool,
            fallback: InMemorySessionStore::new(),
        }
    }

    fn active_key(session_id: &str) -> String {
        format!("session:active:{session_id}")
    }

    fn revoked_key(session_id: &str) -> String {
        format!("session:revoked:{session_id}")
    }

    fn user_sessions_key(user_id: &str) -> String {
        format!("user:sessions:{user_id}")
    }
}

impl SessionStore for RedisSessionStore {
    fn save_session(&self, session: SessionRecord) {
        self.fallback.save_session(session.clone());

        let now = unix_now_secs();
        let ttl = session.expires_at.saturating_sub(now).max(60);

        if let Ok(payload) = serde_json::to_string(&StoredSession::from(&session)) {
            let _ = self
                .pool
                .set_ex(&Self::active_key(&session.session_id), &payload, ttl);
            let _ = self.pool.sadd(
                &Self::user_sessions_key(&session.user_id),
                &session.session_id,
                Some(ttl),
            );
            if let Some(revoked_at) = session.revoked_at {
                let rev_ttl = ttl.max(DEFAULT_REVOKED_TTL_SECS);
                let _ = self.pool.set_ex(
                    &Self::revoked_key(&session.session_id),
                    &revoked_at.to_string(),
                    rev_ttl,
                );
            }
        }
    }

    fn get_session(&self, session_id: &str) -> Option<SessionRecord> {
        let active_key = Self::active_key(session_id);
        let revoked_key = Self::revoked_key(session_id);

        // Check persistent revocation marker first so revocations survive restarts.
        match self.pool.get(&revoked_key) {
            Ok(Some(ts_str)) => {
                let revoked_ts = ts_str.parse::<u64>().unwrap_or_else(|_| unix_now_secs());
                if let Ok(Some(raw)) = self.pool.get(&active_key) {
                    if let Ok(stored) = serde_json::from_str::<StoredSession>(&raw) {
                        let mut rec = stored.into_record();
                        rec.revoked_at = Some(revoked_ts);
                        return Some(rec);
                    }
                }
                if let Some(mut rec) = self.fallback.get_session(session_id) {
                    rec.revoked_at = Some(revoked_ts);
                    return Some(rec);
                }
                return Some(SessionRecord {
                    session_id: session_id.to_string(),
                    user_id: String::new(),
                    role: Role::User,
                    issued_at: 0,
                    expires_at: 0,
                    revoked_at: Some(revoked_ts),
                });
            }
            Ok(None) => {}
            Err(_) => {
                // Redis unreachable: degrade gracefully to in-memory fallback.
                return self.fallback.get_session(session_id);
            }
        }

        match self.pool.get(&active_key) {
            Ok(Some(raw)) => match serde_json::from_str::<StoredSession>(&raw) {
                Ok(stored) => {
                    let mut rec = stored.into_record();
                    if rec.revoked_at.is_none() {
                        if let Some(fb) = self.fallback.get_session(session_id) {
                            if fb.revoked_at.is_some() {
                                rec.revoked_at = fb.revoked_at;
                            }
                        }
                    }
                    Some(rec)
                }
                Err(_) => self.fallback.get_session(session_id),
            },
            Ok(None) => None,
            Err(_) => self.fallback.get_session(session_id),
        }
    }

    fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool {
        let fallback_revoked = self.fallback.revoke_session(session_id, revoked_at);
        let active_key = Self::active_key(session_id);
        let revoked_key = Self::revoked_key(session_id);

        let mut existed_in_redis = false;
        let mut rev_ttl = DEFAULT_REVOKED_TTL_SECS;

        if let Ok(Some(raw)) = self.pool.get(&active_key) {
            existed_in_redis = true;
            if let Ok(stored) = serde_json::from_str::<StoredSession>(&raw) {
                let now = unix_now_secs();
                rev_ttl = stored
                    .expires_at
                    .saturating_sub(now)
                    .max(DEFAULT_REVOKED_TTL_SECS);
                let _ = self
                    .pool
                    .srem(&Self::user_sessions_key(&stored.user_id), session_id);
            }
        }

        let _ = self
            .pool
            .set_ex(&revoked_key, &revoked_at.to_string(), rev_ttl);
        let _ = self.pool.del(&active_key);

        existed_in_redis || fallback_revoked
    }

    fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize {
        let fallback_count = self.fallback.revoke_all_for_user(user_id, revoked_at);
        let user_key = Self::user_sessions_key(user_id);

        match self.pool.smembers(&user_key) {
            Ok(session_ids) => {
                let mut redis_count = 0usize;
                for sid in &session_ids {
                    let _ = self.pool.set_ex(
                        &Self::revoked_key(sid),
                        &revoked_at.to_string(),
                        DEFAULT_REVOKED_TTL_SECS,
                    );
                    let _ = self.pool.del(&Self::active_key(sid));
                    let _ = self.fallback.revoke_session(sid, revoked_at);
                    redis_count += 1;
                }
                let _ = self.pool.del(&user_key);
                redis_count.max(fallback_count)
            }
            Err(_) => fallback_count,
        }
    }
}

/// Thin high-level cache, rate-limiter, email-code, and user-memory wrapper around `Option<RedisPool>`.
#[derive(Clone)]
pub struct RedisCache {
    pool: Option<RedisPool>,
}

impl RedisCache {
    pub fn new(pool: Option<RedisPool>) -> Self {
        Self { pool }
    }

    /// Fixed-window rate limiter. Returns `Err(window_secs)` when `max_requests` is exceeded.
    /// Fails open (`Ok(())`) if Redis is not configured or unavailable.
    pub fn check_rate_limit(
        &self,
        bucket: &str,
        max_requests: i64,
        window_secs: u64,
    ) -> Result<(), u64> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let key = format!("ratelimit:{bucket}");
        match pool.incr_with_ttl(&key, window_secs) {
            Ok(count) if count > max_requests => Err(window_secs),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Store an email verification code with an atomic cooldown guard
    /// (`auth:cooldown:<email>` via `SET NX EX` and `auth:email_code:<email>` via `SET EX`).
    /// Returns `Err(cooldown_secs)` if a code was already issued within the cooldown window.
    pub fn set_email_code(
        &self,
        email: &str,
        code: &str,
        cooldown_secs: u64,
        ttl_secs: u64,
    ) -> Result<(), u64> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let email_norm = email.trim().to_ascii_lowercase();
        let cooldown_key = format!("auth:cooldown:{email_norm}");
        let code_key = format!("auth:email_code:{email_norm}");

        match pool.set_nx_ex(&cooldown_key, "1", cooldown_secs) {
            Ok(false) => return Err(cooldown_secs),
            Ok(true) => {
                let _ = pool.set_ex(&code_key, code.trim(), ttl_secs);
                Ok(())
            }
            Err(_) => Ok(()),
        }
    }

    /// Verify an email verification code and delete it on match.
    pub fn verify_email_code(&self, email: &str, code: &str) -> Result<bool, String> {
        let pool = self
            .pool
            .as_ref()
            .ok_or_else(|| "redis unavailable".to_string())?;
        let email_norm = email.trim().to_ascii_lowercase();
        let code_norm = code.trim();
        let code_key = format!("auth:email_code:{email_norm}");

        match pool.get(&code_key)? {
            Some(stored) => {
                if constant_time_eq(stored.as_bytes(), code_norm.as_bytes()) {
                    let _ = pool.del(&code_key);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            None => Ok(false),
        }
    }

    /// Best-effort cache lookup; returns `None` if missing or Redis is unavailable.
    pub fn get_cached(&self, key: &str) -> Option<String> {
        self.pool.as_ref().and_then(|p| p.get(key).ok().flatten())
    }

    /// Best-effort cache write with TTL.
    pub fn set_cached(&self, key: &str, value: &str, ttl_secs: u64) {
        if let Some(pool) = &self.pool {
            let _ = pool.set_ex(key, value, ttl_secs);
        }
    }

    /// Best-effort cache invalidation.
    pub fn invalidate(&self, key: &str) {
        if let Some(pool) = &self.pool {
            let _ = pool.del(key);
        }
    }

    /// Persist a user memory fact in `mem:user:<uid>` hash with a 30-day TTL.
    pub fn put_user_memory(&self, user_id: &str, fact_key: &str, fact_value: &str) {
        if let Some(pool) = &self.pool {
            let key = format!("mem:user:{user_id}");
            let _ = pool.hset(&key, fact_key, fact_value, Some(USER_MEMORY_TTL_SECS));
        }
    }

    /// Fast `<30ms` lookup of all user memory facts from `mem:user:<uid>`.
    pub fn get_user_memories(&self, user_id: &str) -> Vec<(String, String)> {
        self.pool
            .as_ref()
            .and_then(|p| p.hgetall(&format!("mem:user:{user_id}")).ok())
            .unwrap_or_default()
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

    #[test]
    fn redis_cache_without_pool_fails_open() {
        let cache = RedisCache::new(None);
        assert_eq!(cache.check_rate_limit("ip:1.2.3.4", 10, 60), Ok(()));
        assert_eq!(cache.set_email_code("a@example.com", "123456", 60, 600), Ok(()));
        assert!(cache.verify_email_code("a@example.com", "123456").is_err());
        assert_eq!(cache.get_cached("k"), None);
        assert!(cache.get_user_memories("u1").is_empty());
    }

    #[test]
    fn stored_session_round_trip() {
        let rec = SessionRecord {
            session_id: "sess_1".to_string(),
            user_id: "u_1".to_string(),
            role: Role::Admin,
            issued_at: 100,
            expires_at: 200,
            revoked_at: Some(150),
        };
        let json = serde_json::to_string(&StoredSession::from(&rec)).unwrap();
        let decoded: StoredSession = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.into_record(), rec);
    }
}
