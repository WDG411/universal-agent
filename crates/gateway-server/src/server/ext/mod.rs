//! Modular HTTP route handlers wired to the domain repositories in `crate::modules::*`
//! and SSRF guard in `crate::infra::ssrf`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

mod announcements_settings;
mod knowledge_voice;
mod profile_models;

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::http::{format_unix_iso, HttpResponse};
use crate::json::{json_opt_string, json_string};
use crate::modules::{console_pg, knowledge_pg};

pub(super) fn parse_pg_uid(user_id: &str) -> Result<i64, HttpResponse> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id"))
}

pub(super) fn require_admin(principal: &AuthPrincipal) -> Result<(), HttpResponse> {
    if AuthService::require_role(principal, Role::Admin).is_err() {
        return Err(HttpResponse::error(403, "FORBIDDEN", "admin role required"));
    }
    Ok(())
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
