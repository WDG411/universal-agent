//! Milvus v2 REST Hybrid Search Store adapter (text-chat only).

use std::collections::HashMap;

use crate::http_client::{HttpClient, HttpClientConfig, HttpRequest};
use crate::json_lite::{
    obj_get, obj_get_f32, obj_get_i64, obj_get_str, obj_get_u64, parse_json, push_f32_array,
    push_json_f32, push_json_string, push_json_string_or_u32, push_sparse_object, JsonValue,
};
use crate::rag::{
    ChatChannel, IndexedChildChunk, MilvusHybridStore, ParentChunk, RagError, SourceAnchor,
    SparseVector, VectorHit,
};

/// Configuration for `MilvusHttpHybridStore`.
#[derive(Debug, Clone)]
pub struct MilvusHttpConfig {
    pub endpoint: String,
    pub token: Option<String>,
    pub db_name: String,
    pub collection_prefix: String,
    pub dense_field: String,
    pub sparse_field: String,
    pub http_config: HttpClientConfig,
}

impl Default for MilvusHttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from("http://127.0.0.1:19530"),
            token: None,
            db_name: String::from("default"),
            collection_prefix: String::from("kb_"),
            dense_field: String::from("dense_vector"),
            sparse_field: String::from("sparse_vector"),
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production Milvus v2 REST adapter targeting `/v2/vectordb/entities/hybrid_search`.
///
/// Strictly restricted to text chat (`ChatChannel::Voice` is rejected with
/// `RagError::VoiceChannelForbidden`).
#[derive(Debug, Clone)]
pub struct MilvusHttpHybridStore {
    config: MilvusHttpConfig,
    http: HttpClient,
}

impl MilvusHttpHybridStore {
    pub fn new(config: MilvusHttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn collection_name(&self, kb_id: &str) -> String {
        format!("{}{}", self.config.collection_prefix, kb_id)
    }

    pub fn parent_collection_name(&self, kb_id: &str) -> String {
        format!("{}{}_parents", self.config.collection_prefix, kb_id)
    }

    fn url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.config.endpoint.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    fn post_milvus_json(&self, path: &str, body_json: String) -> Result<JsonValue, RagError> {
        let mut req = HttpRequest::post(self.url(path), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "application/json");
        if let Some(ref tok) = self.config.token {
            if !tok.is_empty() {
                req = req.with_header("Authorization", format!("Bearer {}", tok));
            }
        }

        let resp = self
            .http
            .send(&req, None)
            .map_err(|e| RagError::VectorStoreFailed(e.to_string()))?;
        if resp.status != 200 {
            return Err(RagError::VectorStoreFailed(format!(
                "Milvus HTTP {}: {}",
                resp.status,
                resp.body_text_lossy()
            )));
        }

        let body_str = resp.body_text_lossy();
        let parsed = parse_json(&body_str)
            .map_err(|e| RagError::VectorStoreFailed(format!("invalid Milvus JSON: {}", e)))?;
        if let Some(obj) = parsed.as_object() {
            if let Some(code) = obj_get_i64(obj, "code") {
                if code != 0 {
                    let msg = obj_get_str(obj, "message").unwrap_or("unknown Milvus error");
                    return Err(RagError::VectorStoreFailed(format!(
                        "Milvus code {}: {}",
                        code, msg
                    )));
                }
            }
        }
        Ok(parsed)
    }

    /// Executes native Milvus v2 dense + sparse hybrid recall via `/v2/vectordb/entities/hybrid_search`.
    /// Strictly rejects `ChatChannel::Voice`.
    pub fn hybrid_search(
        &self,
        channel: ChatChannel,
        kb_id: &str,
        query_dense: &[f32],
        query_sparse: &SparseVector,
        top_k: usize,
        rrf_k: f32,
    ) -> Result<Vec<VectorHit>, RagError> {
        if channel == ChatChannel::Voice {
            return Err(RagError::VoiceChannelForbidden);
        }

        let mut searches = Vec::new();
        if !query_dense.is_empty() {
            searches.push(format_dense_search_item(
                &self.config.dense_field,
                query_dense,
                top_k,
            ));
        }
        if !query_sparse.is_empty() {
            searches.push(format_sparse_search_item(
                &self.config.sparse_field,
                query_sparse,
                top_k,
            ));
        }
        if searches.is_empty() {
            return Ok(Vec::new());
        }

        let k = if rrf_k <= 0.0 { 60.0 } else { rrf_k };
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, k);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn build_hybrid_search_body(
        &self,
        kb_id: &str,
        search_items: &[String],
        limit: usize,
        rrf_k: f32,
    ) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.collection_name(kb_id));
        out.push_str(",\"search\":[");
        for (i, item) in search_items.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(item);
        }
        out.push_str("],\"rerank\":{\"strategy\":\"rrf\",\"params\":{\"k\":");
        push_json_f32(&mut out, rrf_k);
        out.push_str("}},\"limit\":");
        out.push_str(&limit.to_string());
        out.push_str(
            ",\"outputFields\":[\"chunk_id\",\"parent_id\",\"contextualized_text\",\"raw_text\",\"doc_id\",\"doc_title\",\"page_number\",\"paragraph_start\",\"paragraph_end\",\"section_heading\"]}",
        );
        out
    }
}

impl MilvusHybridStore for MilvusHttpHybridStore {
    fn upsert_chunks(
        &self,
        kb_id: &str,
        parents: &[ParentChunk],
        children: &[IndexedChildChunk],
    ) -> Result<usize, RagError> {
        if !parents.is_empty() {
            let mut out = String::with_capacity(256 + parents.len() * 128);
            out.push_str("{\"dbName\":");
            push_json_string(&mut out, &self.config.db_name);
            out.push_str(",\"collectionName\":");
            push_json_string(&mut out, &self.parent_collection_name(kb_id));
            out.push_str(",\"data\":[");
            for (i, p) in parents.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"parent_id\":");
                push_json_string(&mut out, &p.parent_id);
                out.push_str(",\"doc_id\":");
                push_json_string(&mut out, &p.doc_id);
                out.push_str(",\"text\":");
                push_json_string(&mut out, &p.text);
                out.push_str(",\"doc_title\":");
                push_json_string(&mut out, &p.anchor.doc_title);
                out.push_str(",\"page_number\":");
                out.push_str(&p.anchor.page_number.to_string());
                out.push_str(",\"paragraph_start\":");
                out.push_str(&p.anchor.paragraph_start.to_string());
                out.push_str(",\"paragraph_end\":");
                out.push_str(&p.anchor.paragraph_end.to_string());
                if let Some(ref h) = p.anchor.section_heading {
                    out.push_str(",\"section_heading\":");
                    push_json_string(&mut out, h);
                }
                out.push('}');
            }
            out.push_str("]}");
            let _ = self.post_milvus_json("/v2/vectordb/entities/upsert", out)?;
        }

        if children.is_empty() {
            return Ok(0);
        }

        let mut out = String::with_capacity(256 + children.len() * 256);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.collection_name(kb_id));
        out.push_str(",\"data\":[");
        for (i, item) in children.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let c = &item.chunk;
            out.push_str("{\"chunk_id\":");
            push_json_string(&mut out, &c.chunk_id);
            out.push_str(",\"parent_id\":");
            push_json_string(&mut out, &c.parent_id);
            out.push_str(",\"contextualized_text\":");
            push_json_string(&mut out, &c.contextualized_text);
            out.push_str(",\"raw_text\":");
            push_json_string(&mut out, &c.raw_text);
            out.push_str(",\"doc_id\":");
            push_json_string(&mut out, &c.anchor.doc_id);
            out.push_str(",\"doc_title\":");
            push_json_string(&mut out, &c.anchor.doc_title);
            out.push_str(",\"page_number\":");
            out.push_str(&c.anchor.page_number.to_string());
            out.push_str(",\"paragraph_start\":");
            out.push_str(&c.anchor.paragraph_start.to_string());
            out.push_str(",\"paragraph_end\":");
            push_json_string_or_u32(&mut out, c.anchor.paragraph_end);
            if let Some(ref h) = c.anchor.section_heading {
                out.push_str(",\"section_heading\":");
                push_json_string(&mut out, h);
            }
            out.push(',');
            push_json_string(&mut out, &self.config.dense_field);
            out.push(':');
            push_f32_array(&mut out, &item.dense_vector);
            out.push(',');
            push_json_string(&mut out, &self.config.sparse_field);
            out.push(':');
            push_sparse_object(&mut out, &item.sparse_vector);
            out.push('}');
        }
        out.push_str("]}");

        let _ = self.post_milvus_json("/v2/vectordb/entities/upsert", out)?;
        Ok(children.len())
    }

    fn search_dense(
        &self,
        kb_id: &str,
        query_dense: &[f32],
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError> {
        if query_dense.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let searches = vec![format_dense_search_item(
            &self.config.dense_field,
            query_dense,
            top_k,
        )];
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, 60.0);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn search_sparse(
        &self,
        kb_id: &str,
        query_sparse: &SparseVector,
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError> {
        if query_sparse.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let searches = vec![format_sparse_search_item(
            &self.config.sparse_field,
            query_sparse,
            top_k,
        )];
        let body = self.build_hybrid_search_body(kb_id, &searches, top_k, 60.0);
        let parsed = self.post_milvus_json("/v2/vectordb/entities/hybrid_search", body)?;
        parse_milvus_vector_hits(&parsed)
    }

    fn get_parents(
        &self,
        kb_id: &str,
        parent_ids: &[String],
    ) -> Result<HashMap<String, ParentChunk>, RagError> {
        if parent_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = String::with_capacity(192);
        out.push_str("{\"dbName\":");
        push_json_string(&mut out, &self.config.db_name);
        out.push_str(",\"collectionName\":");
        push_json_string(&mut out, &self.parent_collection_name(kb_id));
        out.push_str(",\"id\":[");
        for (i, pid) in parent_ids.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, pid);
        }
        out.push_str(
            "],\"outputFields\":[\"parent_id\",\"doc_id\",\"text\",\"doc_title\",\"page_number\",\"paragraph_start\",\"paragraph_end\",\"section_heading\"]}",
        );

        let parsed = self.post_milvus_json("/v2/vectordb/entities/get", out)?;
        let mut map = HashMap::new();
        if let Some(root) = parsed.as_object() {
            if let Some(items) = obj_get(root, "data").and_then(JsonValue::as_array) {
                for item in items {
                    if let Some(obj) = item.as_object() {
                        let parent_id = match obj_get_str(obj, "parent_id") {
                            Some(s) => s.to_string(),
                            None => continue,
                        };
                        let doc_id = obj_get_str(obj, "doc_id").unwrap_or("").to_string();
                        let text = obj_get_str(obj, "text").unwrap_or("").to_string();
                        let doc_title = obj_get_str(obj, "doc_title").unwrap_or("").to_string();
                        let page_number = obj_get_u64(obj, "page_number").unwrap_or(1) as u32;
                        let paragraph_start =
                            obj_get_u64(obj, "paragraph_start").unwrap_or(1) as u32;
                        let paragraph_end =
                            obj_get_u64(obj, "paragraph_end").unwrap_or(paragraph_start as u64)
                                as u32;
                        let section_heading =
                            obj_get_str(obj, "section_heading").map(|s| s.to_string());

                        map.insert(
                            parent_id.clone(),
                            ParentChunk {
                                parent_id,
                                doc_id: doc_id.clone(),
                                text,
                                anchor: SourceAnchor {
                                    doc_id,
                                    doc_title,
                                    page_number,
                                    paragraph_start,
                                    paragraph_end,
                                    section_heading,
                                },
                            },
                        );
                    }
                }
            }
        }
        Ok(map)
    }
}

fn format_dense_search_item(field: &str, query_dense: &[f32], limit: usize) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"data\":[");
    push_f32_array(&mut out, query_dense);
    out.push_str("],\"annsField\":");
    push_json_string(&mut out, field);
    out.push_str(",\"limit\":");
    out.push_str(&limit.to_string());
    out.push_str(",\"metricType\":\"COSINE\"}");
    out
}

fn format_sparse_search_item(field: &str, query_sparse: &SparseVector, limit: usize) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"data\":[");
    push_sparse_object(&mut out, query_sparse);
    out.push_str("],\"annsField\":");
    push_json_string(&mut out, field);
    out.push_str(",\"limit\":");
    out.push_str(&limit.to_string());
    out.push_str(",\"metricType\":\"IP\"}");
    out
}

fn parse_milvus_vector_hits(parsed: &JsonValue) -> Result<Vec<VectorHit>, RagError> {
    let root = parsed
        .as_object()
        .ok_or_else(|| RagError::VectorStoreFailed(String::from("Milvus response not an object")))?;
    let data = match obj_get(root, "data").and_then(JsonValue::as_array) {
        Some(arr) => arr,
        None => return Ok(Vec::new()),
    };

    let mut hits = Vec::with_capacity(data.len());
    for entry in data {
        let obj = match entry.as_object() {
            Some(o) => o,
            None => continue,
        };
        let chunk_id = match obj_get_str(obj, "chunk_id").or_else(|| obj_get_str(obj, "id")) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let parent_id = obj_get_str(obj, "parent_id").unwrap_or("").to_string();
        let contextualized_text = obj_get_str(obj, "contextualized_text")
            .unwrap_or("")
            .to_string();
        let raw_text = obj_get_str(obj, "raw_text").unwrap_or("").to_string();
        let score = obj_get_f32(obj, "distance")
            .or_else(|| obj_get_f32(obj, "score"))
            .unwrap_or(0.0);
        let doc_id = obj_get_str(obj, "doc_id").unwrap_or("").to_string();
        let doc_title = obj_get_str(obj, "doc_title").unwrap_or("").to_string();
        let page_number = obj_get_u64(obj, "page_number").unwrap_or(1) as u32;
        let paragraph_start = obj_get_u64(obj, "paragraph_start").unwrap_or(1) as u32;
        let paragraph_end =
            obj_get_u64(obj, "paragraph_end").unwrap_or(paragraph_start as u64) as u32;
        let section_heading = obj_get_str(obj, "section_heading").map(|s| s.to_string());

        hits.push(VectorHit {
            chunk_id,
            parent_id,
            contextualized_text,
            raw_text,
            score,
            anchor: SourceAnchor {
                doc_id,
                doc_title,
                page_number,
                paragraph_start,
                paragraph_end,
                section_heading,
            },
        });
    }
    Ok(hits)
}
