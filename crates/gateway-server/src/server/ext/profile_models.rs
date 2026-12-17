//! Profile, password change, model connection probe, conversation patch, and HITL approval handlers.

use super::parse_pg_uid;
use crate::auth::{AuthError, Role};
use crate::conversations::ConversationError;
use crate::crypto::unix_now_secs;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::infra::ssrf::normalize_provider_base_url;
use crate::json::{json_string, parse_json};
use crate::modules::{
    auth_pg::PgRefreshSessionStore,
    conversations_pg::{HitlDecisionStatus, PgConversationExt, PgRunTrackingStore, PgStoreError},
    models_ext,
};

impl GatewayApp {
    // ========================================================================
    // 01-Auth: Profile Update & Password Change
    // ========================================================================

    pub(crate) async fn handle_update_profile(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let display_name = json
            .get_str("display_name")
            .or_else(|| json.get_str("username"))
            .unwrap_or("")
            .trim();
        if display_name.is_empty() {
            return HttpResponse::error(400, "INVALID_PROFILE", "display_name cannot be empty");
        }
        if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            match store.update_user_profile(&principal.user_id, display_name).await {
                Ok(updated) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"id":{},"username":{},"display_name":{},"email":{}}}"#,
                        crate::http::json_user_id(&updated.user_id),
                        json_string(&updated.username),
                        json_string(&updated.username),
                        json_string(&updated.email),
                    ),
                ),
                Err(e) => HttpResponse::error(400, "PROFILE_UPDATE_FAILED", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"id":{},"username":{},"display_name":{}}}"#,
                    json_string(&principal.user_id),
                    json_string(display_name),
                    json_string(display_name),
                ),
            )
        }
    }

    pub(crate) async fn handle_change_password(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let old_password = json.get_str("old_password").unwrap_or("");
        let new_password = json.get_str("new_password").unwrap_or("");
        if old_password.is_empty() {
            return HttpResponse::error(
                400,
                "OLD_PASSWORD_REQUIRED",
                "old_password is required",
            );
        }
        if new_password.len() < 8 {
            return HttpResponse::error(
                400,
                "WEAK_PASSWORD",
                "new_password must be at least 8 characters",
            );
        }
        match self.auth.verify_user_password(&principal.user_id, old_password).await {
            Ok(()) => {}
            Err(AuthError::UserDisabled) => {
                return HttpResponse::error(401, "ACCOUNT_DISABLED", "user account is disabled");
            }
            Err(_) => {
                return HttpResponse::error(401, "INVALID_CREDENTIALS", "old password mismatch");
            }
        }
        if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            match store.change_user_password_with_cipher(
                &principal.user_id,
                new_password,
                self.auth.cipher().as_ref(),
            ).await {
                Ok(key_ver) => {
                    let _ = store.revoke_all_user_sessions(&principal.user_id).await;
                    self.auth.revoke_all_user_sessions(&principal.user_id).await;
                    HttpResponse::json(
                        200,
                        format!(r#"{{"changed":true,"password_key_version":{}}}"#, key_ver),
                    )
                }
                Err(e) => HttpResponse::error(400, "PASSWORD_CHANGE_FAILED", &e),
            }
        } else {
            let ver = self.auth.cipher().active_key_version();
            match self
                .auth
                .cipher()
                .encrypt_reversible(ver, new_password.as_bytes())
            {
                Ok(enc) => {
                    let _ = self.auth.user_store().update_password(
                        &principal.user_id,
                        enc,
                        ver,
                        unix_now_secs(),
                    ).await;
                    self.auth.revoke_all_user_sessions(&principal.user_id).await;
                    HttpResponse::json(
                        200,
                        format!(r#"{{"changed":true,"password_key_version":{}}}"#, ver),
                    )
                }
                Err(e) => HttpResponse::error(500, "CRYPTO_ERROR", &e.to_string()),
            }
        }
    }

    // ========================================================================
    // 02-Models: Connection Probe (`POST /api/models/test-connection`)
    // ========================================================================

    pub(crate) async fn handle_test_model_connection(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let platform_id = json.get_str("platform_id").unwrap_or("").trim();
        let upstream_name = json
            .get_str("upstream_name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let (base_url, api_key, allow_local) = if !platform_id.is_empty() {
            let platforms = match self.model_catalog.list_platforms(&principal.user_id).await {
                Ok(v) => v,
                Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
            };
            let platform = match platforms.into_iter().find(|p| p.id == platform_id) {
                Some(p) => p,
                None => return HttpResponse::error(404, "PLATFORM_NOT_FOUND", "platform not found"),
            };
            let resolved_url = match normalize_provider_base_url(
                &platform.provider,
                platform.base_url.as_deref(),
            ) {
                Ok(u) => u,
                Err(e) => {
                    return HttpResponse::json(
                        200,
                        format!(
                            r#"{{"ok":false,"message":{},"error_code":"INVALID_BASE_URL"}}"#,
                            json_string(&e),
                        ),
                    );
                }
            };
            let resolved_key = match self.model_catalog.decrypt_platform_key(&platform) {
                Ok(k) => k,
                Err(e) => {
                    return HttpResponse::json(
                        200,
                        format!(
                            r#"{{"ok":false,"message":{},"error_code":"KEY_DECRYPT_FAILED"}}"#,
                            json_string(&e),
                        ),
                    );
                }
            };
            (
                resolved_url,
                resolved_key,
                platform.provider.eq_ignore_ascii_case("ollama"),
            )
        } else {
            let raw_provider = json.get_str("provider").unwrap_or("custom").trim();
            let raw_base = json
                .get_str("base_url")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if raw_base.is_none() && raw_provider.eq_ignore_ascii_case("custom") {
                return HttpResponse::error(
                    400,
                    "INVALID_REQUEST",
                    "platform_id or base_url is required",
                );
            }
            let resolved_url = match normalize_provider_base_url(raw_provider, raw_base) {
                Ok(u) => u,
                Err(e) => {
                    return HttpResponse::json(
                        200,
                        format!(
                            r#"{{"ok":false,"message":{},"error_code":"INVALID_BASE_URL"}}"#,
                            json_string(&e),
                        ),
                    );
                }
            };
            let resolved_key = json
                .get_str("api_key")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            (
                resolved_url,
                resolved_key,
                raw_provider.eq_ignore_ascii_case("ollama"),
            )
        };
        match models_ext::test_platform_connection_with_options(
            &base_url,
            api_key.as_deref(),
            upstream_name,
            allow_local,
        ).await {
            Ok(probe) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":{},"latency_ms":{},"upstream_status":{},"message":{}}}"#,
                    probe.ok,
                    probe.latency_ms,
                    probe.upstream_status,
                    json_string(&probe.message),
                ),
            ),
            Err(e) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":false,"message":{},"error_code":"CONNECTION_FAILED"}}"#,
                    json_string(&e),
                ),
            ),
        }
    }

    // ========================================================================
    // 03-Conversations & 04-Runs: Rename, Pin (preserving updated_at), HITL
    // ========================================================================

    pub(crate) async fn handle_patch_conversation(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };

        // Rename if `title` is provided
        if let Some(raw_title) = json.get_str("title") {
            let title = raw_title.trim();
            if title.is_empty() {
                return HttpResponse::error(400, "INVALID_TITLE", "title cannot be empty");
            }
            if let Some(ref pg) = self.pg {
                let uid = match parse_pg_uid(&principal.user_id) {
                    Ok(u) => u,
                    Err(resp) => return resp,
                };
                match PgConversationExt::rename_thread(pg, uid, conv_id, title).await {
                    Ok(_) => {
                        if let Ok(c) = self.conversations.get_conversation_for_user(
                            conv_id,
                            &principal.user_id,
                            principal.role == Role::Admin,
                        ).await {
                            return HttpResponse::json(200, Self::conversation_dto_json(&c));
                        }
                        return HttpResponse::json(
                            200,
                            format!(
                                r#"{{"id":{},"title":{}}}"#,
                                json_string(conv_id),
                                json_string(title),
                            ),
                        );
                    }
                    Err(PgStoreError::NotFound(m)) => {
                        return HttpResponse::error(404, "NOT_FOUND", &m);
                    }
                    Err(e) => return HttpResponse::error(400, "RENAME_FAILED", &e.to_string()),
                }
            }
            return match self
                .conversations
                .rename_conversation(conv_id, &principal.user_id, title)
                .await
            {
                Ok(c) => HttpResponse::json(200, Self::conversation_dto_json(&c)),
                Err(ConversationError::Forbidden) => {
                    HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
                }
                Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
            };
        }

        // Pin / unpin preserving `updated_at`
        let pinned = json.get_bool("pinned").unwrap_or(true);
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match PgConversationExt::set_pinned_preserving_updated_at(pg, uid, conv_id, pinned).await {
                Ok(_) => {
                    if let Ok(c) = self.conversations.get_conversation_for_user(
                        conv_id,
                        &principal.user_id,
                        principal.role == Role::Admin,
                    ).await {
                        return HttpResponse::json(200, Self::conversation_dto_json(&c));
                    }
                    return HttpResponse::json(
                        200,
                        format!(r#"{{"id":{},"pinned":{}}}"#, json_string(conv_id), pinned),
                    );
                }
                Err(PgStoreError::NotFound(m)) => {
                    return HttpResponse::error(404, "NOT_FOUND", &m);
                }
                Err(e) => return HttpResponse::error(400, "PIN_FAILED", &e.to_string()),
            }
        }
        match self
            .conversations
            .pin_conversation(conv_id, &principal.user_id, pinned, None)
            .await
        {
            Ok(c) => HttpResponse::json(200, Self::conversation_dto_json(&c)),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    pub(crate) async fn handle_approval_decision(
        &self,
        req: &HttpRequest,
        approval_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let decision_str = json.get_str("decision").unwrap_or("");
        let decision = match HitlDecisionStatus::parse(decision_str) {
            Some(d) => d,
            None => {
                return HttpResponse::error(
                    400,
                    "INVALID_DECISION",
                    "decision must be approved, rejected, or expired",
                );
            }
        };
        let comment = json.get_str("comment");
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            let store = PgRunTrackingStore::new(pg.clone());
            match store.decide_hitl_request(uid, approval_id, decision, comment).await {
                Ok(rec) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"ok":true,"id":{},"status":{}}}"#,
                        json_string(&rec.id),
                        json_string(rec.status.as_str()),
                    ),
                ),
                Err(PgStoreError::NotFound(m)) => {
                    HttpResponse::error(404, "APPROVAL_NOT_FOUND", &m)
                }
                Err(PgStoreError::Forbidden(m)) => HttpResponse::error(403, "FORBIDDEN", &m),
                Err(PgStoreError::InvalidStateTransition { current, target }) => {
                    HttpResponse::error(
                        409,
                        "APPROVAL_ALREADY_DECIDED",
                        &format!("cannot transition approval from {} to {}", current, target),
                    )
                }
                Err(e) => HttpResponse::error(400, "APPROVAL_ERROR", &e.to_string()),
            }
        } else {
            HttpResponse::error(
                404,
                "APPROVAL_NOT_FOUND",
                "approval request not found (no active HITL record)",
            )
        }
    }
}
