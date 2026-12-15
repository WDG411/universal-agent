//! Knowledge base retrieval (`POST /api/knowledge/retrieve`, `POST /api/knowledge/bases/{kb_id}/search`),
//! SSE status stream (`GET /api/knowledge/events`), and real OpenAI-compatible embedding resolver.

use std::env;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::parse_pg_uid;
use crate::infra::rabbitmq_worker::DEFAULT_MILVUS_KB_COLLECTION;
use crate::json::{json_string, parse_json};
use crate::llm::UpstreamChatTarget;
use crate::modules::knowledge_pg;
use crate::pg::{pg_decode_bytea, PgClient};

const EMBEDDING_BATCH_SIZE: usize = 10;
const EMBEDDING_HTTP_TIMEOUT_SECS: u64 = 30;

fn embedding_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(EMBEDDING_HTTP_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

async fn call_openai_embeddings(
    base_url: &str,
    api_key: &str,
    model: &str,
    texts: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let trimmed = base_url.trim().trim_end_matches('/');
    let url = if trimmed.ends_with("/embeddings") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/embeddings")
    } else {
        format!("{trimmed}/v1/embeddings")
    };

    let body = serde_json::json!({
        "model": model,
        "input": texts,
    });
    let mut req = embedding_http_client()
        .post(&url)
        .header("content-type", "application/json")
        .json(&body);
    if !api_key.trim().is_empty() {
        req = req.header("authorization", format!("Bearer {}", api_key.trim()));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("embeddings request to {url} failed: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!("embeddings API {url} returned HTTP {status}: {text}"));
    }

    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid embeddings JSON response: {e}"))?;
    let data = parsed
        .get("data")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "embeddings response missing `data` array".to_string())?;

    let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
    for (fallback_idx, item) in data.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(serde_json::Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(fallback_idx);
        let emb = item
            .get("embedding")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("embedding item {idx} missing `embedding` array"))?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0) as f32)
            .collect::<Vec<f32>>();
        indexed.push((idx, emb));
    }
    indexed.sort_by_key(|(idx, _)| *idx);

    let vectors: Vec<Vec<f32>> = indexed.into_iter().map(|(_, v)| v).collect();
    if vectors.len() != texts.len() {
        return Err(format!(
            "embeddings count mismatch: expected {}, got {}",
            texts.len(),
            vectors.len()
        ));
    }
    Ok(vectors)
}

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

async fn resolve_embedding_from_pg(
    pg: &PgClient,
    user_id: i64,
    model_hint: &str,
) -> Option<ResolvedEmbeddingEndpoint> {
    let hint = model_hint.trim();
    let rows = if hint.is_empty() {
        pg.query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.models m \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE m.enabled = true AND m.user_id = $1 AND p.user_id = $1 AND m.kind = 'embedding' \
             ORDER BY m.updated_at DESC LIMIT 5",
            &[&user_id],
        )
        .await
        .ok()?
    } else {
        pg.query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.models m \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE m.enabled = true AND m.user_id = $1 AND p.user_id = $1 \
               AND (m.kind = 'embedding' OR m.id = $2 OR m.upstream_name = $2) \
             ORDER BY CASE WHEN m.id = $2 OR m.upstream_name = $2 THEN 0 ELSE 1 END ASC, m.updated_at DESC LIMIT 5",
            &[&user_id, &hint],
        )
        .await
        .ok()?
    };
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

async fn resolve_embedding_endpoint(
    pg: Option<&PgClient>,
    user_id: i64,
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
        if let Some(ep) = resolve_embedding_from_pg(pg_client, user_id, hint).await {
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
/// returning `Ok((vectors, dimension))`. Returns `Err(...)` honestly when no real embedding endpoint
/// is configured or the upstream call fails — never falls back to deterministic hash fake vectors.
pub async fn embed_texts_real(
    pg: Option<&PgClient>,
    user_id: i64,
    model_hint: &str,
    texts: &[String],
) -> Result<(Vec<Vec<f32>>, usize), String> {
    if texts.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let ep = resolve_embedding_endpoint(pg, user_id, model_hint).await.ok_or_else(|| {
        format!(
            "未配置可用的 Embedding 模型或向量化端点 (hint='{}')",
            model_hint.trim()
        )
    })?;

    let mut all_vectors: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
    for batch in texts.chunks(EMBEDDING_BATCH_SIZE) {
        let vecs = call_openai_embeddings(&ep.base_url, &ep.api_key, &ep.model, batch).await?;
        all_vectors.extend(vecs);
    }

    if all_vectors.len() != texts.len() {
        return Err(format!(
            "embedding count mismatch from model={}: expected {}, got {}",
            ep.model,
            texts.len(),
            all_vectors.len()
        ));
    }
    let dim = all_vectors.first().map(|v| v.len()).unwrap_or(0);
    if dim == 0 || !all_vectors.iter().all(|v| v.len() == dim) {
        return Err(format!(
            "invalid embedding dimensions from model={} (dim={})",
            ep.model, dim
        ));
    }
    Ok((all_vectors, dim))
}

/// Legacy compatibility shim kept solely for `http_knowledge::embed_texts_with_fallback` re-export.
/// Delegates strictly to [`embed_texts_real`] and returns empty vectors on error (zero fake vectors).
pub async fn embed_texts_with_fallback(
    pg: Option<&PgClient>,
    user_id: i64,
    model_hint: &str,
    texts: &[String],
) -> (Vec<Vec<f32>>, usize) {
    match embed_texts_real(pg, user_id, model_hint, texts).await {
        Ok(res) => res,
        Err(err) => {
            eprintln!("[embedding] real embedding failed (no fake fallback): {err}");
            (Vec::new(), 0)
        }
    }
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
    pub(crate) async fn embed_texts_real(
        pg: Option<&PgClient>,
        user_id: i64,
        model_hint: &str,
        texts: &[String],
    ) -> Result<(Vec<Vec<f32>>, usize), String> {
        embed_texts_real(pg, user_id, model_hint, texts).await
    }

    async fn search_knowledge_hits(
        &self,
        pg: &PgClient,
        uid: i64,
        kb_ids: &[String],
        query: &str,
        top_k: u64,
    ) -> Vec<String> {
        // Prefer Milvus v2 vector similarity search when configured and real embeddings succeed.
        if let Some(ref milvus) = self.milvus_v2 {
            let model_hint = knowledge_pg::list_bases(pg, uid)
                .await
                .ok()
                .and_then(|bases| {
                    bases
                        .into_iter()
                        .find(|b| kb_ids.iter().any(|id| id == &b.id))
                        .map(|b| b.embedding_model)
                })
                .unwrap_or_default();
            match embed_texts_real(Some(pg), uid, &model_hint, &[query.to_string()]).await {
                Ok((vecs, _dim)) => {
                    if let Some(query_vec) = vecs.first().filter(|v| !v.is_empty()) {
                        if let Ok(milvus_hits) = milvus
                            .search_chunks(
                                DEFAULT_MILVUS_KB_COLLECTION,
                                uid,
                                kb_ids,
                                query_vec,
                                top_k as usize,
                            )
                            .await
                        {
                            if !milvus_hits.is_empty() {
                                let mut out = Vec::with_capacity(milvus_hits.len());
                                for h in &milvus_hits {
                                    let file_name = Self::fetch_owned_document(pg, uid, &h.doc_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|d| d.file_name)
                                        .unwrap_or_default();
                                    out.push(format!(
                                        r#"{{"parent_id":{},"kb_id":{},"doc_id":{},"file_name":{},"section_path":[],"content":{},"score":{:.4}}}"#,
                                        json_string(&h.parent_id),
                                        json_string(&h.kb_id),
                                        json_string(&h.doc_id),
                                        json_string(&file_name),
                                        json_string(&h.chunk_text),
                                        h.score,
                                    ));
                                }
                                return out;
                            }
                        }
                    }
                }
                Err(err) => {
                    eprintln!(
                        "[knowledge-retrieve] real embedding failed (hint='{}'): {}; degrading to PG full-text search",
                        model_hint, err
                    );
                }
            }
        }
        let like_pattern = format!(
            "%{}%",
            query
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let top_k_i64 = top_k as i64;
        let rows = match pg
            .query_params(
                "SELECT pc.id::text AS parent_id, d.kb_id::text AS kb_id, pc.doc_id::text AS doc_id, \
                 d.file_name, pc.section_path::text AS section_path, pc.content \
                 FROM knowledge.parent_chunks pc \
                 JOIN knowledge.documents d ON d.id = pc.doc_id \
                 WHERE d.user_id = $1 AND d.enabled = true AND d.kb_id::text = ANY($2) \
                 AND pc.content ILIKE $3 \
                 ORDER BY pc.chunk_index ASC LIMIT $4",
                &[&uid, &kb_ids, &like_pattern, &top_k_i64],
            )
            .await
        {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        rows.iter()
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
            .collect()
    }

    pub(crate) async fn handle_knowledge_retrieve(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
        let hits = self
            .search_knowledge_hits(pg, uid, &kb_ids, query, top_k)
            .await;
        HttpResponse::json(200, format!("[{}]", hits.join(",")))
    }

    pub(crate) async fn handle_knowledge_base_search(
        &self,
        req: &HttpRequest,
        kb_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let started = Instant::now();
        let parsed = parse_json(&req.body).ok();
        let query = parsed
            .as_ref()
            .and_then(|j| j.get_str("query"))
            .unwrap_or("")
            .trim()
            .to_string();
        let top_k = parsed
            .as_ref()
            .and_then(|j| j.get_u64("top_k"))
            .unwrap_or(5)
            .clamp(1, 20);

        let hits = if !query.is_empty() && !kb_id.trim().is_empty() {
            match (self.pg.as_ref(), parse_pg_uid(&principal.user_id)) {
                (Some(pg), Ok(uid)) => {
                    self.search_knowledge_hits(pg, uid, &[kb_id.to_string()], &query, top_k)
                        .await
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let elapsed_ms = started.elapsed().as_millis();
        HttpResponse::json(
            200,
            format!(
                r#"{{"query":{},"kb_id":{},"elapsed_ms":{},"hits":[{}]}}"#,
                json_string(&query),
                json_string(kb_id),
                elapsed_ms,
                hits.join(","),
            ),
        )
    }

    pub(crate) async fn handle_knowledge_events_sse(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let mut sse = String::from("event: ready\ndata: {\"status\":\"connected\"}\n\n");
        if let Some(ref redis) = self.redis_pool {
            let stream_key = format!("stream:knowledge:{}", principal.user_id);
            let after_id = req.header("last-event-id");
            if let Ok(events) = redis.xrange_raw(&stream_key, after_id, 50).await {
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
