//! Persistent [`RedisSessionStore`] and high-level [`RedisCache`] / rate-limiter wrapper
//! backed by [`RedisPool`].

use serde::{Deserialize, Serialize};

use crate::auth::{InMemorySessionStore, Role, SessionRecord, SessionStore};
use crate::crypto::{constant_time_eq, unix_now_secs};

use super::RedisPool;

const DEFAULT_REVOKED_TTL_SECS: u64 = 7 * 24 * 3600;
const USER_MEMORY_TTL_SECS: u64 = 30 * 24 * 3600;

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
