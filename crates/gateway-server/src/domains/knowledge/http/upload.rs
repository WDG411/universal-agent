//! Knowledge document upload (strict two-step: upload to MinIO + PG `uploaded` only),
//! explicit ingest/retry confirmation with transactional Outbox, and chunking recommendation.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::parse_pg_uid;
use crate::infra::rabbitmq_worker::{KnowledgeIngestPayload, QUEUE_KNOWLEDGE_INGEST};
use crate::json::{json_string, parse_json};
use crate::modules::knowledge_pg;

use super::aligned_doc_dto_json;
use super::upload_parse::{
    build_knowledge_object_key, extract_multipart_boundary, infer_mime_from_filename,
    normalize_document_file_type, parse_multipart_form_data, recommend_chunking_from_sample,
    resolve_effective_chunking, validate_ingest_transition, validate_upload_bytes,
};

static UPLOAD_OBJECT_SEQ: AtomicU64 = AtomicU64::new(1);

impl GatewayApp {
    /// Step 1 of the two-step document flow:
    /// Validates payload size & KB ownership, uploads raw bytes to MinIO under `kb/{uid}/{kb_id}/`,
    /// persists metadata in PostgreSQL with `status = 'uploaded'` (synchronously compensating MinIO
    /// deletion on PG failure), and stops WITHOUT enqueuing background ingestion until confirmed.
    pub(crate) async fn handle_knowledge_doc_upload(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };

        let (kb_id, file_name, raw_mime, raw_bytes): (String, String, String, Vec<u8>) =
            if let Some(ct_header) = req
                .header("content-type")
                .filter(|v| v.to_ascii_lowercase().contains("multipart/form-data"))
            {
                let boundary = match extract_multipart_boundary(ct_header) {
                    Some(b) => b,
                    None => {
                        return HttpResponse::error(
                            400,
                            "INVALID_MULTIPART",
                            "multipart/form-data missing boundary parameter",
                        )
                    }
                };
                let parsed = match parse_multipart_form_data(req.body_bytes(), &boundary) {
                    Ok(p) => p,
                    Err(e) => return HttpResponse::error(400, "INVALID_MULTIPART", &e),
                };
                let kb_id = parsed
                    .fields
                    .get("kb_id")
                    .or_else(|| parsed.fields.get("knowledge_base_id"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let file_name = parsed
                    .fields
                    .get("file_name")
                    .or_else(|| parsed.fields.get("filename"))
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .or(parsed.file_name)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let raw_mime = parsed
                    .fields
                    .get("file_type")
                    .or_else(|| parsed.fields.get("mime_type"))
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .or(parsed.content_type)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| infer_mime_from_filename(&file_name).to_string());
                (kb_id, file_name, raw_mime, parsed.file_bytes)
            } else {
                let json = match parse_json(&req.body) {
                    Ok(v) => v,
                    Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
                };
                let kb_id = json
                    .get_str("kb_id")
                    .or_else(|| json.get_str("knowledge_base_id"))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let file_name = json
                    .get_str("file_name")
                    .or_else(|| json.get_str("filename"))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let content = json.get_str("content").unwrap_or("");
                let raw_mime = json
                    .get_str("file_type")
                    .or_else(|| json.get_str("mime_type"))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("text/plain")
                    .to_string();
                (kb_id, file_name, raw_mime, content.as_bytes().to_vec())
            };

        if kb_id.is_empty() || file_name.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "kb_id and file_name are required");
        }
        if let Err((status, code, msg)) = validate_upload_bytes(&raw_bytes) {
            return HttpResponse::error(status, code, msg);
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };

        // Verify caller owns the target knowledge base before touching MinIO object storage.
        let owned_bases = match knowledge_pg::list_bases(pg, uid).await {
            Ok(list) => list,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        if !owned_bases.iter().any(|b| b.id == kb_id) {
            return HttpResponse::error(404, "KB_NOT_FOUND", "knowledge base not found");
        }

        let seq = UPLOAD_OBJECT_SEQ.fetch_add(1, Ordering::Relaxed);
        let object_key = build_knowledge_object_key(
            uid,
            &kb_id,
            &file_name,
            crate::crypto::unix_now_secs(),
            seq,
        );
        let http_content_type = if raw_mime.contains('/') {
            raw_mime.as_str()
        } else {
            infer_mime_from_filename(&file_name)
        };
        let db_file_type = normalize_document_file_type(&raw_mime, &file_name);

        let mut uploaded_to_minio = false;
        if let Some(ref minio) = self.minio_s3 {
            let bucket = &self.config.minio_knowledge_bucket;
            if let Err(err) = minio.ensure_bucket(bucket).await {
                return HttpResponse::error(502, "MINIO_BUCKET_ERROR", &err);
            }
            if let Err(err) = minio
                .put_object(bucket, &object_key, http_content_type, &raw_bytes)
                .await
            {
                return HttpResponse::error(502, "MINIO_UPLOAD_ERROR", &err);
            }
            uploaded_to_minio = true;
        }

        let doc = match knowledge_pg::create_document(
            pg,
            uid,
            &kb_id,
            &file_name,
            &db_file_type,
            raw_bytes.len() as i64,
            &object_key,
        )
        .await
        {
            Ok(d) => d,
            Err(e) => {
                if uploaded_to_minio {
                    if let Some(ref minio) = self.minio_s3 {
                        if let Err(del_err) = minio
                            .delete_object(&self.config.minio_knowledge_bucket, &object_key)
                            .await
                        {
                            eprintln!(
                                "[knowledge-upload] failed compensating MinIO delete for {object_key}: {del_err}"
                            );
                        }
                    }
                }
                return HttpResponse::error(400, "DOC_CREATE_FAILED", &e);
            }
        };

        crate::domains::console::http::inc_daily_metric(pg, "documents_uploaded", 1).await;
        HttpResponse::json(201, aligned_doc_dto_json(&doc))
    }

    /// Step 2 of the two-step document flow (`POST /api/knowledge/document-ingest` or `.../document-retry`):
    /// Enforces valid status transition, resolves effective chunking & embedding model, and
    /// atomically writes `knowledge.ingestion_jobs` + `knowledge.documents` (`processing`) +
    /// `infra.outbox_events` (`q.knowledge.ingest`) inside a single PostgreSQL transaction.
    pub(crate) async fn handle_knowledge_doc_ingest_or_retry(
        &self,
        req: &HttpRequest,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
        let doc = match Self::fetch_owned_document(pg, uid, doc_id).await {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };

        let is_retry = req
            .path
            .split('?')
            .next()
            .unwrap_or("")
            .ends_with("/document-retry");
        if let Err((status, code, msg)) = validate_ingest_transition(&doc.status, is_retry) {
            return HttpResponse::error(status, code, msg);
        }

        let req_chunking = json.get("chunking");
        if let Some(chunk_val) = req_chunking {
            if let Err(msg) = knowledge_pg::validate_kb_retrieval_config(chunk_val) {
                return HttpResponse::error(400, "INVALID_CHUNKING_CONFIG", &msg);
            }
        }

        let kb_opt = knowledge_pg::list_bases(pg, uid)
            .await
            .ok()
            .and_then(|list| list.into_iter().find(|b| b.id == doc.kb_id));
        let kb_cfg_val = kb_opt
            .as_ref()
            .and_then(|b| parse_json(&b.config_json).ok());
        let effective_chunking = resolve_effective_chunking(req_chunking, kb_cfg_val.as_ref());
        let chunking_json = serde_json::to_string(&effective_chunking)
            .unwrap_or_else(|_| "{}".to_string());

        let embedding_model = json
            .get_str("embedding_model")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                kb_cfg_val
                    .as_ref()
                    .and_then(|v| v.get_str("embedding_model"))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .or_else(|| {
                kb_opt
                    .as_ref()
                    .map(|b| b.embedding_model.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "default".to_string());

        let now = crate::crypto::unix_now_secs();
        let seq = UPLOAD_OBJECT_SEQ.fetch_add(1, Ordering::Relaxed);
        let event_key = format!("ingest:{}:{}:{}", doc.id, now, seq);
        let outbox_payload = KnowledgeIngestPayload {
            event_key: event_key.clone(),
            user_id: uid,
            kb_id: doc.kb_id.clone(),
            doc_id: doc.id.clone(),
            bucket: self.config.minio_knowledge_bucket.clone(),
            object_key: doc.storage_path.clone(),
            file_name: doc.file_name.clone(),
            mime_type: doc.file_type.clone(),
            embedding_model: embedding_model.clone(),
            chunking: Some(effective_chunking),
        };
        let outbox_json = match serde_json::to_string(&outbox_payload) {
            Ok(s) => s,
            Err(e) => return HttpResponse::error(500, "SERIALIZE_ERROR", &e.to_string()),
        };

        if let Err(e) = knowledge_pg::enqueue_ingestion_job_with_outbox(
            pg,
            uid,
            &doc.id,
            &embedding_model,
            &chunking_json,
            false,
            None,
            Some((&event_key, QUEUE_KNOWLEDGE_INGEST, &outbox_json)),
        )
        .await
        {
            return HttpResponse::error(400, "INGEST_ENQUEUE_FAILED", &e);
        }

        match Self::fetch_owned_document(pg, uid, doc_id).await {
            Ok(Some(updated)) => HttpResponse::json(200, aligned_doc_dto_json(&updated)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_knowledge_recommend_chunking(
        &self,
        req: &HttpRequest,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let mut sample_text = String::new();
        let mut file_type = String::new();
        let mut size_bytes = 0i64;

        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), parse_pg_uid(&principal.user_id)) {
            if let Ok(Some(doc)) = Self::fetch_owned_document(pg, uid, doc_id).await {
                file_type = doc.file_type.clone();
                size_bytes = doc.size_bytes;
                if let Some(ref minio) = self.minio_s3 {
                    if let Ok(bytes) = minio
                        .get_object(&self.config.minio_knowledge_bucket, &doc.storage_path)
                        .await
                    {
                        let sample_slice = &bytes[..bytes.len().min(32_768)];
                        if !sample_slice.contains(&0) {
                            sample_text.push_str(&String::from_utf8_lossy(sample_slice));
                        }
                    }
                }
                if sample_text.is_empty() {
                    if let Ok(rows) = pg
                        .query_params(
                            "SELECT content FROM knowledge.parent_chunks WHERE doc_id = $1::uuid ORDER BY chunk_index ASC LIMIT 8",
                            &[&doc.id],
                        )
                        .await
                    {
                        for r in rows {
                            sample_text.push_str(&r.get_str("content"));
                            sample_text.push('\n');
                        }
                    }
                }
            }
        }
        let (strategy, size, overlap, reason) =
            recommend_chunking_from_sample(&sample_text, &file_type, size_bytes);
        HttpResponse::json(
            200,
            format!(
                r#"{{"chunking":{{"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{}}},"reason":{}}}"#,
                json_string(strategy),
                size,
                overlap,
                json_string(&reason),
            ),
        )
    }
}
