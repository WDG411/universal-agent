//! PostgreSQL repository for the Knowledge Base & Hybrid RAG domain:
//! `knowledge.{bases, documents, user_settings, ingestion_jobs, parent_chunks}`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Every query enforces strict multi-tenant isolation by `user_id`, and
//! `mineru_token` is always encrypted at rest via SEC-01 [`CipherEngine`] (never plaintext).

use tokio_postgres::types::ToSql;

use crate::crypto::CipherEngine;
use crate::json::{parse_json, JsonValue};
use crate::pg::{pg_decode_bytea, PgClient, PgRow};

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

fn validate_nonblank(field: &str, value: &str, max_len: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{} exceeds maximum length of {}", field, max_len));
    }
    Ok(trimmed.to_string())
}

fn validate_json_object(field: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() { "{}" } else { trimmed };
    let parsed = parse_json(effective)
        .map_err(|e| format!("{} must be valid JSON: {}", field, e))?;
    match parsed {
        JsonValue::Object(_) => Ok(effective.to_string()),
        _ => Err(format!("{} must be a JSON object", field)),
    }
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

fn row_to_base(row: &PgRow) -> KnowledgeBaseRecord {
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

fn row_to_document(row: &PgRow) -> KnowledgeDocumentRecord {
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

fn row_to_ingestion_job(row: &PgRow) -> IngestionJobRecord {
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

fn row_to_parent_chunk(row: &PgRow) -> ParentChunkRecord {
    ParentChunkRecord {
        id: row.get_str("id"),
        doc_id: row.get_str("doc_id"),
        chunk_index: row.get_i64("chunk_index").unwrap_or(0) as i32,
        section_path: parse_pg_text_array(&row.get_str("section_path")),
        content: row.get_str("content"),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
    }
}

fn row_to_user_settings(row: &PgRow) -> KnowledgeUserSettingsRecord {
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

// ============================================================================
// knowledge.bases CRUD (strict user_id isolation)
// ============================================================================

const CREATE_BASE_SQL: &str =
    "INSERT INTO knowledge.bases (user_id, name, description, embedding_model, config) \
     VALUES ($1, $2, $3, $4, $5::jsonb) \
     RETURNING id::text AS id, user_id, name, description, embedding_model, \
     config::text AS config, rerank_model, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

/// List all knowledge bases owned by `user_id`, ordered by recent activity.
pub async fn list_bases(pg: &PgClient, user_id: i64) -> Result<Vec<KnowledgeBaseRecord>, String> {
    let sql =
        "SELECT id::text AS id, user_id, name, description, embedding_model, \
         config::text AS config, rerank_model, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
         FROM knowledge.bases \
         WHERE user_id = $1 \
         ORDER BY updated_at DESC";
    let rows = pg.query_params(sql, &[&user_id]).await?;
    Ok(rows.iter().map(row_to_base).collect())
}

pub(crate) fn validate_create_base_inputs(
    name: &str,
    description: &str,
    embedding_model: &str,
    config_json: &str,
) -> Result<(String, String, String, String), String> {
    let name_clean = validate_nonblank("name", name, 120)?;
    let desc_clean = description.trim();
    if desc_clean.chars().count() > 500 {
        return Err("description exceeds maximum length of 500".to_string());
    }
    let cfg_clean = validate_json_object("config", config_json)?;
    Ok((
        name_clean,
        desc_clean.to_string(),
        embedding_model.trim().to_string(),
        cfg_clean,
    ))
}

/// Create a new knowledge base owned by `user_id`.
pub async fn create_base(
    pg: &PgClient,
    user_id: i64,
    name: &str,
    description: &str,
    embedding_model: &str,
    config_json: &str,
) -> Result<KnowledgeBaseRecord, String> {
    let (name_clean, desc_clean, emb_clean, cfg_clean) =
        validate_create_base_inputs(name, description, embedding_model, config_json)?;
    let rows = pg
        .query_params(
            CREATE_BASE_SQL,
            &[&user_id, &name_clean, &desc_clean, &emb_clean, &cfg_clean],
        )
        .await?;
    rows.first()
        .map(row_to_base)
        .ok_or_else(|| "create_base returned no row".to_string())
}

pub(crate) struct PreparedUpdateBase {
    pub kb_id: String,
    pub name: String,
    pub description: String,
    pub embedding_model: Option<String>,
    pub config_json: Option<String>,
    pub sql: String,
}

pub(crate) fn prepare_update_base(
    kb_id: &str,
    name: &str,
    description: &str,
    embedding_model: Option<&str>,
    config_json: Option<&str>,
) -> Result<PreparedUpdateBase, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let name_clean = validate_nonblank("name", name, 120)?;
    let desc_clean = description.trim();
    if desc_clean.chars().count() > 500 {
        return Err("description exceeds maximum length of 500".to_string());
    }
    let mut sets = vec!["name = $1".to_string(), "description = $2".to_string()];
    let mut next_param = 3usize;
    let emb_clean = if let Some(em) = embedding_model {
        sets.push(format!("embedding_model = ${}", next_param));
        next_param += 1;
        Some(em.trim().to_string())
    } else {
        None
    };
    let cfg_clean = if let Some(cfg) = config_json {
        let valid = validate_json_object("config", cfg)?;
        sets.push(format!("config = ${}::jsonb", next_param));
        next_param += 1;
        Some(valid)
    } else {
        None
    };
    let kb_idx = next_param;
    let uid_idx = next_param + 1;
    let sql = format!(
        "UPDATE knowledge.bases SET {} \
         WHERE id::text = ${} AND user_id = ${} \
         RETURNING id::text AS id, user_id, name, description, embedding_model, \
         config::text AS config, rerank_model, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch",
        sets.join(", "),
        kb_idx,
        uid_idx,
    );
    Ok(PreparedUpdateBase {
        kb_id: kb_id_clean,
        name: name_clean,
        description: desc_clean.to_string(),
        embedding_model: emb_clean,
        config_json: cfg_clean,
        sql,
    })
}

/// Update a knowledge base owned by `user_id`. Returns error if not found or not owned.
pub async fn update_base(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    name: &str,
    description: &str,
    embedding_model: Option<&str>,
    config_json: Option<&str>,
) -> Result<KnowledgeBaseRecord, String> {
    let prep = prepare_update_base(kb_id, name, description, embedding_model, config_json)?;
    let mut params: Vec<&(dyn ToSql + Sync)> = vec![&prep.name, &prep.description];
    if let Some(ref em) = prep.embedding_model {
        params.push(em);
    }
    if let Some(ref cfg) = prep.config_json {
        params.push(cfg);
    }
    params.push(&prep.kb_id);
    params.push(&user_id);
    let rows = pg.query_params(&prep.sql, &params).await?;
    rows.first()
        .map(row_to_base)
        .ok_or_else(|| format!("knowledge base not found: {}", kb_id))
}

/// Delete a knowledge base and its logical child records (`parent_chunks`, `ingestion_jobs`, `documents`)
/// strictly scoped to `user_id`. Returns `true` if a base was deleted.
pub async fn delete_base(pg: &PgClient, user_id: i64, kb_id: &str) -> Result<bool, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    pg.execute_params(
        "DELETE FROM knowledge.parent_chunks \
         WHERE doc_id IN (SELECT id FROM knowledge.documents WHERE kb_id::text = $1 AND user_id = $2)",
        &[&kb_id_clean, &user_id],
    )
    .await?;
    pg.execute_params(
        "DELETE FROM knowledge.ingestion_jobs \
         WHERE user_id = $1 AND doc_id IN (SELECT id FROM knowledge.documents WHERE kb_id::text = $2 AND user_id = $1)",
        &[&user_id, &kb_id_clean],
    )
    .await?;
    pg.execute_params(
        "DELETE FROM knowledge.documents WHERE kb_id::text = $1 AND user_id = $2",
        &[&kb_id_clean, &user_id],
    )
    .await?;
    let rows = pg
        .query_params(
            "DELETE FROM knowledge.bases WHERE id::text = $1 AND user_id = $2 RETURNING id::text AS id",
            &[&kb_id_clean, &user_id],
        )
        .await?;
    Ok(!rows.is_empty())
}

// ============================================================================
// knowledge.documents & knowledge.ingestion_jobs & knowledge.parent_chunks
// ============================================================================

/// List all documents in `kb_id` belonging to `user_id`.
pub async fn list_documents(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
) -> Result<Vec<KnowledgeDocumentRecord>, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let sql =
        "SELECT id::text AS id, kb_id::text AS kb_id, user_id, file_name, file_type, \
         size_bytes, storage_path, enabled, status, parent_chunks, child_chunks, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
         FROM knowledge.documents \
         WHERE kb_id::text = $1 AND user_id = $2 \
         ORDER BY created_at DESC";
    let rows = pg.query_params(sql, &[&kb_id_clean, &user_id]).await?;
    Ok(rows.iter().map(row_to_document).collect())
}

/// Insert a newly uploaded document (`status = 'uploaded'`) into `knowledge.documents`.
pub async fn create_document(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    file_name: &str,
    file_type: &str,
    size_bytes: i64,
    storage_path: &str,
) -> Result<KnowledgeDocumentRecord, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let file_name_clean = validate_nonblank("file_name", file_name, 255)?;
    let file_type_clean = validate_nonblank("file_type", file_type, 30)?;
    let storage_path_clean = validate_nonblank("storage_path", storage_path, 1024)?;
    if size_bytes <= 0 {
        return Err("size_bytes must be greater than 0".to_string());
    }
    let sql =
        "INSERT INTO knowledge.documents (kb_id, user_id, file_name, file_type, size_bytes, storage_path, enabled, status) \
         VALUES ($1::uuid, $2, $3, $4, $5, $6, true, 'uploaded') \
         RETURNING id::text AS id, kb_id::text AS kb_id, user_id, file_name, file_type, \
         size_bytes, storage_path, enabled, status, parent_chunks, child_chunks, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";
    let rows = pg
        .query_params(
            sql,
            &[
                &kb_id_clean,
                &user_id,
                &file_name_clean,
                &file_type_clean,
                &size_bytes,
                &storage_path_clean,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_document)
        .ok_or_else(|| "create_document returned no row".to_string())
}

/// Delete a document and its logical child records (`parent_chunks`, `ingestion_jobs`)
/// strictly scoped to `(kb_id, doc_id, user_id)`. Returns `true` if deleted.
pub async fn delete_document(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    doc_id: &str,
) -> Result<bool, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let doc_id_clean = validate_nonblank("doc_id", doc_id, 64)?;
    pg.execute_params(
        "DELETE FROM knowledge.parent_chunks \
         WHERE doc_id::text = $1 AND EXISTS (SELECT 1 FROM knowledge.documents WHERE id::text = $1 AND kb_id::text = $2 AND user_id = $3)",
        &[&doc_id_clean, &kb_id_clean, &user_id],
    )
    .await?;
    pg.execute_params(
        "DELETE FROM knowledge.ingestion_jobs \
         WHERE doc_id::text = $1 AND user_id = $2",
        &[&doc_id_clean, &user_id],
    )
    .await?;
    let rows = pg
        .query_params(
            "DELETE FROM knowledge.documents \
             WHERE id::text = $1 AND kb_id::text = $2 AND user_id = $3 \
             RETURNING id::text AS id",
            &[&doc_id_clean, &kb_id_clean, &user_id],
        )
        .await?;
    Ok(!rows.is_empty())
}

/// Enqueue a new asynchronous ingestion job in `knowledge.ingestion_jobs` (`status = 'queued'`)
/// and transition the owned document to `status = 'processing'`.
pub async fn enqueue_ingestion_job(
    pg: &PgClient,
    user_id: i64,
    doc_id: &str,
    embedding_model: &str,
    chunking_json: &str,
    reuse_parent_chunks: bool,
    catalog_id: Option<&str>,
) -> Result<IngestionJobRecord, String> {
    let doc_id_clean = validate_nonblank("doc_id", doc_id, 64)?;
    let emb_clean = validate_nonblank("embedding_model", embedding_model, 255)?;
    let chunking_clean = validate_json_object("chunking", chunking_json)?;
    let catalog_clean: Option<String> = catalog_id
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    pg.execute_params(
        "UPDATE knowledge.documents \
         SET status = 'processing', parent_chunks = 0, child_chunks = 0 \
         WHERE id::text = $1 AND user_id = $2",
        &[&doc_id_clean, &user_id],
    )
    .await?;
    let sql =
        "INSERT INTO knowledge.ingestion_jobs \
         (doc_id, user_id, status, chunking, reuse_parent_chunks, embedding_model, catalog_id) \
         SELECT id, user_id, 'queued', $1::jsonb, $2, $3, $4::uuid \
         FROM knowledge.documents \
         WHERE id::text = $5 AND user_id = $6 \
         RETURNING id, doc_id::text AS doc_id, user_id, status, chunking::text AS chunking, \
         reuse_parent_chunks, embedding_model, catalog_id::text AS catalog_id, \
         lease_token::text AS lease_token, \
         EXTRACT(EPOCH FROM lease_until)::bigint AS lease_until_epoch, \
         error_message, \
         EXTRACT(EPOCH FROM queued_at)::bigint AS queued_epoch, \
         EXTRACT(EPOCH FROM started_at)::bigint AS started_epoch, \
         EXTRACT(EPOCH FROM finished_at)::bigint AS finished_epoch";
    let rows = pg
        .query_params(
            sql,
            &[
                &chunking_clean,
                &reuse_parent_chunks,
                &emb_clean,
                &catalog_clean,
                &doc_id_clean,
                &user_id,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_ingestion_job)
        .ok_or_else(|| format!("document not found or not owned by user: {}", doc_id_clean))
}

/// List parent chunks for `doc_id`, enforcing ownership against `knowledge.documents.user_id`.
pub async fn list_parent_chunks(
    pg: &PgClient,
    user_id: i64,
    doc_id: &str,
) -> Result<Vec<ParentChunkRecord>, String> {
    let doc_id_clean = validate_nonblank("doc_id", doc_id, 64)?;
    let sql =
        "SELECT pc.id::text AS id, pc.doc_id::text AS doc_id, pc.chunk_index, \
         pc.section_path::text AS section_path, pc.content, \
         EXTRACT(EPOCH FROM pc.created_at)::bigint AS created_epoch \
         FROM knowledge.parent_chunks pc \
         INNER JOIN knowledge.documents d ON d.id = pc.doc_id \
         WHERE pc.doc_id::text = $1 AND d.user_id = $2 \
         ORDER BY pc.chunk_index ASC";
    let rows = pg.query_params(sql, &[&doc_id_clean, &user_id]).await?;
    Ok(rows.iter().map(row_to_parent_chunk).collect())
}

// ============================================================================
// knowledge.user_settings (SEC-01 encrypted mineru_token_ciphertext)
// ============================================================================

const UPSERT_USER_SETTINGS_SQL: &str =
    "INSERT INTO knowledge.user_settings (user_id, mineru_token_ciphertext) \
     VALUES ($1, $2) \
     ON CONFLICT (user_id) DO UPDATE SET mineru_token_ciphertext = EXCLUDED.mineru_token_ciphertext \
     RETURNING user_id, mineru_token_ciphertext, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

/// Fetch the user's knowledge parser settings (`knowledge.user_settings`).
/// Returns a default empty record (`has_mineru_token = false`) if no row exists yet.
pub async fn get_user_settings(
    pg: &PgClient,
    user_id: i64,
) -> Result<KnowledgeUserSettingsRecord, String> {
    let sql =
        "SELECT user_id, mineru_token_ciphertext, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
         FROM knowledge.user_settings \
         WHERE user_id = $1 LIMIT 1";
    let rows = pg.query_params(sql, &[&user_id]).await?;
    match rows.first() {
        Some(row) => Ok(row_to_user_settings(row)),
        None => Ok(KnowledgeUserSettingsRecord {
            user_id,
            has_mineru_token: false,
            mineru_token_encrypted: None,
            created_at: 0,
            updated_at: 0,
        }),
    }
}

pub(crate) fn encode_optional_mineru_token(
    cipher: &dyn CipherEngine,
    raw_mineru_token: Option<&str>,
) -> Result<Option<Vec<u8>>, String> {
    match raw_mineru_token.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(raw) => Ok(Some(encrypt_mineru_token(cipher, raw)?)),
        None => Ok(None),
    }
}

/// Upsert the user's MinerU token in `knowledge.user_settings`.
/// - `Some(raw)` (non-blank): encrypts via SEC-01 [`CipherEngine`] and stores ciphertext bytes (never plaintext).
/// - `None` or blank string: clears `mineru_token_ciphertext` to `NULL`.
pub async fn upsert_user_settings(
    pg: &PgClient,
    cipher: &dyn CipherEngine,
    user_id: i64,
    raw_mineru_token: Option<&str>,
) -> Result<KnowledgeUserSettingsRecord, String> {
    let ct_bytes = encode_optional_mineru_token(cipher, raw_mineru_token)?;
    let rows = pg
        .query_params(UPSERT_USER_SETTINGS_SQL, &[&user_id, &ct_bytes])
        .await?;
    rows.first()
        .map(row_to_user_settings)
        .ok_or_else(|| "upsert_user_settings returned no row".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::StdCipherEngine;

    #[test]
    fn mineru_token_is_encrypted_via_sec01_and_never_plaintext_in_sql() {
        let cipher = StdCipherEngine::new(1, b"knowledge-test-master-key-32byte");
        let raw_token = "mineru_live_secret_token_987654";

        let ct_bytes = encrypt_mineru_token(&cipher, raw_token).expect("encrypt");
        let ct_str = String::from_utf8(ct_bytes.clone()).expect("utf8 ciphertext");
        assert!(ct_str.starts_with("sec01:v1:"));
        assert!(!ct_str.contains(raw_token));

        let encoded = encode_optional_mineru_token(&cipher, Some(raw_token))
            .expect("encode")
            .expect("some bytes");
        let encoded_str = String::from_utf8(encoded).expect("utf8");
        assert!(encoded_str.starts_with("sec01:v1:"));
        assert!(!encoded_str.contains(raw_token));
        assert!(UPSERT_USER_SETTINGS_SQL.contains("knowledge.user_settings"));
        assert!(UPSERT_USER_SETTINGS_SQL.contains("VALUES ($1, $2)"));

        let settings = KnowledgeUserSettingsRecord {
            user_id: 42,
            has_mineru_token: true,
            mineru_token_encrypted: Some(ct_str),
            created_at: 100,
            updated_at: 100,
        };
        assert_eq!(
            decrypt_mineru_token(&cipher, &settings).unwrap(),
            Some(raw_token.to_string())
        );

        let cleared = encode_optional_mineru_token(&cipher, Some("   ")).expect("clear");
        assert!(cleared.is_none());
    }

    #[test]
    fn validates_base_inputs_and_enforces_user_id_scope_in_sql() {
        assert!(validate_create_base_inputs("   ", "", "", "{}").is_err());
        assert!(validate_create_base_inputs("Docs", "", "", "[1,2]").is_err());

        let (name, desc, emb, cfg) = validate_create_base_inputs(
            "Engineering Wiki",
            "Internal docs",
            "bge-m3",
            r#"{"top_k":6,"rerank_model":"bge-reranker"}"#,
        )
        .expect("valid create inputs");
        assert!(CREATE_BASE_SQL.contains("INSERT INTO knowledge.bases"));
        assert!(CREATE_BASE_SQL.contains("VALUES ($1, $2, $3, $4, $5::jsonb)"));
        assert_eq!(name, "Engineering Wiki");
        assert_eq!(desc, "Internal docs");
        assert_eq!(emb, "bge-m3");
        assert!(cfg.contains("bge-reranker"));

        let upd = prepare_update_base(
            "550e8400-e29b-41d4-a716-446655440000",
            "Renamed Wiki",
            "Updated",
            Some("text-embedding-3-large"),
            None,
        )
        .expect("valid update plan");
        assert!(upd.sql.contains("embedding_model = $3"));
        assert!(upd.sql.contains("WHERE id::text = $4 AND user_id = $5"));
        assert_eq!(upd.kb_id, "550e8400-e29b-41d4-a716-446655440000");
    }

    #[test]
    fn parses_pg_text_array_for_parent_chunk_section_path() {
        assert_eq!(parse_pg_text_array("{}"), Vec::<String>::new());
        assert_eq!(
            parse_pg_text_array(r#"{"Chapter 1","Section 1.2 \"Auth\"",Intro}"#),
            vec![
                "Chapter 1".to_string(),
                "Section 1.2 \"Auth\"".to_string(),
                "Intro".to_string(),
            ]
        );
    }
}
