//! Domain record types, input validators, SEC-01 MinerU token crypto, and PG row mappers for knowledge.

//! PostgreSQL repository for the Knowledge Base & Hybrid RAG domain:
//! `knowledge.{bases, documents, user_settings, ingestion_jobs, parent_chunks}`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Every query enforces strict multi-tenant isolation by `user_id`, and
//! `mineru_token` is always encrypted at rest via SEC-01 [`CipherEngine`] (never plaintext).

use crate::crypto::CipherEngine;
use crate::json::{parse_json, JsonValue};
use crate::pg::{pg_decode_bytea, PgRow};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeBaseRecord {
    pub id: String,
    pub user_id: i64,
    pub name: String,
    pub description: String,
    pub embedding_model: String,
    pub config_json: String,
    pub rerank_model: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeDocumentRecord {
    pub id: String,
    pub kb_id: String,
    pub user_id: i64,
    pub file_name: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub storage_path: String,
    pub enabled: bool,
    pub status: String,
    pub parent_chunks: i32,
    pub child_chunks: i32,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestionJobRecord {
    pub id: i64,
    pub doc_id: String,
    pub user_id: i64,
    pub status: String,
    pub chunking_json: String,
    pub reuse_parent_chunks: bool,
    pub embedding_model: String,
    pub catalog_id: Option<String>,
    pub lease_token: Option<String>,
    pub lease_until: Option<u64>,
    pub error_message: Option<String>,
    pub queued_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentChunkRecord {
    pub id: String,
    pub doc_id: String,
    pub chunk_index: i32,
    pub section_path: Vec<String>,
    pub content: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeUserSettingsRecord {
    pub user_id: i64,
    pub has_mineru_token: bool,
    /// SEC-01 encrypted ciphertext string (`sec01:v<N>:...`), never plaintext.
    pub mineru_token_encrypted: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

// ============================================================================
// Validation & SEC-01 Helpers
// ============================================================================

pub(super) fn validate_nonblank(field: &str, value: &str, max_len: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{} exceeds maximum length of {}", field, max_len));
    }
    Ok(trimmed.to_string())
}

pub(super) fn validate_json_object(field: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() { "{}" } else { trimmed };
    let parsed = parse_json(effective)
        .map_err(|e| format!("{} must be valid JSON: {}", field, e))?;
    match parsed {
        JsonValue::Object(_) => Ok(effective.to_string()),
        _ => Err(format!("{} must be a JSON object", field)),
    }
}

/// Validates knowledge-base chunking and retrieval configuration invariants:
/// - `chunk_strategy` in `{"parent_child_markdown", "recursive_character"}`
/// - `child_chunk_size` in `128..=2000`
/// - `child_chunk_overlap` in `0..=500` and strictly `< child_chunk_size`
/// - `top_k` in `1..=20`
/// - `query_strategy` in `{"single", "multi_query"}`
pub fn validate_kb_retrieval_config(cfg: &JsonValue) -> Result<(), String> {
    let Some(_) = cfg.as_object() else {
        return Err("config must be a JSON object".to_string());
    };
    if let Some(raw_strategy) = cfg.get("chunk_strategy") {
        let Some(s) = raw_strategy.as_str() else {
            return Err("chunk_strategy must be a string".to_string());
        };
        if !matches!(s, "parent_child_markdown" | "recursive_character") {
            return Err(format!("unsupported chunk_strategy: {}", s));
        }
    }
    let effective_size = if let Some(raw_size) = cfg.get("child_chunk_size") {
        let Some(sz) = raw_size.as_u64() else {
            return Err("child_chunk_size must be a positive integer".to_string());
        };
        if !(128..=2000).contains(&sz) {
            return Err("child_chunk_size must be between 128 and 2000".to_string());
        }
        sz
    } else {
        500
    };
    if let Some(raw_overlap) = cfg.get("child_chunk_overlap") {
        let Some(ov) = raw_overlap.as_u64() else {
            return Err("child_chunk_overlap must be a non-negative integer".to_string());
        };
        if ov > 500 {
            return Err("child_chunk_overlap must be between 0 and 500".to_string());
        }
        if ov >= effective_size {
            return Err("child_chunk_overlap must be less than child_chunk_size".to_string());
        }
    }
    if let Some(raw_top_k) = cfg.get("top_k") {
        let Some(k) = raw_top_k.as_u64() else {
            return Err("top_k must be an integer between 1 and 20".to_string());
        };
        if !(1..=20).contains(&k) {
            return Err("top_k must be between 1 and 20".to_string());
        }
    }
    if let Some(raw_qs) = cfg.get("query_strategy") {
        let Some(qs) = raw_qs.as_str() else {
            return Err("query_strategy must be a string".to_string());
        };
        if !matches!(qs, "single" | "multi_query") {
            return Err(format!("unsupported query_strategy: {}", qs));
        }
    }
    Ok(())
}

/// Encrypt a raw MinerU token with SEC-01 `CipherEngine` into raw UTF-8 ciphertext bytes
/// suitable for `knowledge.user_settings.mineru_token_ciphertext` (`bytea`).
pub fn encrypt_mineru_token(
    cipher: &dyn CipherEngine,
    raw_token: &str,
) -> Result<Vec<u8>, String> {
    let trimmed = raw_token.trim();
    if trimmed.is_empty() {
        return Err("mineru_token cannot be empty".to_string());
    }
    let ver = cipher.active_key_version();
    let encrypted = cipher
        .encrypt_reversible(ver, trimmed.as_bytes())
        .map_err(|e| format!("encrypt mineru_token failed: {}", e))?;
    Ok(encrypted.into_bytes())
}

/// Decrypt a SEC-01 encrypted MinerU token stored in [`KnowledgeUserSettingsRecord`].
pub fn decrypt_mineru_token(
    cipher: &dyn CipherEngine,
    settings: &KnowledgeUserSettingsRecord,
) -> Result<Option<String>, String> {
    match settings.mineru_token_encrypted.as_deref() {
        Some(ct) if !ct.is_empty() => {
            let (_, plain_bytes) = cipher
                .decrypt_reversible(ct)
                .map_err(|e| format!("decrypt mineru_token failed: {}", e))?;
            let plain = String::from_utf8(plain_bytes)
                .map_err(|_| "mineru_token plaintext is not valid utf-8".to_string())?;
            Ok(Some(plain))
        }
        _ => Ok(None),
    }
}

/// Parse PostgreSQL `text[]` wire representation (e.g. `{"Chapter 1","Section 1.2"}` or `{}`).
pub fn parse_pg_text_array(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Vec::new();
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    if inner.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if in_quotes {
            match ch {
                '\\' => escaped = true,
                '"' => in_quotes = false,
                _ => cur.push(ch),
            }
        } else {
            match ch {
                '"' => in_quotes = true,
                ',' => {
                    out.push(cur.clone());
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
    }
    out.push(cur);
    out
}

pub(super) fn row_to_base(row: &PgRow) -> KnowledgeBaseRecord {
    KnowledgeBaseRecord {
        id: row.get_str("id"),
        user_id: row.get_i64("user_id").unwrap_or(0),
        name: row.get_str("name"),
        description: row.get_str("description"),
        embedding_model: row.get_str("embedding_model"),
        config_json: row.get("config").unwrap_or("{}").to_string(),
        rerank_model: row
            .get("rerank_model")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_document(row: &PgRow) -> KnowledgeDocumentRecord {
    KnowledgeDocumentRecord {
        id: row.get_str("id"),
        kb_id: row.get_str("kb_id"),
        user_id: row.get_i64("user_id").unwrap_or(0),
        file_name: row.get_str("file_name"),
        file_type: row.get_str("file_type"),
        size_bytes: row.get_i64("size_bytes").unwrap_or(0),
        storage_path: row.get_str("storage_path"),
        enabled: row.get_bool("enabled"),
        status: row.get_str("status"),
        parent_chunks: row.get_i64("parent_chunks").unwrap_or(0) as i32,
        child_chunks: row.get_i64("child_chunks").unwrap_or(0) as i32,
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_ingestion_job(row: &PgRow) -> IngestionJobRecord {
    IngestionJobRecord {
        id: row.get_i64("id").unwrap_or(0),
        doc_id: row.get_str("doc_id"),
        user_id: row.get_i64("user_id").unwrap_or(0),
        status: row.get_str("status"),
        chunking_json: row.get("chunking").unwrap_or("{}").to_string(),
        reuse_parent_chunks: row.get_bool("reuse_parent_chunks"),
        embedding_model: row.get_str("embedding_model"),
        catalog_id: row
            .get("catalog_id")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        lease_token: row
            .get("lease_token")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        lease_until: row.get_u64("lease_until_epoch"),
        error_message: row
            .get("error_message")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        queued_at: row.get_u64("queued_epoch").unwrap_or(0),
        started_at: row.get_u64("started_epoch"),
        finished_at: row.get_u64("finished_epoch"),
    }
}

pub(super) fn row_to_parent_chunk(row: &PgRow) -> ParentChunkRecord {
    ParentChunkRecord {
        id: row.get_str("id"),
        doc_id: row.get_str("doc_id"),
        chunk_index: row.get_i64("chunk_index").unwrap_or(0) as i32,
        section_path: parse_pg_text_array(&row.get_str("section_path")),
        content: row.get_str("content"),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
    }
}

pub(super) fn row_to_user_settings(row: &PgRow) -> KnowledgeUserSettingsRecord {
    let enc_opt = row
        .get("mineru_token_ciphertext")
        .and_then(pg_decode_bytea)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|s| !s.is_empty());
    KnowledgeUserSettingsRecord {
        user_id: row.get_i64("user_id").unwrap_or(0),
        has_mineru_token: enc_opt.is_some(),
        mineru_token_encrypted: enc_opt,
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}
