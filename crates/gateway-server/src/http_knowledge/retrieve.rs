//! Knowledge base retrieval (`POST /api/knowledge/retrieve`), SSE status stream
//! (`GET /api/knowledge/events`), and unified OpenAI-compatible embedding resolver with fallback.

use std::env;

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::parse_pg_uid;
use crate::infra::milvus_v2::MilvusV2Client;
use crate::infra::rabbitmq_worker::{DEFAULT_EMBEDDING_DIM, DEFAULT_MILVUS_KB_COLLECTION};
use crate::json::{json_string, parse_json};
use crate::llm::UpstreamChatTarget;
use crate::modules::knowledge_pg;
use crate::pg::{pg_decode_bytea, pg_quote, PgClient};

const EMBEDDING_BATCH_SIZE: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedEmbeddingEndpoint {
    base_url: String,
    api_key: String,
    model: String,
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_embedding_from_pg(pg: &PgClient, model_hint: &str) -> Option<ResolvedEmbeddingEndpoint> {
    let hint = model_hint.trim();
    let hint_clause = if hint.is_empty() {
        "m.kind = 'embedding'".to_string()
    } else {
        let q = pg_quote(hint);
        format!(
            "(m.kind = 'embedding' OR m.id = {q} OR m.upstream_name = {q})"
        )
    };
    let order_clause = if hint.is_empty() {
        "m.updated_at DESC".to_string()
    } else {
        let q = pg_quote(hint);
        format!(
            "CASE WHEN m.id = {q} OR m.upstream_name = {q} THEN 0 ELSE 1 END ASC, m.updated_at DESC"
        )
    };
    let sql = format!(
        "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
         FROM model_catalog.models m \
         JOIN model_catalog.platforms p ON p.id = m.platform_id \
         WHERE m.enabled = true AND {hint_clause} \
         ORDER BY {order_clause} LIMIT 5"
    );
    let rows = pg.query(&sql).ok()?;
    let secret = env_non_empty("APP_SECRET_KEY");
    let key_ver = env_non_empty("APP_SECRET_KEY_VERSION")
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(1);
    let cipher = secret.as_deref().map(|s| StdCipherEngine::new(key_ver, s.as_bytes()));

    for row in rows {
        let upstream_model = row.get_str("upstream_name");
        if upstream_model.trim().is_empty() {
            continue;
        }
        let provider = row.get_str("provider");
        let raw_base = row.get_str("base_url");
        let base_url = if !raw_base.trim().is_empty() {
            raw_base.trim().to_string()
        } else {
            UpstreamChatTarget::default_base_url_for(&provider).to_string()
        };
        if base_url.is_empty() {
            continue;
        }
        let api_key = row
            .get("api_key_ciphertext")
            .and_then(pg_decode_bytea)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .filter(|ct| !ct.is_empty())
            .and_then(|ct| {
                cipher.as_ref().and_then(|c| {
                    c.decrypt_reversible(&ct)
                        .ok()
                        .and_then(|(_, plain)| String::from_utf8(plain).ok())
                })
            })
            .unwrap_or_default();

        let is_local = provider.eq_ignore_ascii_case("ollama")
            || base_url.contains("127.0.0.1")
            || base_url.contains("localhost");
        if api_key.trim().is_empty() && !is_local {
            continue;
        }
        return Some(ResolvedEmbeddingEndpoint {
            base_url,
            api_key,
            model: upstream_model,
        });
    }
    None
}

fn resolve_embedding_endpoint(
    pg: Option<&PgClient>,
    model_hint: &str,
) -> Option<ResolvedEmbeddingEndpoint> {
    let hint = model_hint.trim();
    if let Some(base_url) = env_non_empty("EMBEDDING_API_BASE") {
        let api_key = env_non_empty("EMBEDDING_API_KEY")
            .or_else(|| env_non_empty("DASHSCOPE_API_KEY"))
            .or_else(|| env_non_empty("OPENAI_API_KEY"))
            .unwrap_or_default();
        let model = env_non_empty("EMBEDDING_MODEL")
            .or_else(|| (!hint.is_empty()).then(|| hint.to_string()))
            .unwrap_or_else(|| "text-embedding-v3".to_string());
        return Some(ResolvedEmbeddingEndpoint {
            base_url,
            api_key,
            model,
        });
    }

    if let Some(pg_client) = pg {
        if let Some(ep) = resolve_embedding_from_pg(pg_client, hint) {
            return Some(ep);
        }
    }

    if let Some(api_key) = env_non_empty("DASHSCOPE_API_KEY") {
        let model = env_non_empty("EMBEDDING_MODEL")
            .or_else(|| (!hint.is_empty()).then(|| hint.to_string()))
            .unwrap_or_else(|| "text-embedding-v3".to_string());
        return Some(ResolvedEmbeddingEndpoint {
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            api_key,
            model,
        });
    }

    if let Some(api_key) = env_non_empty("OPENAI_API_KEY") {
        let model = env_non_empty("EMBEDDING_MODEL")
            .or_else(|| (!hint.is_empty()).then(|| hint.to_string()))
            .unwrap_or_else(|| "text-embedding-3-small".to_string());
        return Some(ResolvedEmbeddingEndpoint {
            base_url: "https://api.openai.com/v1".to_string(),
            api_key,
            model,
        });
    }

    None
}

/// Embed `texts` using a configured OpenAI-compatible embedding endpoint (env or PG `model_catalog`),
/// returning `(vectors, dimension)`. Falls back to deterministic hashed embeddings with a clear
/// stderr warning only when no real embedding endpoint is configured or the upstream call fails.
pub fn embed_texts_with_fallback(
    pg: Option<&PgClient>,
    model_hint: &str,
    texts: &[String],
) -> (Vec<Vec<f32>>, usize) {
    if texts.is_empty() {
        return (Vec::new(), DEFAULT_EMBEDDING_DIM);
    }

    if let Some(ep) = resolve_embedding_endpoint(pg, model_hint) {
        let client = MilvusV2Client::new("http://127.0.0.1:19530", None, None);
        let mut all_vectors: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
        let mut err_msg: Option<String> = None;

        for batch in texts.chunks(EMBEDDING_BATCH_SIZE) {
            match client.embed_texts_openai(&ep.base_url, &ep.api_key, &ep.model, batch) {
                Ok(vecs) => all_vectors.extend(vecs),
                Err(e) => {
                    err_msg = Some(e);
                    break;
                }
            }
        }

        if let Some(err) = err_msg {
            eprintln!(
                "[embedding] real embedding call failed (base_url={}, model={}): {}; falling back to deterministic {}d embedding",
                ep.base_url, ep.model, err, DEFAULT_EMBEDDING_DIM
            );
        } else if all_vectors.len() == texts.len() {
            let dim = all_vectors.first().map(|v| v.len()).unwrap_or(0);
            if dim > 0 && all_vectors.iter().all(|v| v.len() == dim) {
                return (all_vectors, dim);
            }
            eprintln!(
                "[embedding] invalid embedding dimensions from model={} (dim={}); falling back to deterministic {}d embedding",
                ep.model, dim, DEFAULT_EMBEDDING_DIM
            );
        }
    } else {
        eprintln!(
            "[embedding] no real embedding model/endpoint configured (hint='{}'); falling back to deterministic {}d embedding",
            model_hint.trim(),
            DEFAULT_EMBEDDING_DIM
        );
    }

    let fallback: Vec<Vec<f32>> = texts
        .iter()
        .map(|t| MilvusV2Client::deterministic_text_embedding(t, DEFAULT_EMBEDDING_DIM))
        .collect();
    (fallback, DEFAULT_EMBEDDING_DIM)
}

/// Format Redis Stream fields into a guaranteed non-empty JSON payload for `GET /api/knowledge/events`.
/// Prefers the unified `"data"` JSON field, and automatically converts legacy flat fields into JSON.
pub(crate) fn format_knowledge_sse_data(fields: &[(String, String)]) -> String {
    if let Some((_, data)) = fields
        .iter()
        .find(|(k, v)| k == "data" && !v.trim().is_empty())
    {
        return data.clone();
    }

    let mut obj = serde_json::Map::new();
    for (k, v) in fields {
        if k == "event" {
            continue;
        }
        if matches!(k.as_str(), "parent_chunks" | "child_chunks") {
            if let Ok(n) = v.trim().parse::<i64>() {
                obj.insert(k.clone(), serde_json::Value::from(n));
                continue;
            }
        }
        obj.insert(k.clone(), serde_json::Value::from(v.clone()));
    }
    serde_json::Value::Object(obj).to_string()
}

impl GatewayApp {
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
        let top_k = json.get_u64("top_k").unwrap_or(5).clamp(1, 20);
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
            let model_hint = knowledge_pg::list_bases(pg, uid)
                .ok()
                .and_then(|bases| {
                    bases
                        .into_iter()
                        .find(|b| kb_ids.iter().any(|id| id == &b.id))
                        .map(|b| b.embedding_model)
                })
                .unwrap_or_default();
            let (vecs, _dim) = embed_texts_with_fallback(Some(pg), &model_hint, &[query.to_string()]);
            if let Some(query_vec) = vecs.first() {
                if let Ok(milvus_hits) = milvus.search_chunks(
                    DEFAULT_MILVUS_KB_COLLECTION,
                    uid,
                    &kb_ids,
                    query_vec,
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
                    let data = format_knowledge_sse_data(&fields);
                    sse.push_str(&format!("id: {}\nevent: {}\ndata: {}\n\n", id, event_name, data));
                }
            }
        }
        HttpResponse::sse(200, sse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_knowledge_sse_data_prefers_unified_json_payload() {
        let payload = r#"{"kb_id":"kb1","doc_id":"d1","status":"ready","parent_chunks":2,"child_chunks":5}"#;
        let fields = vec![
            ("event".to_string(), "document_status".to_string()),
            ("data".to_string(), payload.to_string()),
        ];
        assert_eq!(format_knowledge_sse_data(&fields), payload);
    }

    #[test]
    fn test_format_knowledge_sse_data_assembles_legacy_flat_fields() {
        let fields = vec![
            ("event".to_string(), "knowledge_ingest".to_string()),
            ("kb_id".to_string(), "kb-9".to_string()),
            ("doc_id".to_string(), "doc-9".to_string()),
            ("file_name".to_string(), "guide.md".to_string()),
            ("status".to_string(), "ready".to_string()),
            ("parent_chunks".to_string(), "3".to_string()),
            ("child_chunks".to_string(), "12".to_string()),
        ];
        let out = format_knowledge_sse_data(&fields);
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(parsed["kb_id"], "kb-9");
        assert_eq!(parsed["doc_id"], "doc-9");
        assert_eq!(parsed["file_name"], "guide.md");
        assert_eq!(parsed["status"], "ready");
        assert_eq!(parsed["parent_chunks"], 3);
        assert_eq!(parsed["child_chunks"], 12);
        assert!(parsed.get("event").is_none());
    }
}
