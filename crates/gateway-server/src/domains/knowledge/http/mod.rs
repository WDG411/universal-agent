//! Knowledge base CRUD, document management, and submodule exports for `http_knowledge`.

mod query_filter;
mod rerank;
mod retrieve;
mod upload;
mod upload_parse;
#[cfg(test)]
mod upload_tests;

pub(crate) use upload_parse::{extract_multipart_boundary, parse_multipart_form_data};
pub(crate) use query_filter::{filter_enabled_dense_candidates, maybe_expand_retrieval_query};
pub(crate) use rerank::{
    extract_kb_retrieval_options, fuse_candidates_rrf, maybe_rerank_candidates,
    search_pg_lexical_candidates, RetrievalCandidate,
};
pub use retrieve::embed_texts_with_fallback;

use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::{parse_pg_uid, serialize_json_value};
use crate::json::{json_string, parse_json, JsonValue};
use crate::modules::knowledge_pg;
use crate::pg::PgClient;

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
        .unwrap_or(kb.rerank_model.as_deref().is_some_and(|s| !s.trim().is_empty()));
    let rerank_model = parsed
        .get_str("rerank_model")
        .or_else(|| kb.rerank_model.as_deref())
        .unwrap_or("");
    let top_k = parsed.get_u64("top_k").unwrap_or(5).clamp(1, 20);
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
    // 07-Knowledge Base Full Alignment (CRUD, Config, Delete, Outbox helpers)
    // ========================================================================

    pub(crate) async fn handle_knowledge_list_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
        let bases = match knowledge_pg::list_bases(pg, uid).await {
            Ok(list) => list,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let mut rows = Vec::with_capacity(bases.len());
        for kb in &bases {
            let docs = knowledge_pg::list_documents(pg, uid, &kb.id)
                .await
                .unwrap_or_default();
            rows.push(aligned_kb_dto_json(kb, &docs));
        }
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) async fn handle_knowledge_create_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
            None => {
                return HttpResponse::error(
                    503,
                    "DB_REQUIRED",
                    "PostgreSQL is required for knowledge bases",
                )
            }
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match knowledge_pg::create_base(pg, uid, name, description, embedding_model, "{}").await {
            Ok(kb) => HttpResponse::json(201, aligned_kb_dto_json(&kb, &[])),
            Err(e) => HttpResponse::error(400, "KB_CREATE_FAILED", &e),
        }
    }

    pub(crate) async fn handle_knowledge_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json
            .get_str("kb_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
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
        match knowledge_pg::update_base(pg, uid, kb_id, name, description, None, None).await {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id)
                    .await
                    .unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) if e.contains("not found") => HttpResponse::error(404, "NOT_FOUND", &e),
            Err(e) => HttpResponse::error(400, "KB_UPDATE_FAILED", &e),
        }
    }

    pub(crate) async fn handle_knowledge_update_config(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json
            .get_str("kb_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
        let cfg_val = match json.get("config") {
            Some(v) if v.as_object().is_some() => v,
            _ => return HttpResponse::error(400, "INVALID_CONFIG", "config object is required"),
        };
        if let Err(msg) = knowledge_pg::validate_kb_retrieval_config(cfg_val) {
            return HttpResponse::error(400, "INVALID_CHUNKING_CONFIG", &msg);
        }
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
        let existing = match knowledge_pg::list_bases(pg, uid).await {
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
        )
        .await
        {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id)
                    .await
                    .unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) => HttpResponse::error(400, "KB_CONFIG_UPDATE_FAILED", &e),
        }
    }

    pub(crate) async fn handle_knowledge_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json
            .get_str("kb_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
        if kb_id.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id is required");
        }
        let resp = self.handle_delete_knowledge_base(req, kb_id).await;
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    pub(super) async fn fetch_owned_document(
        pg: &PgClient,
        uid: i64,
        doc_id: &str,
    ) -> Result<Option<knowledge_pg::KnowledgeDocumentRecord>, String> {
        let rows = pg
            .query_params(
                "SELECT id::text AS id, kb_id::text AS kb_id, user_id, file_name, file_type, \
                 size_bytes, storage_path, enabled, status, parent_chunks, child_chunks, \
                 EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                 EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
                 FROM knowledge.documents WHERE id::text = $1 AND user_id = $2 LIMIT 1",
                &[&doc_id, &uid],
            )
            .await?;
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

    pub(crate) async fn handle_knowledge_doc_toggle(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let (doc_id, enabled) = match parse_toggle_doc_request(&json) {
            Ok(parsed) => parsed,
            Err(msg) => return HttpResponse::error(400, "INVALID_DOC", msg),
        };
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match pg
            .query_params(
                "UPDATE knowledge.documents SET enabled = $1 WHERE id::text = $2 AND user_id = $3 RETURNING id::text AS id",
                &[&enabled, &doc_id, &uid],
            )
            .await
        {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "NOT_FOUND", "document not found")
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "DOC_TOGGLE_FAILED", &e),
        }
        match Self::fetch_owned_document(pg, uid, &doc_id).await {
            Ok(Some(doc)) => HttpResponse::json(200, aligned_doc_dto_json(&doc)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_knowledge_doc_delete_post(&self, req: &HttpRequest) -> HttpResponse {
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
        if doc.status == "processing" {
            return HttpResponse::error(
                409,
                "DOCUMENT_PROCESSING",
                "文档正在入库处理中，请等待完成或失败后再删除",
            );
        }
        let event_key = format!("cleanup:doc:{}", doc.id);
        let object_keys = if doc.storage_path.trim().is_empty() {
            Vec::new()
        } else {
            vec![doc.storage_path.clone()]
        };
        let cleanup_json = self.build_resource_cleanup_payload_json(
            &event_key,
            object_keys,
            Some(doc.id.clone()),
            Some(doc.kb_id.clone()),
        );
        match knowledge_pg::delete_document_with_outbox(
            pg,
            uid,
            &doc.kb_id,
            &doc.id,
            Some((
                &event_key,
                crate::infra::rabbitmq_worker::QUEUE_RESOURCE_CLEANUP,
                &cleanup_json,
            )),
        )
        .await
        {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DOC_DELETE_FAILED", &e),
        }
    }

    pub(crate) fn build_resource_cleanup_payload_json(
        &self,
        event_key: &str,
        object_keys: Vec<String>,
        doc_id: Option<String>,
        kb_id: Option<String>,
    ) -> String {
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
        serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
    }

    pub(crate) async fn enqueue_resource_cleanup_outbox(
        &self,
        event_key: &str,
        object_keys: Vec<String>,
        doc_id: Option<String>,
        kb_id: Option<String>,
    ) {
        if let Some(ref outbox) = self.outbox {
            let json_str =
                self.build_resource_cleanup_payload_json(event_key, object_keys, doc_id, kb_id);
            let _ = outbox
                .enqueue_event(
                    event_key,
                    crate::infra::rabbitmq_worker::QUEUE_RESOURCE_CLEANUP,
                    &json_str,
                )
                .await;
        }
    }
}

pub(crate) fn parse_toggle_doc_request(json: &JsonValue) -> Result<(String, bool), &'static str> {
    let doc_id = json.get_str("doc_id").unwrap_or("").trim();
    if doc_id.is_empty() {
        return Err("doc_id is required");
    }
    let Some(enabled) = json.get_bool("enabled") else {
        return Err("enabled boolean is required");
    };
    Ok((doc_id.to_string(), enabled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_toggle_doc_request_requires_doc_id_and_explicit_boolean_enabled() {
        let ok_false = parse_json(r#"{"doc_id":" d-1 ","enabled":false}"#).unwrap();
        assert_eq!(parse_toggle_doc_request(&ok_false), Ok(("d-1".to_string(), false)));

        let missing_enabled = parse_json(r#"{"doc_id":"d-1"}"#).unwrap();
        assert!(parse_toggle_doc_request(&missing_enabled).is_err());

        let string_enabled = parse_json(r#"{"doc_id":"d-1","enabled":"false"}"#).unwrap();
        assert!(parse_toggle_doc_request(&string_enabled).is_err());

        let blank_id = parse_json(r#"{"doc_id":"   ","enabled":true}"#).unwrap();
        assert!(parse_toggle_doc_request(&blank_id).is_err());
    }

    #[test]
    fn build_kb_config_json_handles_empty_rerank_model_and_defaults_top_k_to_5() {
        let kb = knowledge_pg::KnowledgeBaseRecord {
            id: "kb-1".to_string(),
            user_id: 7,
            name: "Spec".to_string(),
            description: "Desc".to_string(),
            embedding_model: "text-embedding-v3".to_string(),
            config_json: r#"{"rerank_model":""}"#.to_string(),
            rerank_model: Some("   ".to_string()),
            created_at: 100,
            updated_at: 200,
        };
        let parsed = parse_json(&build_kb_config_json(&kb)).unwrap();
        assert_eq!(parsed.get_bool("rerank_enabled"), Some(false));
        assert_eq!(parsed.get_u64("top_k"), Some(5));
        assert_eq!(parsed.get_str("embedding_model"), Some("text-embedding-v3"));
        assert_eq!(parsed.get_str("query_strategy"), Some("single"));
    }
}
