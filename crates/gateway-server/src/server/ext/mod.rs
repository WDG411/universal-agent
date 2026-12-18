//! Modular HTTP route handlers wired to the domain repositories in `crate::modules::*`
//! and SSRF guard in `crate::infra::ssrf`.

mod announcements_settings;
mod knowledge_ext;
mod knowledge_voice;
mod profile_models;

use crate::http::{format_unix_iso, HttpResponse};
use crate::json::{json_opt_string, json_string, JsonValue};
use crate::modules::{console_pg, conversations_pg::PgStoreError, knowledge_pg};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SettingsTokenUpdate {
    Set(String),
    Clear,
    Keep,
}

/// Resolves `POST /api/knowledge/settings` token mutation intent:
/// - `clear_mineru_token: true` => `Clear`
/// - `mineru_token: "<non-blank>"` => `Set(trimmed)`
/// - `mineru_token: ""` (or whitespace string) => `Clear` (Web client clear convention)
/// - `{}` or `{"clear_mineru_token": false}` without `mineru_token` => `Keep` (never silently wipe)
pub(crate) fn resolve_settings_token_update(json: &JsonValue) -> SettingsTokenUpdate {
    if json.get_bool("clear_mineru_token") == Some(true) {
        return SettingsTokenUpdate::Clear;
    }
    match json.get("mineru_token") {
        Some(JsonValue::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                SettingsTokenUpdate::Clear
            } else {
                SettingsTokenUpdate::Set(trimmed.to_string())
            }
        }
        _ => SettingsTokenUpdate::Keep,
    }
}

pub(crate) fn hitl_decision_error_response(err: PgStoreError) -> HttpResponse {
    match err {
        PgStoreError::NotFound(m) => HttpResponse::error(404, "APPROVAL_NOT_FOUND", &m),
        PgStoreError::Forbidden(m) => HttpResponse::error(403, "FORBIDDEN", &m),
        PgStoreError::InvalidStateTransition { current, target } => HttpResponse::error(
            409,
            "APPROVAL_ALREADY_DECIDED",
            &format!("cannot transition approval from {} to {}", current, target),
        ),
        other => HttpResponse::error(400, "APPROVAL_ERROR", &other.to_string()),
    }
}

pub(super) fn parse_pg_uid(user_id: &str) -> Result<i64, HttpResponse> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id"))
}

pub(super) fn doc_dto_json(doc: &knowledge_pg::KnowledgeDocumentRecord) -> String {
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

pub(super) fn pg_announcement_dto_json(a: &console_pg::AnnouncementRecord) -> String {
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

pub(super) fn mail_account_dto_json(m: &console_pg::MailAccountRecord) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hitl_decision_error_response_maps_all_variants_to_exact_http_status_and_code() {
        let nf = hitl_decision_error_response(PgStoreError::NotFound("approval missing".to_string()));
        assert_eq!(nf.status, 404);
        assert!(nf.body.contains("APPROVAL_NOT_FOUND"));
        assert!(nf.body.contains("approval missing"));

        let fb = hitl_decision_error_response(PgStoreError::Forbidden("not owner".to_string()));
        assert_eq!(fb.status, 403);
        assert!(fb.body.contains("FORBIDDEN"));
        assert!(fb.body.contains("not owner"));

        let conflict = hitl_decision_error_response(PgStoreError::InvalidStateTransition {
            current: "approved".to_string(),
            target: "rejected".to_string(),
        });
        assert_eq!(conflict.status, 409);
        assert!(conflict.body.contains("APPROVAL_ALREADY_DECIDED"));
        assert!(conflict.body.contains("cannot transition approval from approved to rejected"));

        let bad = hitl_decision_error_response(PgStoreError::InvalidInput("empty id".to_string()));
        assert_eq!(bad.status, 400);
        assert!(bad.body.contains("APPROVAL_ERROR"));
        assert!(bad.body.contains("empty id"));

        let db = hitl_decision_error_response(PgStoreError::Db("connection reset".to_string()));
        assert_eq!(db.status, 400);
        assert!(db.body.contains("APPROVAL_ERROR"));
    }

    #[test]
    fn parse_pg_uid_accepts_trimmed_integers_and_rejects_invalid_inputs() {
        assert_eq!(parse_pg_uid("42").unwrap(), 42);
        assert_eq!(parse_pg_uid("  10086 \n").unwrap(), 10086);
        let err_empty = parse_pg_uid("   ").unwrap_err();
        assert_eq!(err_empty.status, 400);
        assert!(err_empty.body.contains("INVALID_USER_ID"));
        let err_alpha = parse_pg_uid("user_abc").unwrap_err();
        assert_eq!(err_alpha.status, 400);
        assert!(err_alpha.body.contains("INVALID_USER_ID"));
    }

    #[test]
    fn resolve_settings_token_update_preserves_token_on_empty_or_false_clear_payload() {
        use crate::json::parse_json;

        assert_eq!(
            resolve_settings_token_update(&parse_json("{}").unwrap()),
            SettingsTokenUpdate::Keep
        );
        assert_eq!(
            resolve_settings_token_update(&parse_json(r#"{"clear_mineru_token":false}"#).unwrap()),
            SettingsTokenUpdate::Keep
        );
        assert_eq!(
            resolve_settings_token_update(
                &parse_json(r#"{"mineru_token":null,"clear_mineru_token":false}"#).unwrap()
            ),
            SettingsTokenUpdate::Keep
        );
        assert_eq!(
            resolve_settings_token_update(&parse_json(r#"{"clear_mineru_token":true}"#).unwrap()),
            SettingsTokenUpdate::Clear
        );
        assert_eq!(
            resolve_settings_token_update(&parse_json(r#"{"mineru_token":"   "}"#).unwrap()),
            SettingsTokenUpdate::Clear
        );
        assert_eq!(
            resolve_settings_token_update(
                &parse_json(r#"{"mineru_token":"  sk-mineru-123  "}"#).unwrap()
            ),
            SettingsTokenUpdate::Set("sk-mineru-123".to_string())
        );
    }
}
