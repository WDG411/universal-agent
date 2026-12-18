//! PostgreSQL repository for the Knowledge Base & Hybrid RAG domain:
//! `knowledge.{bases, documents, user_settings, ingestion_jobs, parent_chunks}`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Every query enforces strict multi-tenant isolation by `user_id`, and
//! `mineru_token` is always encrypted at rest via SEC-01 [`CipherEngine`] (never plaintext).

use tokio_postgres::types::ToSql;

use crate::crypto::CipherEngine;
use crate::infra::pg_outbox::PgOutboxStore;
use crate::pg::PgClient;
mod types;
pub use types::{
    decrypt_mineru_token, encrypt_mineru_token, parse_pg_text_array, validate_kb_retrieval_config,
    IngestionJobRecord, KnowledgeBaseRecord, KnowledgeDocumentRecord, KnowledgeUserSettingsRecord,
    ParentChunkRecord,
};
use types::{
    row_to_base, row_to_document, row_to_ingestion_job, row_to_parent_chunk,
    row_to_user_settings, validate_json_object, validate_nonblank,
};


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
/// strictly scoped to `user_id`, optionally recording a transactional outbox event in the same `PgTx`.
/// Returns `true` if a base was deleted.
pub async fn delete_base_with_outbox(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    outbox_event: Option<(&str, &str, &str)>,
) -> Result<bool, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let mut conn = pg.acquire().await?;
    let tx = conn.begin().await?;
    tx.execute_params(
        "DELETE FROM knowledge.parent_chunks \
         WHERE doc_id IN (SELECT id FROM knowledge.documents WHERE kb_id::text = $1 AND user_id = $2)",
        &[&kb_id_clean, &user_id],
    )
    .await?;
    tx.execute_params(
        "DELETE FROM knowledge.ingestion_jobs \
         WHERE user_id = $1 AND doc_id IN (SELECT id FROM knowledge.documents WHERE kb_id::text = $2 AND user_id = $1)",
        &[&user_id, &kb_id_clean],
    )
    .await?;
    tx.execute_params(
        "DELETE FROM knowledge.documents WHERE kb_id::text = $1 AND user_id = $2",
        &[&kb_id_clean, &user_id],
    )
    .await?;
    let rows = tx
        .query_params(
            "DELETE FROM knowledge.bases WHERE id::text = $1 AND user_id = $2 RETURNING id::text AS id",
            &[&kb_id_clean, &user_id],
        )
        .await?;
    let deleted = !rows.is_empty();
    if deleted {
        if let Some((event_key, routing_key, payload_json)) = outbox_event {
            PgOutboxStore::enqueue_event_in_tx(&tx, event_key, routing_key, payload_json).await?;
        }
    }
    tx.commit().await?;
    Ok(deleted)
}

/// Delete a knowledge base and its logical child records (`parent_chunks`, `ingestion_jobs`, `documents`)
/// strictly scoped to `user_id`. Returns `true` if a base was deleted.
pub async fn delete_base(pg: &PgClient, user_id: i64, kb_id: &str) -> Result<bool, String> {
    delete_base_with_outbox(pg, user_id, kb_id, None).await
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
/// strictly scoped to `(kb_id, doc_id, user_id)`, optionally writing a cleanup outbox row in the
/// exact same PostgreSQL transaction. Returns `true` if deleted.
pub async fn delete_document_with_outbox(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    doc_id: &str,
    outbox_event: Option<(&str, &str, &str)>,
) -> Result<bool, String> {
    let kb_id_clean = validate_nonblank("kb_id", kb_id, 64)?;
    let doc_id_clean = validate_nonblank("doc_id", doc_id, 64)?;
    let mut conn = pg.acquire().await?;
    let tx = conn.begin().await?;
    tx.execute_params(
        "DELETE FROM knowledge.parent_chunks \
         WHERE doc_id::text = $1 AND EXISTS (SELECT 1 FROM knowledge.documents WHERE id::text = $1 AND kb_id::text = $2 AND user_id = $3)",
        &[&doc_id_clean, &kb_id_clean, &user_id],
    )
    .await?;
    tx.execute_params(
        "DELETE FROM knowledge.ingestion_jobs \
         WHERE doc_id::text = $1 AND user_id = $2",
        &[&doc_id_clean, &user_id],
    )
    .await?;
    let rows = tx
        .query_params(
            "DELETE FROM knowledge.documents \
             WHERE id::text = $1 AND kb_id::text = $2 AND user_id = $3 \
             RETURNING id::text AS id",
            &[&doc_id_clean, &kb_id_clean, &user_id],
        )
        .await?;
    let deleted = !rows.is_empty();
    if deleted {
        if let Some((event_key, routing_key, payload_json)) = outbox_event {
            PgOutboxStore::enqueue_event_in_tx(&tx, event_key, routing_key, payload_json).await?;
        }
    }
    tx.commit().await?;
    Ok(deleted)
}

/// Delete a document and its logical child records (`parent_chunks`, `ingestion_jobs`)
/// strictly scoped to `(kb_id, doc_id, user_id)`. Returns `true` if deleted.
pub async fn delete_document(
    pg: &PgClient,
    user_id: i64,
    kb_id: &str,
    doc_id: &str,
) -> Result<bool, String> {
    delete_document_with_outbox(pg, user_id, kb_id, doc_id, None).await
}

/// Atomically enqueue an asynchronous ingestion job, transition the owned document to `'processing'`,
/// and optionally write the `q.knowledge.ingest` outbox event inside the same `PgTx`.
pub async fn enqueue_ingestion_job_with_outbox(
    pg: &PgClient,
    user_id: i64,
    doc_id: &str,
    embedding_model: &str,
    chunking_json: &str,
    reuse_parent_chunks: bool,
    catalog_id: Option<&str>,
    outbox_event: Option<(&str, &str, &str)>,
) -> Result<IngestionJobRecord, String> {
    let doc_id_clean = validate_nonblank("doc_id", doc_id, 64)?;
    let emb_clean = validate_nonblank("embedding_model", embedding_model, 255)?;
    let chunking_clean = validate_json_object("chunking", chunking_json)?;
    let catalog_clean: Option<String> = catalog_id
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut conn = pg.acquire().await?;
    let tx = conn.begin().await?;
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
    let rows = tx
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
    let job = rows
        .first()
        .map(row_to_ingestion_job)
        .ok_or_else(|| format!("document not found or not owned by user: {}", doc_id_clean))?;
    tx.execute_params(
        "UPDATE knowledge.documents \
         SET status = 'processing', parent_chunks = 0, child_chunks = 0 \
         WHERE id::text = $1 AND user_id = $2",
        &[&doc_id_clean, &user_id],
    )
    .await?;
    if let Some((event_key, routing_key, payload_json)) = outbox_event {
        PgOutboxStore::enqueue_event_in_tx(&tx, event_key, routing_key, payload_json).await?;
    }
    tx.commit().await?;
    Ok(job)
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
    enqueue_ingestion_job_with_outbox(
        pg,
        user_id,
        doc_id,
        embedding_model,
        chunking_json,
        reuse_parent_chunks,
        catalog_id,
        None,
    )
    .await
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
mod tests;
