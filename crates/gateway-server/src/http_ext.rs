//! Modular HTTP route handlers wired to the domain repositories in `crate::modules::*`
//! and SSRF guard in `crate::infra::ssrf`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::console::ConsoleError;
use crate::conversations::ConversationError;
use crate::crypto::{parse_client_pubkey_header, unix_now_secs, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::infra::ssrf::normalize_provider_base_url;
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::{
    auth_pg::PgRefreshSessionStore,
    console_pg::{self, CreateMailAccountInput},
    conversations_pg::{HitlDecisionStatus, PgConversationExt, PgRunTrackingStore, PgStoreError},
    knowledge_pg,
    models_ext,
    updates_pg::{self, UpsertReleaseInput},
    voice_pg,
};

fn parse_pg_uid(user_id: &str) -> Result<i64, HttpResponse> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id"))
}

fn require_admin(principal: &AuthPrincipal) -> Result<(), HttpResponse> {
    if AuthService::require_role(principal, Role::Admin).is_err() {
        return Err(HttpResponse::error(403, "FORBIDDEN", "admin role required"));
    }
    Ok(())
}

impl GatewayApp {
    // ========================================================================
    // 01-Auth: Profile Update & Password Change
    // ========================================================================

    pub(crate) fn handle_update_profile(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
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
            match store.update_user_profile(&principal.user_id, display_name) {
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

    pub(crate) fn handle_change_password(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let old_password = json.get_str("old_password").unwrap_or("");
        let new_password = json.get_str("new_password").unwrap_or("");
        if new_password.len() < 8 {
            return HttpResponse::error(
                400,
                "WEAK_PASSWORD",
                "new_password must be at least 8 characters",
            );
        }
        if !old_password.is_empty() {
            if let Some(user) = self.auth.user_store().find_by_id(&principal.user_id) {
                if self.auth.login(&user.username, old_password).is_err() {
                    return HttpResponse::error(401, "INVALID_CREDENTIALS", "old password mismatch");
                }
            }
        }
        if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            match store.change_user_password_with_cipher(
                &principal.user_id,
                new_password,
                self.auth.cipher().as_ref(),
            ) {
                Ok(key_ver) => {
                    let _ = store.revoke_all_user_sessions(&principal.user_id);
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
                    );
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

    pub(crate) fn handle_test_model_connection(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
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
        if platform_id.is_empty() {
            return HttpResponse::error(400, "INVALID_REQUEST", "platform_id is required");
        }
        let platforms = match self.model_catalog.list_platforms(&principal.user_id) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let platform = match platforms.into_iter().find(|p| p.id == platform_id) {
            Some(p) => p,
            None => return HttpResponse::error(404, "PLATFORM_NOT_FOUND", "platform not found"),
        };
        let base_url = match normalize_provider_base_url(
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
        let api_key = match self.model_catalog.decrypt_platform_key(&platform) {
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
        let allow_local = platform.provider.eq_ignore_ascii_case("ollama");
        match models_ext::test_platform_connection_with_options(
            &base_url,
            api_key.as_deref(),
            upstream_name,
            allow_local,
        ) {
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

    pub(crate) fn handle_patch_conversation(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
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
                match PgConversationExt::rename_thread(pg, uid, conv_id, title) {
                    Ok(_) => {
                        if let Ok(c) = self.conversations.get_conversation_for_user(
                            conv_id,
                            &principal.user_id,
                            principal.role == Role::Admin,
                        ) {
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
            match PgConversationExt::set_pinned_preserving_updated_at(pg, uid, conv_id, pinned) {
                Ok(_) => {
                    if let Ok(c) = self.conversations.get_conversation_for_user(
                        conv_id,
                        &principal.user_id,
                        principal.role == Role::Admin,
                    ) {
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
        {
            Ok(c) => HttpResponse::json(200, Self::conversation_dto_json(&c)),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    pub(crate) fn handle_approval_decision(
        &self,
        req: &HttpRequest,
        approval_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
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
            match store.decide_hitl_request(uid, approval_id, decision, comment) {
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

    // ========================================================================
    // 05-Knowledge: Bases, Documents & Encrypted MinerU Settings
    // ========================================================================

    fn doc_dto_json(doc: &knowledge_pg::KnowledgeDocumentRecord) -> String {
        format!(
            r#"{{"id":{},"kb_id":{},"title":{},"file_name":{},"mime_type":{},"size_bytes":{},"page_count":0,"chunk_count":{},"status":{},"created_at":{}}}"#,
            json_string(&doc.id),
            json_string(&doc.kb_id),
            json_string(&doc.file_name),
            json_string(&doc.file_name),
            json_string(&doc.file_type),
            doc.size_bytes,
            doc.child_chunks.max(doc.parent_chunks),
            json_string(&doc.status),
            json_string(&format_unix_iso(doc.created_at)),
        )
    }

    pub(crate) fn handle_delete_knowledge_base(
        &self,
        req: &HttpRequest,
        kb_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::delete_base(pg, uid, kb_id) {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "knowledge base not found"),
                Err(e) => HttpResponse::error(400, "KB_DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "knowledge base not found")
        }
    }

    pub(crate) fn handle_list_knowledge_documents(
        &self,
        req: &HttpRequest,
        kb_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::list_documents(pg, uid, kb_id) {
                Ok(docs) => {
                    let rows: Vec<String> = docs.iter().map(Self::doc_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(200, "[]".to_string())
        }
    }

    pub(crate) fn handle_delete_knowledge_document(
        &self,
        req: &HttpRequest,
        kb_id: &str,
        doc_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::delete_document(pg, uid, kb_id, doc_id) {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
                Err(e) => HttpResponse::error(400, "DOC_DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "document not found")
        }
    }

    pub(crate) fn handle_get_knowledge_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_opt = match parse_client_pubkey_header(req.header("x-client-pubkey")) {
            Ok(pk) => pk,
            Err(e) => return HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &e.to_string()),
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::get_user_settings(pg, uid) {
                Ok(settings) => {
                    let sealed = if let (Some(ref pk), Ok(Some(plain))) = (
                        pubkey_opt.as_ref(),
                        knowledge_pg::decrypt_mineru_token(self.auth.cipher().as_ref(), &settings),
                    ) {
                        wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain)
                            .ok()
                            .flatten()
                    } else {
                        None
                    };
                    let updated_iso = if settings.updated_at > 0 {
                        Some(format_unix_iso(settings.updated_at))
                    } else {
                        None
                    };
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"has_mineru_token":{},"mineru_token":{},"updated_at":{}}}"#,
                            settings.has_mineru_token,
                            json_opt_string(sealed.as_deref()),
                            json_opt_string(updated_iso.as_deref()),
                        ),
                    )
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(
                200,
                r#"{"has_mineru_token":false,"mineru_token":null,"updated_at":null}"#.to_string(),
            )
        }
    }

    pub(crate) fn handle_update_knowledge_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let raw_token = json.get_str("mineru_token");
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::upsert_user_settings(
                pg,
                self.auth.cipher().as_ref(),
                uid,
                raw_token,
            ) {
                Ok(settings) => {
                    let updated_iso = if settings.updated_at > 0 {
                        Some(format_unix_iso(settings.updated_at))
                    } else {
                        None
                    };
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"has_mineru_token":{},"mineru_token":null,"updated_at":{}}}"#,
                            settings.has_mineru_token,
                            json_opt_string(updated_iso.as_deref()),
                        ),
                    )
                }
                Err(e) => HttpResponse::error(400, "SETTINGS_UPDATE_FAILED", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"has_mineru_token":{},"mineru_token":null,"updated_at":null}}"#,
                    raw_token.map(|s| !s.trim().is_empty()).unwrap_or(false)
                ),
            )
        }
    }

    // ========================================================================
    // 06-Voice: ZERO Fake Voices & Real LiveKit HS256 JWT
    // ========================================================================

    pub(crate) fn handle_list_voices_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match voice_pg::list_voice_profiles(pg, uid) {
                Ok(profiles) => {
                    let rows: Vec<String> = profiles
                        .iter()
                        .map(|v| {
                            format!(
                                r#"{{"id":{},"name":{},"model_id":{},"upstream_voice_id":{},"status":{},"language":"zh-CN","is_free":true,"is_cloned":true,"sample_rate":24000}}"#,
                                json_string(&v.id),
                                json_string(&v.name),
                                json_string(&v.model_id),
                                json_string(&v.upstream_voice_id),
                                json_string(&v.status),
                            )
                        })
                        .collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            // ZERO hardcoded fake voices
            HttpResponse::json(200, "[]".to_string())
        }
    }

    pub(crate) fn handle_android_voice_config_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let enabled_models = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .unwrap_or_default();
        let mut asr_rows: Vec<String> = Vec::new();
        asr_rows.push(
            r#"{"id":"local:sensevoice-small","label":"SenseVoiceSmall","is_free":true}"#
                .to_string(),
        );
        for m in enabled_models.iter().filter(|m| m.kind == "asr") {
            asr_rows.push(format!(
                r#"{{"id":{},"label":{},"is_free":false}}"#,
                json_string(&m.id),
                json_string(&m.display_name),
            ));
        }
        let mut system_voice_rows: Vec<String> = Vec::new();
        if let Some(base) = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let health_url = format!("{}/health", base.trim_end_matches('/'));
            if let Ok(out) = std::process::Command::new("curl")
                .args(["-sS", "--max-time", "2", &health_url])
                .output()
            {
                if out.status.success() {
                    if let Ok(val) = parse_json(&String::from_utf8_lossy(&out.stdout)) {
                        if let Some(crate::json::JsonValue::Array(speakers)) = val.get("speakers") {
                            for item in speakers {
                                if let Some(spk) = item.as_str() {
                                    let label = match spk {
                                        "my_voice" => "专属音色 · 自然对话（CosyVoice2 GPU）",
                                        "my_voice_calm" => "专属音色 · 舒缓讲述（CosyVoice2 GPU）",
                                        other => other,
                                    };
                                    system_voice_rows.push(format!(
                                        r#"{{"id":{},"label":{},"is_free":true}}"#,
                                        json_string(&format!("local:cosyvoice2:{}", spk)),
                                        json_string(label),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-CN-XiaoxiaoNeural","label":"晓晓","is_free":true}"#
                .to_string(),
        );
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-CN-YunxiNeural","label":"云希","is_free":true}"#
                .to_string(),
        );
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-HK-HiuMaanNeural","label":"晓曼（粤语）","is_free":true}"#
                .to_string(),
        );
        let system_voices_json = system_voice_rows.join(",");
        let tts_rows: Vec<String> = enabled_models
            .iter()
            .filter(|m| m.kind == "tts")
            .map(|m| {
                format!(
                    r#"{{"id":{},"label":{},"is_free":false}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                )
            })
            .collect();

        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match voice_pg::list_voice_profiles(pg, uid) {
                Ok(profiles) => {
                    let default_voice = profiles
                        .iter()
                        .find(|v| v.status == "ready")
                        .or_else(|| profiles.first())
                        .map(|v| v.id.as_str());
                    let rows: Vec<String> = profiles
                        .iter()
                        .map(|v| {
                            let is_local = v.model_id.starts_with("local:");
                            format!(
                                r#"{{"id":{},"model_id":{},"name":{},"status":{},"is_local":{},"language":"zh-CN","sample_rate":24000}}"#,
                                json_string(&v.id),
                                json_string(&v.model_id),
                                json_string(&v.name),
                                json_string(&v.status),
                                is_local,
                            )
                        })
                        .collect();
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"default_voice":{},"asr_models":[{}],"tts_models":[{}],"system_voices":[{}],"voices":[{}]}}"#,
                            json_opt_string(default_voice),
                            asr_rows.join(","),
                            tts_rows.join(","),
                            system_voices_json,
                            rows.join(","),
                        ),
                    )
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"default_voice":null,"asr_models":[{}],"tts_models":[{}],"system_voices":[{}],"voices":[]}}"#,
                    asr_rows.join(","),
                    tts_rows.join(","),
                    system_voices_json,
                ),
            )
        }
    }

    pub(crate) fn handle_create_voice_session_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("system_model_id"))
            .unwrap_or("")
            .trim();
        let conv_id = json
            .get_str("conversation_id")
            .or_else(|| json.get_str("thread_id"))
            .unwrap_or("default")
            .trim();
        let speed = match json.get("speed") {
            Some(crate::json::JsonValue::Number(n)) if n.is_finite() && *n > 0.25 && *n <= 3.0 => *n,
            _ => 1.0,
        };
        let asr_mode = json.get_str("asr_mode").unwrap_or("").trim();
        let user_jwt = req
            .header("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .unwrap_or("")
            .trim()
            .to_string();

        let now = unix_now_secs();
        let session_id = format!("vs_{}_{}", principal.user_id, now);
        let room_name = format!("room_{}_{}", conv_id, now);
        let livekit_url = std::env::var("LIVEKIT_PUBLIC_URL")
            .unwrap_or_else(|_| "wss://agent.wdg.ccwu.cc/livekit".to_string());
        let api_key = std::env::var("LIVEKIT_API_KEY").unwrap_or_default();
        let api_secret = std::env::var("LIVEKIT_API_SECRET").unwrap_or_default();

        if api_key.trim().is_empty() || api_secret.trim().is_empty() {
            return HttpResponse::error(
                503,
                "VOICE_NOT_CONFIGURED",
                "LIVEKIT_API_KEY / LIVEKIT_API_SECRET not configured on server",
            );
        }

        let identity = format!("user_{}", principal.user_id);
        let token = match voice_pg::mint_livekit_jwt(&api_key, &api_secret, &room_name, &identity, 3600)
        {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
        };

        // Dispatch pure-Rust voice-media agent into the LiveKit room
        if let Ok(agent_token) =
            voice_pg::mint_livekit_jwt(&api_key, &api_secret, &room_name, "agent_voice", 3600)
        {
            let internal_lk_raw = std::env::var("LIVEKIT_URL")
                .unwrap_or_else(|_| "ws://127.0.0.1:7880".to_string());
            let internal_lk_url = if let Some(rest) = internal_lk_raw.strip_prefix("http://") {
                format!("ws://{}", rest)
            } else if let Some(rest) = internal_lk_raw.strip_prefix("https://") {
                format!("wss://{}", rest)
            } else {
                internal_lk_raw
            };
            let media_bind = std::env::var("VOICE_MEDIA_GRPC_ADDR")
                .or_else(|_| std::env::var("VOICE_MEDIA_BIND"))
                .unwrap_or_else(|_| "127.0.0.1:18201".to_string());
            let media_host = media_bind
                .trim()
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .trim_end_matches('/')
                .to_string();
            let app_secret = std::env::var("APP_SECRET_KEY").unwrap_or_default();
            let join_payload = format!(
                r#"{{"session_id":{},"room_name":{},"livekit_url":{},"agent_token":{},"user_jwt":{},"conversation_id":{},"voice_id":{},"speed":{},"asr_mode":{}}}"#,
                json_string(&session_id),
                json_string(&room_name),
                json_string(&internal_lk_url),
                json_string(&agent_token),
                json_string(&user_jwt),
                json_string(conv_id),
                json_string(voice_id),
                speed,
                json_string(asr_mode),
            );
            if let Err(err) = dispatch_voice_media_join(&media_host, &app_secret, &join_payload) {
                eprintln!(
                    "[gateway] failed to dispatch voice-media join for room={}: {}",
                    room_name, err
                );
            }
        }

        HttpResponse::json(
            200,
            format!(
                r#"{{"session_id":{},"livekit_url":{},"token":{},"room_name":{},"voice_id":{},"output_sample_rate":24000}}"#,
                json_string(&session_id),
                json_string(&livekit_url),
                json_string(&token),
                json_string(&room_name),
                json_string(voice_id),
            ),
        )
    }

    // ========================================================================
    // 07-Console: Published-Only Public Announcements, Admin CRUD, Settings, Mail Pool
    // ========================================================================

    fn pg_announcement_dto_json(a: &console_pg::AnnouncementRecord) -> String {
        format!(
            r#"{{"id":{},"title":{},"content":{},"body":{},"level":{},"published":{},"pinned":false,"created_at":{},"updated_at":{}}}"#,
            json_string(&a.id),
            json_string(&a.title),
            json_string(&a.content),
            json_string(&a.content),
            json_string(&a.level),
            a.published,
            json_string(&format_unix_iso(a.created_at)),
            json_string(&format_unix_iso(a.updated_at)),
        )
    }

    pub(crate) fn handle_list_public_announcements(&self) -> HttpResponse {
        if let Some(ref pg) = self.pg {
            match console_pg::list_published_announcements(pg) {
                Ok(list) => {
                    let rows: Vec<String> = list.iter().map(Self::pg_announcement_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            let anns: Vec<String> = self
                .console
                .list_announcements(true)
                .iter()
                .map(Self::announcement_dto_json)
                .collect();
            HttpResponse::json(200, format!("[{}]", anns.join(",")))
        }
    }

    pub(crate) fn handle_admin_list_announcements(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::list_all_announcements(pg) {
                Ok(list) => {
                    let rows: Vec<String> = list.iter().map(Self::pg_announcement_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            let anns: Vec<String> = self
                .console
                .list_announcements(false)
                .iter()
                .map(Self::announcement_dto_json)
                .collect();
            HttpResponse::json(200, format!("[{}]", anns.join(",")))
        }
    }

    pub(crate) fn handle_admin_create_announcement_pg(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let title = json.get_str("title").unwrap_or("");
        let body = json
            .get_str("content")
            .or_else(|| json.get_str("body"))
            .unwrap_or("");
        let level_raw = json.get_str("level").unwrap_or("info");
        let level = if level_raw == "maintenance" {
            "important"
        } else {
            level_raw
        };
        let published = json
            .get_bool("published")
            .or_else(|| json.get_bool("pinned"))
            .unwrap_or(false);

        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            match console_pg::create_announcement(pg, title, body, level, published, actor_uid) {
                Ok(a) => HttpResponse::json(201, Self::pg_announcement_dto_json(&a)),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e),
            }
        } else {
            match self
                .console
                .admin_create_announcement(&principal, title, body, published)
            {
                Ok(a) => HttpResponse::json(201, Self::announcement_dto_json(&a)),
                Err(ConsoleError::Forbidden) => {
                    HttpResponse::error(403, "FORBIDDEN", "admin role required")
                }
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e.to_string()),
            }
        }
    }

    pub(crate) fn handle_admin_update_announcement_pg(
        &self,
        req: &HttpRequest,
        ann_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let published = json.get_bool("published");
        if let Some(ref pg) = self.pg {
            let existing = match console_pg::list_all_announcements(pg) {
                Ok(list) => list.into_iter().find(|a| a.id == ann_id),
                Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
            };
            let existing = match existing {
                Some(a) => a,
                None => return HttpResponse::error(404, "NOT_FOUND", "announcement not found"),
            };
            let title = json.get_str("title").unwrap_or(&existing.title);
            let content = json
                .get_str("content")
                .or_else(|| json.get_str("body"))
                .unwrap_or(&existing.content);
            let level = match json.get_str("level") {
                Some("maintenance") => "important",
                Some(l) => l,
                None => existing.level.as_str(),
            };
            let next_published = published.unwrap_or(existing.published);
            match console_pg::update_announcement(
                pg,
                ann_id,
                title,
                content,
                level,
                next_published,
            ) {
                Ok(a) => HttpResponse::json(200, Self::pg_announcement_dto_json(&a)),
                Err(e) if e.contains("not found") => HttpResponse::error(404, "NOT_FOUND", &e),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e),
            }
        } else {
            match self.console.admin_set_announcement_active(
                &principal,
                ann_id,
                published.unwrap_or(true),
            ) {
                Ok(a) => HttpResponse::json(200, Self::announcement_dto_json(&a)),
                Err(ConsoleError::Forbidden) => {
                    HttpResponse::error(403, "FORBIDDEN", "admin role required")
                }
                Err(ConsoleError::NotFound(m)) => HttpResponse::error(404, "NOT_FOUND", &m),
                Err(e) => HttpResponse::error(400, "INVALID_ANNOUNCEMENT", &e.to_string()),
            }
        }
    }

    pub(crate) fn handle_admin_delete_announcement_pg(
        &self,
        req: &HttpRequest,
        ann_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::delete_announcement(pg, ann_id) {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "announcement not found"),
                Err(e) => HttpResponse::error(400, "DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "announcement not found")
        }
    }

    pub(crate) fn handle_admin_get_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            let enabled = console_pg::is_registration_enabled(pg).unwrap_or(true);
            let updated_iso = console_pg::get_setting(pg, "registration_enabled")
                .ok()
                .flatten()
                .filter(|s| s.updated_at > 0)
                .map(|s| format_unix_iso(s.updated_at));
            HttpResponse::json(
                200,
                format!(
                    r#"{{"registration_enabled":{},"updated_at":{}}}"#,
                    enabled,
                    json_opt_string(updated_iso.as_deref()),
                ),
            )
        } else {
            HttpResponse::json(
                200,
                r#"{"registration_enabled":true,"updated_at":null}"#.to_string(),
            )
        }
    }

    pub(crate) fn handle_admin_patch_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let enabled = match json.get_bool("registration_enabled") {
            Some(v) => v,
            None => {
                return HttpResponse::error(
                    400,
                    "INVALID_SETTINGS",
                    "registration_enabled boolean is required",
                );
            }
        };
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            let val_json = if enabled { "true" } else { "false" };
            match console_pg::upsert_setting(pg, "registration_enabled", val_json, actor_uid) {
                Ok(rec) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"registration_enabled":{},"updated_at":{}}}"#,
                        enabled,
                        json_string(&format_unix_iso(rec.updated_at)),
                    ),
                ),
                Err(e) => HttpResponse::error(400, "SETTINGS_UPDATE_FAILED", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"registration_enabled":{},"updated_at":null}}"#,
                    enabled
                ),
            )
        }
    }

    fn mail_account_dto_json(m: &console_pg::MailAccountRecord) -> String {
        let last_used = m.last_used_at.map(format_unix_iso);
        format!(
            r#"{{"id":{},"name":{},"smtp_host":{},"smtp_port":{},"use_tls":{},"username":{},"from_email":{},"from_name":{},"enabled":{},"priority":{},"last_used_at":{},"last_error":{},"created_at":{}}}"#,
            json_string(&m.id),
            json_string(&m.name),
            json_string(&m.smtp_host),
            m.smtp_port,
            m.use_tls,
            json_string(&m.username),
            json_string(&m.from_email),
            json_string(&m.from_name),
            m.enabled,
            m.priority,
            json_opt_string(last_used.as_deref()),
            json_opt_string(m.last_error.as_deref()),
            json_string(&format_unix_iso(m.created_at)),
        )
    }

    pub(crate) fn handle_admin_create_mail_account(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let input = CreateMailAccountInput {
            name: json.get_str("name").unwrap_or("").to_string(),
            smtp_host: json.get_str("smtp_host").unwrap_or("").to_string(),
            smtp_port: json.get_u64("smtp_port").unwrap_or(465) as i32,
            use_tls: json.get_bool("use_tls").unwrap_or(true),
            username: json.get_str("username").unwrap_or("").to_string(),
            raw_password: json.get_str("password").unwrap_or("").to_string(),
            from_email: json.get_str("from_email").unwrap_or("").to_string(),
            from_name: json.get_str("from_name").unwrap_or("Universal Agent").to_string(),
            enabled: json.get_bool("enabled").unwrap_or(true),
            priority: json.get_u64("priority").unwrap_or(100) as i32,
        };
        if let Some(ref pg) = self.pg {
            match console_pg::create_mail_account(pg, self.auth.cipher().as_ref(), &input) {
                Ok(rec) => HttpResponse::json(201, Self::mail_account_dto_json(&rec)),
                Err(e) => HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", &e),
            }
        } else {
            HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required for mail accounts")
        }
    }

    pub(crate) fn handle_admin_delete_mail_account(
        &self,
        req: &HttpRequest,
        acc_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::delete_mail_account(pg, acc_id) {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
                Err(e) => HttpResponse::error(400, "DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "mail account not found")
        }
    }

    // ========================================================================
    // 08-App-Updates: HMAC-SHA256 / Secret + GitHub/Gitee Allowlist + PG Persistence
    // ========================================================================

    pub(crate) fn handle_android_webhook_real(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };

        let webhook_secret = self
            .config
            .android_webhook_secret
            .as_deref()
            .unwrap_or("");
        let sig_hdr = req.header("x-webhook-signature-256");
        let ts_hdr = req.header("x-webhook-timestamp");
        if let (Some(sig), Some(ts)) = (sig_hdr, ts_hdr) {
            if let Err(e) = updates_pg::verify_webhook_signature(
                webhook_secret,
                ts,
                sig,
                req.body.as_bytes(),
                unix_now_secs(),
            ) {
                return HttpResponse::error(401, "INVALID_WEBHOOK_SECRET", &e);
            }
        } else {
            let provided = req.header("x-webhook-secret").unwrap_or("");
            if webhook_secret.is_empty()
                || !crate::crypto::constant_time_eq(
                    webhook_secret.as_bytes(),
                    provided.as_bytes(),
                )
            {
                return HttpResponse::error(
                    401,
                    "INVALID_WEBHOOK_SECRET",
                    "unauthorized webhook secret",
                );
            }
        }

        let version = json.get_str("version").unwrap_or("");
        let version_code = json.get_u64("version_code").unwrap_or(0);
        let download_url = json.get_str("download_url").unwrap_or("");
        let sha256 = json.get_str("sha256").unwrap_or("");
        let release_notes = json.get_str("release_notes").unwrap_or("");
        let mandatory = json.get_bool("mandatory").unwrap_or(false);

        if let Err(e) = updates_pg::validate_release_download_url(download_url) {
            return HttpResponse::error(400, "UNTRUSTED_DOWNLOAD_URL", &e);
        }

        if let Some(ref pg) = self.pg {
            let input = UpsertReleaseInput {
                platform: "android".to_string(),
                version: version.to_string(),
                version_code: version_code as i32,
                download_url: download_url.to_string(),
                sha256: sha256.to_string(),
                release_notes: release_notes.to_string(),
                mandatory,
            };
            match updates_pg::upsert_release(pg, &input) {
                Ok(rel) => {
                    let payload = format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"mandatory":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_opt_string(rel.sha256.as_deref()),
                        rel.mandatory,
                    );
                    let _ = self.streams.publish(
                        crate::streams::EventStreamHub::STREAM_SYSTEM_UPDATES,
                        crate::streams::EventKind::AndroidRelease,
                        payload.clone(),
                    );
                    HttpResponse::json(201, payload)
                }
                Err(e) => HttpResponse::error(400, "WEBHOOK_ERROR", &e),
            }
        } else {
            // Fallback to in-memory UpdateService for offline tests
            match self.updates.ingest_android_webhook(
                Some(webhook_secret),
                version,
                version_code,
                download_url,
                sha256,
                release_notes,
            ) {
                Ok(rel) => HttpResponse::json(
                    201,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"mandatory":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_string(&rel.sha256),
                        mandatory,
                    ),
                ),
                Err(e) => HttpResponse::error(400, "WEBHOOK_ERROR", &e.to_string()),
            }
        }
    }

    pub(crate) fn handle_android_latest_real(&self, req: &HttpRequest) -> HttpResponse {
        let current_vc = req
            .path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&')
                    .find_map(|kv| kv.strip_prefix("current_version_code="))
            })
            .and_then(|v| v.parse::<i32>().ok());

        if let Some(ref pg) = self.pg {
            if let Some(vc) = current_vc {
                return match updates_pg::check_update(pg, "android", vc) {
                    Ok(res) => match res.latest {
                        Some(rel) => HttpResponse::json(
                            200,
                            format!(
                                r#"{{"update_available":{},"force_update":{},"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"mandatory":{},"published_at":{}}}"#,
                                res.update_available,
                                res.force_update,
                                json_string(&rel.version),
                                rel.version_code,
                                json_string(&rel.download_url),
                                json_opt_string(rel.sha256.as_deref()),
                                json_string(&rel.release_notes),
                                rel.mandatory,
                                rel.published_at,
                            ),
                        ),
                        None => HttpResponse::error(
                            404,
                            "NO_RELEASE",
                            "no android release published yet",
                        ),
                    },
                    Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
                };
            }
            match updates_pg::get_latest_release(pg, "android") {
                Ok(Some(rel)) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"mandatory":{},"published_at":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_opt_string(rel.sha256.as_deref()),
                        json_string(&rel.release_notes),
                        rel.mandatory,
                        rel.published_at,
                    ),
                ),
                Ok(None) => {
                    HttpResponse::error(404, "NO_RELEASE", "no android release published yet")
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            match self.updates.latest_release() {
                Some(rel) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"release_notes":{},"published_at":{}}}"#,
                        json_string(&rel.version),
                        rel.version_code,
                        json_string(&rel.download_url),
                        json_string(&rel.sha256),
                        json_string(&rel.release_notes),
                        rel.published_at,
                    ),
                ),
                None => HttpResponse::error(404, "NO_RELEASE", "no android release published yet"),
            }
        }
    }
}

fn dispatch_voice_media_join(host: &str, secret: &str, body: &str) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;

    let addr = host
        .to_socket_addrs()
        .map_err(|e| format!("resolve {} failed: {}", host, e))?
        .next()
        .ok_or_else(|| format!("no address resolved for {}", host))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("connect {} failed: {}", host, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let req_bytes = format!(
        "POST /v1/sessions/join HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nX-Internal-Secret: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        host,
        secret,
        body.len(),
        body,
    );
    stream
        .write_all(req_bytes.as_bytes())
        .map_err(|e| format!("write failed: {}", e))?;
    let _ = stream.flush();

    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp);
    let head = String::from_utf8_lossy(&resp);
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 202 ") {
        return Err(format!("voice-media returned: {}", status_line));
    }
    Ok(())
}
