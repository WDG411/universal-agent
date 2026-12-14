//! Knowledge base and document ingestion/retrieval HTTP handlers.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::{parse_pg_uid, serialize_json_value};
use crate::json::{json_string, parse_json, JsonValue};
use crate::modules::knowledge_pg;
use crate::pg::{pg_quote, PgClient};

fn build_kb_config_json(kb: &knowledge_pg::KnowledgeBaseRecord) -> String {
    let parsed = parse_json(&kb.config_json).unwrap_or(JsonValue::Null);
    let embedding_model = parsed
        .get_str("embedding_model")
        .filter(|s| !s.is_empty())
        .unwrap_or(&kb.embedding_model);
    let chunk_strategy = parsed
        .get_str("chunk_strategy")
        .unwrap_or("parent_child_markdown");
    let child_chunk_size = parsed.get_u64("child_chunk_size").unwrap_or(500);
    let child_chunk_overlap = parsed.get_u64("child_chunk_overlap").unwrap_or(80);
    let hybrid_bm25 = parsed.get_bool("hybrid_bm25").unwrap_or(true);
    let rerank_enabled = parsed
        .get_bool("rerank_enabled")
        .unwrap_or(kb.rerank_model.is_some());
    let rerank_model = parsed
        .get_str("rerank_model")
        .or_else(|| kb.rerank_model.as_deref())
        .unwrap_or("");
    let top_k = parsed.get_u64("top_k").unwrap_or(5);
    let query_strategy = parsed.get_str("query_strategy").unwrap_or("single");
    format!(
        r#"{{"embedding_model":{},"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{},"hybrid_bm25":{},"rerank_enabled":{},"rerank_model":{},"top_k":{},"query_strategy":{}}}"#,
        json_string(embedding_model),
        json_string(chunk_strategy),
        child_chunk_size,
        child_chunk_overlap,
        hybrid_bm25,
        rerank_enabled,
        json_string(rerank_model),
        top_k,
        json_string(query_strategy),
    )
}

pub(crate) fn aligned_doc_dto_json(doc: &knowledge_pg::KnowledgeDocumentRecord) -> String {
    let uploaded = format_unix_iso(doc.created_at);
    format!(
        r#"{{"id":{},"doc_id":{},"kb_id":{},"name":{},"title":{},"file_name":{},"file_type":{},"mime_type":{},"size_bytes":{},"parent_chunks":{},"child_chunks":{},"page_count":0,"chunk_count":{},"enabled":{},"status":{},"uploaded_at":{},"created_at":{}}}"#,
        json_string(&doc.id),
        json_string(&doc.id),
        json_string(&doc.kb_id),
        json_string(&doc.file_name),
        json_string(&doc.file_name),
        json_string(&doc.file_name),
        json_string(&doc.file_type),
        json_string(&doc.file_type),
        doc.size_bytes,
        doc.parent_chunks,
        doc.child_chunks,
        doc.child_chunks.max(doc.parent_chunks),
        doc.enabled,
        json_string(&doc.status),
        json_string(&uploaded),
        json_string(&uploaded),
    )
}

pub(crate) fn aligned_kb_dto_json(
    kb: &knowledge_pg::KnowledgeBaseRecord,
    docs: &[knowledge_pg::KnowledgeDocumentRecord],
) -> String {
    let doc_rows: Vec<String> = docs.iter().map(aligned_doc_dto_json).collect();
    let total_chunks: i32 = docs
        .iter()
        .map(|d| d.child_chunks.max(d.parent_chunks))
        .sum();
    format!(
        r#"{{"id":{},"kb_id":{},"name":{},"description":{},"embedding_model":{},"doc_count":{},"chunk_count":{},"updated_at":{},"config":{},"documents":[{}]}}"#,
        json_string(&kb.id),
        json_string(&kb.id),
        json_string(&kb.name),
        json_string(&kb.description),
        json_string(&kb.embedding_model),
        docs.len(),
        total_chunks,
        json_string(&format_unix_iso(kb.updated_at)),
        build_kb_config_json(kb),
        doc_rows.join(","),
    )
}

impl GatewayApp {

    // ========================================================================
    // 07-Knowledge Base Full Alignment (Update, Config, Delete, Docs, Retrieve)
    // ========================================================================

    pub(crate) fn handle_knowledge_list_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::json(200, "[]".to_string()),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let bases = match knowledge_pg::list_bases(pg, uid) {
            Ok(list) => list,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let rows: Vec<String> = bases
            .iter()
            .map(|kb| {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                aligned_kb_dto_json(kb, &docs)
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) fn handle_knowledge_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        if kb_id.is_empty() || name.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id and name are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match knowledge_pg::update_base(pg, uid, kb_id, name, description, None, None) {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) if e.contains("not found") => HttpResponse::error(404, "NOT_FOUND", &e),
            Err(e) => HttpResponse::error(400, "KB_UPDATE_FAILED", &e),
        }
    }

    pub(crate) fn handle_knowledge_update_config(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        let cfg_val = match json.get("config") {
            Some(v) if v.as_object().is_some() => v,
            _ => return HttpResponse::error(400, "INVALID_CONFIG", "config object is required"),
        };
        if kb_id.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let existing = match knowledge_pg::list_bases(pg, uid) {
            Ok(list) => match list.into_iter().find(|b| b.id == kb_id) {
                Some(b) => b,
                None => return HttpResponse::error(404, "NOT_FOUND", "knowledge base not found"),
            },
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let emb_model = cfg_val.get_str("embedding_model");
        let cfg_json = serialize_json_value(cfg_val);
        match knowledge_pg::update_base(
            pg,
            uid,
            kb_id,
            &existing.name,
            &existing.description,
            emb_model,
            Some(&cfg_json),
        ) {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) => HttpResponse::error(400, "KB_CONFIG_UPDATE_FAILED", &e),
        }
    }

    pub(crate) fn handle_knowledge_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        if kb_id.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id is required");
        }
        let resp = self.handle_delete_knowledge_base(req, kb_id);
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    fn fetch_owned_document(
        pg: &PgClient,
        uid: i64,
        doc_id: &str,
    ) -> Result<Option<knowledge_pg::KnowledgeDocumentRecord>, String> {
        let sql = format!(
            "SELECT id::text AS id, kb_id::text AS kb_id, user_id, file_name, file_type, \
             size_bytes, storage_path, enabled, status, parent_chunks, child_chunks, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM knowledge.documents WHERE id::text = {} AND user_id = {} LIMIT 1",
            pg_quote(doc_id),
            uid
        );
        let rows = pg.query(&sql)?;
        Ok(rows.first().map(|r| knowledge_pg::KnowledgeDocumentRecord {
            id: r.get_str("id"),
            kb_id: r.get_str("kb_id"),
            user_id: r.get_i64("user_id").unwrap_or(0),
            file_name: r.get_str("file_name"),
            file_type: r.get_str("file_type"),
            size_bytes: r.get_i64("size_bytes").unwrap_or(0),
            storage_path: r.get_str("storage_path"),
            enabled: r.get_bool("enabled"),
            status: r.get_str("status"),
            parent_chunks: r.get_i64("parent_chunks").unwrap_or(0) as i32,
            child_chunks: r.get_i64("child_chunks").unwrap_or(0) as i32,
            created_at: r.get_u64("created_epoch").unwrap_or(0),
            updated_at: r.get_u64("updated_epoch").unwrap_or(0),
        }))
    }

    pub(crate) fn handle_knowledge_doc_toggle(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let sql = format!(
            "UPDATE knowledge.documents SET enabled = {} WHERE id::text = {} AND user_id = {} RETURNING id::text AS id",
            if enabled { "true" } else { "false" },
            pg_quote(doc_id),
            uid,
        );
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "DOC_TOGGLE_FAILED", &e),
        }
        match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(doc)) => HttpResponse::json(200, aligned_doc_dto_json(&doc)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_knowledge_doc_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let doc = match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        match knowledge_pg::delete_document(pg, uid, &doc.kb_id, &doc.id) {
            Ok(true) => {
                self.enqueue_resource_cleanup_outbox(
                    &format!("cleanup:doc:{}", doc.id),
                    if doc.storage_path.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![doc.storage_path.clone()]
                    },
                    Some(doc.id.clone()),
                    Some(doc.kb_id.clone()),
                );
                HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
            }
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(400, "DOC_DELETE_FAILED", &e),
        }
    }

    pub(crate) fn enqueue_resource_cleanup_outbox(
        &self,
        event_key: &str,
        object_keys: Vec<String>,
        doc_id: Option<String>,
        kb_id: Option<String>,
    ) {
        if let Some(ref outbox) = self.outbox {
            let payload = crate::infra::rabbitmq_worker::ResourceCleanupPayload {
                event_key: event_key.to_string(),
                bucket: Some(self.config.minio_knowledge_bucket.clone()),
                object_keys,
                milvus_collection: Some(
                    crate::infra::rabbitmq_worker::DEFAULT_MILVUS_KB_COLLECTION.to_string(),
                ),
                doc_id,
                kb_id,
            };
            if let Ok(json_str) = serde_json::to_string(&payload) {
                let _ = outbox.enqueue_event(
                    event_key,
                    crate::infra::rabbitmq_worker::QUEUE_RESOURCE_CLEANUP,
                    &json_str,
                );
            }
        }
    }

    pub(crate) fn enqueue_knowledge_ingest_outbox(
        &self,
        uid: i64,
        doc: &knowledge_pg::KnowledgeDocumentRecord,
        embedding_model: &str,
    ) {
        if let Some(ref outbox) = self.outbox {
            let now = crate::crypto::unix_now_secs();
            let event_key = format!("ingest:{}:{}", doc.id, now);
            let payload = crate::infra::rabbitmq_worker::KnowledgeIngestPayload {
                event_key: event_key.clone(),
                user_id: uid,
                kb_id: doc.kb_id.clone(),
                doc_id: doc.id.clone(),
                bucket: self.config.minio_knowledge_bucket.clone(),
                object_key: doc.storage_path.clone(),
                file_name: doc.file_name.clone(),
                mime_type: doc.file_type.clone(),
                embedding_model: embedding_model.to_string(),
            };
            if let Ok(json_str) = serde_json::to_string(&payload) {
                let _ = outbox.enqueue_event(
                    &event_key,
                    crate::infra::rabbitmq_worker::QUEUE_KNOWLEDGE_INGEST,
                    &json_str,
                );
            }
        }
    }

    pub(crate) fn handle_knowledge_doc_upload(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json
            .get_str("kb_id")
            .or_else(|| json.get_str("knowledge_base_id"))
            .unwrap_or("")
            .trim();
        let file_name = json
            .get_str("file_name")
            .or_else(|| json.get_str("filename"))
            .unwrap_or("")
            .trim();
        let content = json.get_str("content").unwrap_or("");
        let file_type = json
            .get_str("file_type")
            .or_else(|| json.get_str("mime_type"))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text/plain");
        let embedding_model = json
            .get_str("embedding_model")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text-embedding-v3");
        if kb_id.is_empty() || file_name.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "kb_id and file_name are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let safe_name: String = file_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
            .collect();
        let object_key = format!(
            "kb/{}/{}/{}_{}",
            uid,
            kb_id,
            crate::crypto::unix_now_secs(),
            safe_name
        );
        let bytes = content.as_bytes();
        if let Some(ref minio) = self.minio_s3 {
            let bucket = &self.config.minio_knowledge_bucket;
            if let Err(err) = minio.ensure_bucket(bucket) {
                return HttpResponse::error(502, "MINIO_BUCKET_ERROR", &err);
            }
            if let Err(err) = minio.put_object(bucket, &object_key, file_type, bytes) {
                return HttpResponse::error(502, "MINIO_UPLOAD_ERROR", &err);
            }
        }
        let doc = match knowledge_pg::create_document(
            pg,
            uid,
            kb_id,
            file_name,
            file_type,
            bytes.len() as i64,
            &object_key,
        ) {
            Ok(d) => d,
            Err(e) => return HttpResponse::error(400, "DOC_CREATE_FAILED", &e),
        };
        let _ = knowledge_pg::enqueue_ingestion_job(
            pg,
            uid,
            &doc.id,
            embedding_model,
            "{}",
            false,
            None,
        );
        self.enqueue_knowledge_ingest_outbox(uid, &doc, embedding_model);
        HttpResponse::json(201, aligned_doc_dto_json(&doc))
    }

    pub(crate) fn handle_knowledge_doc_ingest_or_retry(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let doc = match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let embedding_model = json
            .get_str("embedding_model")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text-embedding-v3");
        let chunking_json = json
            .get("chunking")
            .map(serialize_json_value)
            .unwrap_or_else(|| "{}".to_string());
        if let Err(e) = knowledge_pg::enqueue_ingestion_job(
            pg,
            uid,
            &doc.id,
            embedding_model,
            &chunking_json,
            false,
            None,
        ) {
            return HttpResponse::error(400, "INGEST_ENQUEUE_FAILED", &e);
        }
        self.enqueue_knowledge_ingest_outbox(uid, &doc, embedding_model);
        match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(updated)) => HttpResponse::json(200, aligned_doc_dto_json(&updated)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_knowledge_recommend_chunking(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let mut strategy = "parent_child_markdown";
        let mut size = 500u64;
        let mut overlap = 80u64;
        let mut reason = "结构化文档推荐使用 Markdown 父子分段，保留章节层级上下文。";
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), parse_pg_uid(&principal.user_id)) {
            if let Ok(Some(doc)) = Self::fetch_owned_document(pg, uid, doc_id) {
                let ft = doc.file_type.to_ascii_lowercase();
                if ft.contains("txt") || ft.contains("plain") || ft.contains("csv") {
                    strategy = "recursive_character";
                    size = 400;
                    overlap = 60;
                    reason = "纯文本或表格类文档推荐使用递归字符分段，切分粒度更均匀。";
                } else if doc.size_bytes > 2 * 1024 * 1024 {
                    size = 650;
                    overlap = 100;
                    reason = "大体积文档推荐适当增大子块长度以减少碎片并保持语义连贯。";
                }
            }
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"chunking":{{"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{}}},"reason":{}}}"#,
                json_string(strategy),
                size,
                overlap,
                json_string(reason),
            ),
        )
    }

    pub(crate) fn handle_knowledge_retrieve(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let query = json.get_str("query").unwrap_or("").trim();
        let top_k = json.get_u64("top_k").unwrap_or(5).max(1).min(20);
        let kb_ids: Vec<String> = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .take(50)
                    .collect()
            })
            .unwrap_or_default();
        if query.is_empty() || kb_ids.is_empty() {
            return HttpResponse::json(200, "[]".to_string());
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::json(200, "[]".to_string()),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        // Prefer Milvus v2 vector similarity search when configured.
        if let Some(ref milvus) = self.milvus_v2 {
            let query_vec = crate::infra::milvus_v2::MilvusV2Client::deterministic_text_embedding(
                query,
                crate::infra::rabbitmq_worker::DEFAULT_EMBEDDING_DIM,
            );
            if let Ok(milvus_hits) = milvus.search_chunks(
                crate::infra::rabbitmq_worker::DEFAULT_MILVUS_KB_COLLECTION,
                uid,
                &kb_ids,
                &query_vec,
                top_k as usize,
            ) {
                if !milvus_hits.is_empty() {
                    let hits: Vec<String> = milvus_hits
                        .iter()
                        .map(|h| {
                            let file_name = Self::fetch_owned_document(pg, uid, &h.doc_id)
                                .ok()
                                .flatten()
                                .map(|d| d.file_name)
                                .unwrap_or_default();
                            format!(
                                r#"{{"parent_id":{},"kb_id":{},"doc_id":{},"file_name":{},"section_path":[],"content":{},"score":{:.4}}}"#,
                                json_string(&h.parent_id),
                                json_string(&h.kb_id),
                                json_string(&h.doc_id),
                                json_string(&file_name),
                                json_string(&h.chunk_text),
                                h.score,
                            )
                        })
                        .collect();
                    return HttpResponse::json(200, format!("[{}]", hits.join(",")));
                }
            }
        }
        let quoted_kbs: Vec<String> = kb_ids.iter().map(|id| pg_quote(id)).collect();
        let like_pattern = format!(
            "%{}%",
            query
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let sql = format!(
            "SELECT pc.id::text AS parent_id, d.kb_id::text AS kb_id, pc.doc_id::text AS doc_id, \
             d.file_name, pc.section_path::text AS section_path, pc.content \
             FROM knowledge.parent_chunks pc \
             JOIN knowledge.documents d ON d.id = pc.doc_id \
             WHERE d.user_id = {} AND d.enabled = true AND d.kb_id::text IN ({}) \
             AND pc.content ILIKE {} \
             ORDER BY pc.chunk_index ASC LIMIT {}",
            uid,
            quoted_kbs.join(","),
            pg_quote(&like_pattern),
            top_k
        );
        let rows = match pg.query(&sql) {
            Ok(r) => r,
            Err(_) => return HttpResponse::json(200, "[]".to_string()),
        };
        let hits: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(idx, r)| {
                let sec = knowledge_pg::parse_pg_text_array(&r.get_str("section_path"));
                let sec_json: Vec<String> = sec.iter().map(|s| json_string(s)).collect();
                let score = (0.95 - (idx as f64) * 0.05).max(0.1);
                format!(
                    r#"{{"parent_id":{},"kb_id":{},"doc_id":{},"file_name":{},"section_path":[{}],"content":{},"score":{:.2}}}"#,
                    json_string(&r.get_str("parent_id")),
                    json_string(&r.get_str("kb_id")),
                    json_string(&r.get_str("doc_id")),
                    json_string(&r.get_str("file_name")),
                    sec_json.join(","),
                    json_string(&r.get_str("content")),
                    score,
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", hits.join(",")))
    }

    pub(crate) fn handle_knowledge_events_sse(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let mut sse = String::from("event: ready\ndata: {\"status\":\"connected\"}\n\n");
        if let Some(ref redis) = self.redis_pool {
            let stream_key = format!("stream:knowledge:{}", principal.user_id);
            let after_id = req.header("last-event-id");
            if let Ok(events) = redis.xrange_raw(&stream_key, after_id, 50) {
                for (id, fields) in events {
                    let event_name = fields
                        .iter()
                        .find(|(k, _)| k == "event")
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("document_status");
                    let data = fields
                        .iter()
                        .find(|(k, _)| k == "data")
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("{}");
                    sse.push_str(&format!("id: {}\nevent: {}\ndata: {}\n\n", id, event_name, data));
                }
            }
        }
        HttpResponse::sse(200, sse)
    }

    pub(crate) fn handle_knowledge_create_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        let embedding_model = json.get_str("embedding_model").unwrap_or("").trim();
        if name.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "knowledge base name cannot be empty");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required for knowledge bases"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match knowledge_pg::create_base(pg, uid, name, description, embedding_model, "{}") {
            Ok(kb) => HttpResponse::json(201, aligned_kb_dto_json(&kb, &[])),
            Err(e) => HttpResponse::error(400, "KB_CREATE_FAILED", &e),
        }
    }

}
