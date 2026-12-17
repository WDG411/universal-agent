//! JWT token verification, refresh token lifecycle, logout, and RBAC enforcement for `AuthService`.

use std::sync::atomic::Ordering;

use crate::crypto::{sign_jwt_hs256, unix_now_secs, verify_jwt_hs256, JwtClaims};

use super::{
    AuthError, AuthPrincipal, AuthService, LoginResponse, Role, SessionRecord, StoredRefreshToken,
    UserRecord,
};

impl AuthService {
    /// Verify JWT, ensure its backing session has not been revoked, and confirm
    /// the user still exists and is active (reflecting their current role).
    pub async fn verify_token(&self, token: &str) -> Result<AuthPrincipal, AuthError> {
        let now = unix_now_secs();
        let claims = verify_jwt_hs256(token, &self.jwt_secret, now)
            .map_err(|e| AuthError::InvalidToken(e.to_string()))?;
        let sess = self
            .sessions
            .get_session(&claims.jti)
            .await
            .ok_or(AuthError::SessionRevoked)?;
        if sess.revoked_at.is_some() || now >= sess.expires_at {
            return Err(AuthError::SessionRevoked);
        }
        let user = self
            .users
            .find_by_id(&claims.sub)
            .await
            .ok_or_else(|| AuthError::InvalidToken("user no longer exists".to_string()))?;
        if !user.is_active {
            return Err(AuthError::UserDisabled);
        }
        Ok(AuthPrincipal {
            user_id: claims.sub,
            session_id: claims.jti,
            role: user.role,
        })
    }

    pub fn generate_refresh_token(&self) -> String {
        use std::io::Read;
        let mut buf = [0u8; 32];
        let mut ok = false;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                ok = true;
            }
        }
        if !ok {
            let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
            let now = unix_now_secs();
            let seed = format!("rt-{}-{}-{:p}", seq, now, &buf as *const _);
            buf = crate::crypto::sha256(seed.as_bytes());
        }
        crate::crypto::base64url_encode(&buf)
    }

    /// Issue a fresh HS256 access token + backing session record for an already-verified user.
    pub async fn issue_access_token_for_user(
        &self,
        user: &UserRecord,
        explicit_session_id: Option<&str>,
    ) -> LoginResponse {
        let now = unix_now_secs();
        let exp = now + self.jwt_ttl_secs;
        let session_id = match explicit_session_id {
            Some(sid) if !sid.trim().is_empty() => sid.trim().to_string(),
            _ => {
                let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
                format!("sess_{:06}_{}", seq, now)
            }
        };
        self.sessions
            .save_session(SessionRecord {
                session_id: session_id.clone(),
                user_id: user.id.clone(),
                role: user.role,
                issued_at: now,
                expires_at: exp,
                revoked_at: None,
            })
            .await;
        let claims = JwtClaims {
            sub: user.id.clone(),
            jti: session_id.clone(),
            role: user.role.as_str().to_string(),
            iat: now,
            exp,
        };
        let access_token = sign_jwt_hs256(&claims, &self.jwt_secret);
        LoginResponse {
            access_token,
            session_id,
            user_id: user.id.clone(),
            username: user.username.clone(),
            role: user.role,
            expires_at: exp,
        }
    }

    pub async fn create_redis_refresh_session(
        &self,
        user_id: &str,
        session_id: &str,
        token_hash: &str,
        ttl_secs: u64,
    ) {
        let exp = unix_now_secs() + ttl_secs;
        if let Some(ref pool) = self.redis_pool {
            let record = StoredRefreshToken {
                session_id: session_id.to_string(),
                user_id: user_id.to_string(),
                expires_at: exp,
                used: false,
            };
            match serde_json::to_string(&record) {
                Ok(payload) => {
                    let ttl = ttl_secs.max(60);
                    if let Err(err) = pool
                        .set_ex(&Self::redis_refresh_key(token_hash), &payload, ttl)
                        .await
                    {
                        eprintln!(
                            "[auth] redis create refresh session failed for user={}: {}",
                            user_id, err
                        );
                    }
                    let _ = pool
                        .sadd(&Self::redis_user_refresh_key(user_id), token_hash, Some(ttl))
                        .await;
                    let _ = pool
                        .sadd(
                            &Self::redis_session_refresh_key(session_id),
                            token_hash,
                            Some(ttl),
                        )
                        .await;
                }
                Err(err) => {
                    eprintln!("[auth] serialize refresh token failed: {}", err);
                }
            }
            return;
        }
        eprintln!("[auth] create_redis_refresh_session skipped: redis_pool not configured");
    }

    pub async fn rotate_redis_refresh_token(
        &self,
        old_hash: &str,
        new_hash: &str,
        ttl_secs: u64,
    ) -> Result<(String, String), String> {
        let now = unix_now_secs();
        if let Some(ref pool) = self.redis_pool {
            let old_key = Self::redis_refresh_key(old_hash);
            let raw = match pool.get(&old_key).await {
                Ok(Some(v)) => v,
                Ok(None) => return Err("INVALID_REFRESH_TOKEN".to_string()),
                Err(err) => {
                    eprintln!("[auth] redis rotate refresh token get failed: {}", err);
                    return Err("REFRESH_STORE_UNAVAILABLE".to_string());
                }
            };
            let mut record: StoredRefreshToken = serde_json::from_str(&raw)
                .map_err(|_| "INVALID_REFRESH_TOKEN".to_string())?;
            if record.used {
                let sess_key = Self::redis_session_refresh_key(&record.session_id);
                if let Ok(hashes) = pool.smembers(&sess_key).await {
                    for h in &hashes {
                        let _ = pool.del(&Self::redis_refresh_key(h)).await;
                    }
                }
                let _ = pool.del(&sess_key).await;
                self.sessions.revoke_session(&record.session_id, now).await;
                return Err("REFRESH_REUSED".to_string());
            }
            if now >= record.expires_at {
                let _ = pool.del(&old_key).await;
                return Err("SESSION_EXPIRED".to_string());
            }
            let sid = record.session_id.clone();
            let uid = record.user_id.clone();
            let remaining_ttl = record.expires_at.saturating_sub(now).max(60);
            record.used = true;
            if let Ok(used_payload) = serde_json::to_string(&record) {
                if let Err(err) = pool.set_ex(&old_key, &used_payload, remaining_ttl).await {
                    eprintln!("[auth] redis mark refresh token used failed: {}", err);
                }
            }
            let new_record = StoredRefreshToken {
                session_id: sid.clone(),
                user_id: uid.clone(),
                expires_at: now + ttl_secs,
                used: false,
            };
            let new_payload = serde_json::to_string(&new_record)
                .map_err(|e| format!("REFRESH_SERIALIZE_ERROR: {}", e))?;
            let ttl = ttl_secs.max(60);
            pool.set_ex(&Self::redis_refresh_key(new_hash), &new_payload, ttl)
                .await
                .map_err(|err| {
                    eprintln!("[auth] redis save rotated refresh token failed: {}", err);
                    "REFRESH_STORE_UNAVAILABLE".to_string()
                })?;
            let _ = pool
                .sadd(&Self::redis_user_refresh_key(&uid), new_hash, Some(ttl))
                .await;
            let _ = pool
                .sadd(&Self::redis_session_refresh_key(&sid), new_hash, Some(ttl))
                .await;
            return Ok((sid, uid));
        }
        Err("REFRESH_STORE_UNAVAILABLE".to_string())
    }

    pub async fn revoke_redis_refresh_token(&self, token_hash: &str) {
        if let Some(ref pool) = self.redis_pool {
            let key = Self::redis_refresh_key(token_hash);
            match pool.get(&key).await {
                Ok(Some(raw)) => {
                    let _ = pool.del(&key).await;
                    if let Ok(record) = serde_json::from_str::<StoredRefreshToken>(&raw) {
                        let sess_key = Self::redis_session_refresh_key(&record.session_id);
                        if let Ok(hashes) = pool.smembers(&sess_key).await {
                            for h in &hashes {
                                let _ = pool.del(&Self::redis_refresh_key(h)).await;
                            }
                        }
                        let _ = pool.del(&sess_key).await;
                        self.sessions
                            .revoke_session(&record.session_id, unix_now_secs())
                            .await;
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!("[auth] redis revoke refresh token failed: {}", err);
                }
            }
            return;
        }
        eprintln!("[auth] revoke_redis_refresh_token skipped: redis_pool not configured");
    }

    pub async fn logout(&self, session_id: &str) -> bool {
        self.sessions
            .revoke_session(session_id, unix_now_secs())
            .await
    }

    /// RBAC guard: `Admin` satisfies both `User` and `Admin`; `User` satisfies only `User`.
    pub fn require_role(principal: &AuthPrincipal, required: Role) -> Result<(), AuthError> {
        match (principal.role, required) {
            (Role::Admin, _) => Ok(()),
            (Role::User, Role::User) => Ok(()),
            (Role::User, Role::Admin) => Err(AuthError::Forbidden),
        }
    }
}

