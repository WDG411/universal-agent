//! Production async Milvus v2 REST API client (`/v2/vectordb/...`) using `reqwest::Client`
//! with multi-tenant collection management, vector search, OpenAI-compatible embeddings,
//! and a deterministic L2-normalized n-gram embedding fallback.

use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::crypto::sha256;
use crate::mq::MilvusClient;

const DEFAULT_TIMEOUT_SECS: u64 = 15;

/// A document chunk record stored in Milvus.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MilvusChunkRecord {
    pub id: String,
    pub user_id: i64,
    pub kb_id: String,
    pub doc_id: String,
    pub parent_id: String,
    pub chunk_text: String,
    pub dense_vector: Vec<f32>,
}

/// A vector similarity search result returned by Milvus.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MilvusSearchHit {
    pub id: String,
    pub user_id: i64,
    pub kb_id: String,
    pub doc_id: String,
    pub parent_id: String,
    pub chunk_text: String,
    pub score: f32,
}

/// Production Milvus v2 REST client backed by a persistent async `reqwest::Client` pool.
#[derive(Clone)]
pub struct MilvusV2Client {
    http: Client,
    api_endpoint: String,
    health_endpoint: String,
    token: Option<String>,
}

impl MilvusV2Client {
    /// Create a new `MilvusV2Client`.
    ///
    /// If `api_endpoint` ends with `:9091`, the API endpoint is automatically normalized to
    /// `:19530` while preserving the `:9091` endpoint as `health_endpoint` (unless an explicit
    /// `health_endpoint` override is provided).
    pub fn new(
        api_endpoint: impl Into<String>,
        health_endpoint: Option<String>,
        token: Option<String>,
    ) -> Self {
        let raw_api = normalize_url(&api_endpoint.into());
        let (normalized_api, default_health) = if let Some(prefix) = raw_api.strip_suffix(":9091") {
            (format!("{}:19530", prefix), raw_api.clone())
        } else if let Some(prefix) = raw_api.strip_suffix(":19530") {
            (raw_api.clone(), format!("{}:9091", prefix))
        } else {
            (raw_api.clone(), raw_api.clone())
        };

        let resolved_health = health_endpoint
            .map(|h| normalize_url(&h))
            .filter(|h| !h.is_empty())
            .unwrap_or(default_health);

        let cleaned_token = token.and_then(|t| {
            let trimmed = t.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });

        let http = Client::builder()
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            http,
            api_endpoint: normalized_api,
            health_endpoint: resolved_health,
            token: cleaned_token,
        }
    }

    /// Ensure the collection exists with the standard multi-tenant chunk schema,
    /// AUTOINDEX COSINE index on `dense_vector`, and is loaded into memory.
    pub async fn ensure_collection(&self, collection: &str, dim: usize) -> Result<(), String> {
        if collection.trim().is_empty() {
            return Err("milvus collection name must not be empty".to_string());
        }
        if dim == 0 {
            return Err("milvus vector dimension must be greater than 0".to_string());
        }

        let has_resp = self
            .post_json(
                "/v2/vectordb/collections/has",
                &json!({ "collectionName": collection }),
            )
            .await?;
        let exists = has_resp
            .get("data")
            .and_then(|d| d.get("has"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if exists {
            return Ok(());
        }

        let create_body = json!({
            "collectionName": collection,
            "schema": {
                "autoId": false,
                "enableDynamicField": false,
                "fields": [
                    {
                        "fieldName": "id",
                        "dataType": "VarChar",
                        "isPrimary": true,
                        "elementTypeParams": { "max_length": "128" }
                    },
                    {
                        "fieldName": "user_id",
                        "dataType": "Int64"
                    },
                    {
                        "fieldName": "kb_id",
                        "dataType": "VarChar",
                        "elementTypeParams": { "max_length": "128" }
                    },
                    {
                        "fieldName": "doc_id",
                        "dataType": "VarChar",
                        "elementTypeParams": { "max_length": "128" }
                    },
                    {
                        "fieldName": "parent_id",
                        "dataType": "VarChar",
                        "elementTypeParams": { "max_length": "128" }
                    },
                    {
                        "fieldName": "chunk_text",
                        "dataType": "VarChar",
                        "elementTypeParams": { "max_length": "4096" }
                    },
                    {
                        "fieldName": "dense_vector",
                        "dataType": "FloatVector",
                        "elementTypeParams": { "dim": dim.to_string() }
                    }
                ]
            },
            "indexParams": [
                {
                    "fieldName": "dense_vector",
                    "indexName": "idx_dense_vector",
                    "metricType": "COSINE",
                    "indexType": "AUTOINDEX"
                }
            ]
        });

        self.post_json("/v2/vectordb/collections/create", &create_body)
            .await?;
        self.post_json(
            "/v2/vectordb/collections/load",
            &json!({ "collectionName": collection }),
        )
        .await?;
        Ok(())
    }

    /// Upsert document chunk records into `collection`.
    pub async fn upsert_chunks(
        &self,
        collection: &str,
        records: &[MilvusChunkRecord],
    ) -> Result<usize, String> {
        if records.is_empty() {
            return Ok(0);
        }
        let body = json!({
            "collectionName": collection,
            "data": records,
        });
        let resp = self
            .post_json("/v2/vectordb/entities/upsert", &body)
            .await?;
        let count = resp
            .get("data")
            .and_then(|d| d.get("upsertCount"))
            .and_then(Value::as_u64)
            .map(|c| c as usize)
            .unwrap_or(records.len());
        Ok(count)
    }

    /// Perform multi-tenant vector search filtered strictly by `user_id` and `kb_ids`.
    pub async fn search_chunks(
        &self,
        collection: &str,
        user_id: i64,
        kb_ids: &[String],
        query_vector: &[f32],
        top_k: usize,
    ) -> Result<Vec<MilvusSearchHit>, String> {
        if top_k == 0 || query_vector.is_empty() || kb_ids.is_empty() {
            return Ok(Vec::new());
        }

        let quoted_kbs: Vec<String> = kb_ids
            .iter()
            .map(|kb| format!("\"{}\"", escape_milvus_str(kb)))
            .collect();
        let filter = format!("user_id == {} && kb_id in [{}]", user_id, quoted_kbs.join(", "));

        let body = json!({
            "collectionName": collection,
            "annsField": "dense_vector",
            "data": [query_vector],
            "limit": top_k,
            "filter": filter,
            "outputFields": ["id", "user_id", "kb_id", "doc_id", "parent_id", "chunk_text"],
            "searchParams": {
                "metricType": "COSINE"
            }
        });

        let resp = self
            .post_json("/v2/vectordb/entities/search", &body)
            .await?;
        let rows = resp
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut hits = Vec::with_capacity(rows.len());
        for row in rows {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let hit_user_id = row
                .get("user_id")
                .and_then(Value::as_i64)
                .unwrap_or(user_id);
            let kb_id = row
                .get("kb_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let doc_id = row
                .get("doc_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let parent_id = row
                .get("parent_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let chunk_text = row
                .get("chunk_text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let score = row
                .get("distance")
                .and_then(Value::as_f64)
                .or_else(|| row.get("score").and_then(Value::as_f64))
                .unwrap_or(0.0) as f32;

            hits.push(MilvusSearchHit {
                id,
                user_id: hit_user_id,
                kb_id,
                doc_id,
                parent_id,
                chunk_text,
                score,
            });
        }
        Ok(hits)
    }

    /// Delete entities matching an arbitrary Milvus filter expression.
    pub async fn delete_by_filter(&self, collection: &str, filter: &str) -> Result<usize, String> {
        if filter.trim().is_empty() {
            return Err("milvus delete filter must not be empty".to_string());
        }
        let body = json!({
            "collectionName": collection,
            "filter": filter,
        });
        let resp = self
            .post_json("/v2/vectordb/entities/delete", &body)
            .await?;
        let count = resp
            .get("data")
            .and_then(|d| d.get("deleteCount"))
            .and_then(Value::as_u64)
            .map(|c| c as usize)
            .unwrap_or(0);
        Ok(count)
    }

    /// Delete all chunks belonging to a specific document ID.
    pub async fn delete_by_doc_id(&self, collection: &str, doc_id: &str) -> Result<usize, String> {
        let filter = format!("doc_id == \"{}\"", escape_milvus_str(doc_id));
        self.delete_by_filter(collection, &filter).await
    }

    /// Delete all chunks belonging to a specific knowledge base ID.
    pub async fn delete_by_kb_id(&self, collection: &str, kb_id: &str) -> Result<usize, String> {
        let filter = format!("kb_id == \"{}\"", escape_milvus_str(kb_id));
        self.delete_by_filter(collection, &filter).await
    }

    /// Associated helper forwarding to [`deterministic_text_embedding`].
    pub fn deterministic_text_embedding(text: &str, dim: usize) -> Vec<f32> {
        deterministic_text_embedding(text, dim)
    }

    /// Generate dense embeddings via an OpenAI / DashScope-compatible `/v1/embeddings` API.
    pub async fn embed_texts_openai(
        &self,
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
            format!("{}/embeddings", trimmed)
        } else {
            format!("{}/v1/embeddings", trimmed)
        };

        let body = json!({
            "model": model,
            "input": texts,
        });

        let mut req = self
            .http
            .post(&url)
            .header("content-type", "application/json")
            .json(&body);
        if !api_key.trim().is_empty() {
            req = req.header("authorization", format!("Bearer {}", api_key.trim()));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("embeddings request to {} failed: {}", url, e))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(format!(
                "embeddings API {} returned status {}: {}",
                url, status, text
            ));
        }

        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| format!("invalid embeddings JSON response: {}", e))?;
        let data = parsed
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| "embeddings response missing `data` array".to_string())?;

        let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
        for (fallback_idx, item) in data.iter().enumerate() {
            let idx = item
                .get("index")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(fallback_idx);
            let emb = item
                .get("embedding")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("embedding item {} missing `embedding` array", idx))?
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

    /// Delete entities by primary ID list asynchronously.
    pub async fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        let quoted: Vec<String> = ids
            .iter()
            .map(|id| format!("\"{}\"", escape_milvus_str(id)))
            .collect();
        let filter = format!("id in [{}]", quoted.join(", "));
        let body = json!({
            "collectionName": collection,
            "filter": filter,
        });
        let resp = self
            .post_json("/v2/vectordb/entities/delete", &body)
            .await?;
        let count = resp
            .get("data")
            .and_then(|d| d.get("deleteCount"))
            .and_then(Value::as_u64)
            .map(|c| c as usize)
            .unwrap_or(ids.len());
        Ok(count)
    }

    /// Probe `/healthz` asynchronously.
    pub async fn health_check(&self) -> Result<(), String> {
        let url = format!("{}/healthz", self.health_endpoint);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("milvus health check failed ({}): {}", url, e))?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(format!(
                "milvus health check returned status {}: {}",
                status, body
            ))
        }
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        let url = format!("{}{}", self.api_endpoint, path);
        let mut req = self
            .http
            .post(&url)
            .header("content-type", "application/json")
            .json(body);

        if let Some(ref token) = self.token {
            req = req.header("authorization", format!("Bearer {}", token));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("milvus POST {} failed: {}", url, e))?;
        let status = resp.status().as_u16();
        let raw = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(format!(
                "milvus POST {} returned HTTP {}: {}",
                path, status, raw
            ));
        }

        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("milvus POST {} invalid JSON: {}", path, e))?;
        if let Some(code) = parsed.get("code").and_then(Value::as_i64) {
            if code != 0 {
                let msg = parsed
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown milvus error");
                return Err(format!(
                    "milvus POST {} error code={}: {}",
                    path, code, msg
                ));
            }
        }
        Ok(parsed)
    }
}

#[async_trait::async_trait]
impl MilvusClient for MilvusV2Client {
    async fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String> {
        MilvusV2Client::delete_entities(self, collection, ids).await
    }

    async fn health_check(&self) -> Result<(), String> {
        MilvusV2Client::health_check(self).await
    }
}

/// Resolve a configured OpenAI-compatible embedding endpoint (env or PG `model_catalog`)
/// and embed `texts`, returning `(vectors, dimension)` with deterministic fallback.
pub async fn embed_texts_with_fallback(
    pg: Option<&crate::pg::PgClient>,
    user_id: i64,
    model_hint: &str,
    texts: &[String],
) -> (Vec<Vec<f32>>, usize) {
    crate::http_knowledge::embed_texts_with_fallback(pg, user_id, model_hint, texts).await
}

/// Deterministic L2-normalized hashed n-gram text embedding fallback.
///
/// Produces consistent unit-length vectors for both Latin and CJK text when no upstream
/// embedding API key is configured, ensuring local ingest and cosine search work out of the box.
pub fn deterministic_text_embedding(text: &str, dim: usize) -> Vec<f32> {
    if dim == 0 {
        return Vec::new();
    }
    let mut vec = vec![0.0f32; dim];

    let normalized: String = text.trim().to_lowercase();
    if normalized.is_empty() {
        vec[0] = 1.0;
        return vec;
    }

    let mut add_feature = |prefix: &str, token: &str, weight: f32| {
        let mut buf = Vec::with_capacity(prefix.len() + 1 + token.len());
        buf.extend_from_slice(prefix.as_bytes());
        buf.push(b':');
        buf.extend_from_slice(token.as_bytes());
        let digest = sha256(&buf);
        let idx_raw = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) as usize;
        let sign = if (digest[4] & 1) == 0 { 1.0f32 } else { -1.0f32 };
        vec[idx_raw % dim] += sign * weight;
    };

    // Word-level tokens
    for word in normalized.split(|c: char| !c.is_alphanumeric()) {
        if !word.is_empty() {
            add_feature("w", word, 2.0);
        }
    }

    // Character unigrams, bigrams, and trigrams (strong CJK + subword recall)
    let chars: Vec<char> = normalized.chars().filter(|c| !c.is_whitespace()).collect();
    for i in 0..chars.len() {
        let mut s = String::new();
        s.push(chars[i]);
        add_feature("c1", &s, 0.5);
        if i + 1 < chars.len() {
            s.push(chars[i + 1]);
            add_feature("c2", &s, 1.0);
        }
        if i + 2 < chars.len() {
            s.push(chars[i + 2]);
            add_feature("c3", &s, 1.5);
        }
    }

    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    if norm_sq > 0.0 {
        let inv = 1.0 / norm_sq.sqrt();
        for v in &mut vec {
            *v *= inv;
        }
    } else {
        vec[0] = 1.0;
    }
    vec
}

fn normalize_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    }
}

fn escape_milvus_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_endpoint_port_normalization() {
        let client = MilvusV2Client::new("http://127.0.0.1:9091", None, None);
        assert_eq!(client.api_endpoint, "http://127.0.0.1:19530");
        assert_eq!(client.health_endpoint, "http://127.0.0.1:9091");

        let client2 = MilvusV2Client::new("127.0.0.1:19530/", None, Some("root:Milvus".into()));
        assert_eq!(client2.api_endpoint, "http://127.0.0.1:19530");
        assert_eq!(client2.health_endpoint, "http://127.0.0.1:9091");
        assert_eq!(client2.token.as_deref(), Some("root:Milvus"));
    }

    #[test]
    fn test_deterministic_embedding_properties() {
        let v1 = deterministic_text_embedding("Rust Milvus 向量检索测试", 128);
        let v2 = deterministic_text_embedding("Rust Milvus 向量检索测试", 128);
        let v3 = deterministic_text_embedding("Completely unrelated cooking recipe", 128);

        assert_eq!(v1.len(), 128);
        assert_eq!(v1, v2);

        let norm: f32 = v1.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);

        let sim_same: f32 = v1.iter().zip(v2.iter()).map(|(a, b)| a * b).sum();
        let sim_diff: f32 = v1.iter().zip(v3.iter()).map(|(a, b)| a * b).sum();
        assert!(sim_same > 0.999);
        assert!(sim_same > sim_diff);
    }
}
