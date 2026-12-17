//! Real hybrid retrieval (Milvus dense + PostgreSQL full-text/lexical RRF fusion)
//! and real upstream Reranker API client (DashScope & OpenAI/Jina/Cohere compatible).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::infra::ssrf::validate_outbound_url;
use crate::json::{json_string, parse_json};
use crate::llm::UpstreamChatTarget;
use crate::modules::knowledge_pg;
use crate::pg::{pg_decode_bytea, PgClient};

const RRF_K: f64 = 60.0;

#[derive(Debug, Clone)]
pub(crate) struct RetrievalCandidate {
    pub parent_id: String,
    pub kb_id: String,
    pub doc_id: String,
    pub file_name: String,
    pub section_path: Vec<String>,
    pub content: String,
    pub score: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct KbRetrievalOptions {
    pub embedding_model: String,
    pub hybrid_bm25: bool,
    pub rerank_enabled: bool,
    pub rerank_model: String,
}

impl Default for KbRetrievalOptions {
    fn default() -> Self {
        Self {
            embedding_model: String::new(),
            hybrid_bm25: true,
            rerank_enabled: false,
            rerank_model: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct RerankEndpoint {
    provider: String,
    base_url: String,
    api_key: String,
    model: String,
}

fn rerank_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

pub(crate) fn extract_kb_retrieval_options(
    bases: &[knowledge_pg::KnowledgeBaseRecord],
    kb_ids: &[String],
) -> KbRetrievalOptions {
    let Some(kb) = bases
        .iter()
        .find(|b| kb_ids.iter().any(|id| id == &b.id))
    else {
        return KbRetrievalOptions::default();
    };
    let parsed = parse_json(&kb.config_json).ok();
    let hybrid_bm25 = parsed
        .as_ref()
        .and_then(|v| v.get_bool("hybrid_bm25"))
        .unwrap_or(true);
    let rerank_enabled = parsed
        .as_ref()
        .and_then(|v| v.get_bool("rerank_enabled"))
        .unwrap_or(kb.rerank_model.as_deref().is_some_and(|s| !s.trim().is_empty()));
    let rerank_model = parsed
        .as_ref()
        .and_then(|v| v.get_str("rerank_model"))
        .or(kb.rerank_model.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();
    KbRetrievalOptions {
        embedding_model: kb.embedding_model.trim().to_string(),
        hybrid_bm25,
        rerank_enabled,
        rerank_model,
    }
}

/// Tokenize a multilingual (Chinese/English) query into distinct search terms for lexical scoring.
pub(crate) fn extract_query_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    let mut ascii_buf = String::new();
    let mut cjk_chars: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        if buf.len() >= 2 {
            let t = buf.to_ascii_lowercase();
            if seen.insert(t.clone()) {
                out.push(t);
            }
        }
        buf.clear();
    };
    let flush_cjk = |chars: &mut Vec<char>, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        if chars.len() == 1 {
            let s = chars[0].to_string();
            if seen.insert(s.clone()) {
                out.push(s);
            }
        } else if chars.len() >= 2 {
            for win in chars.windows(2) {
                let bi: String = win.iter().collect();
                if seen.insert(bi.clone()) {
                    out.push(bi);
                }
            }
        }
        chars.clear();
    };

    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            flush_cjk(&mut cjk_chars, &mut terms, &mut seen);
            ascii_buf.push(ch);
        } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            flush_ascii(&mut ascii_buf, &mut terms, &mut seen);
            cjk_chars.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut terms, &mut seen);
            flush_cjk(&mut cjk_chars, &mut terms, &mut seen);
        }
    }
    flush_ascii(&mut ascii_buf, &mut terms, &mut seen);
    flush_cjk(&mut cjk_chars, &mut terms, &mut seen);
    terms.truncate(16);
    terms
}

/// Computes a real lexical term-coverage + TF score (0.0..=1.0) instead of a synthetic rank formula.
pub(crate) fn compute_lexical_bm25_score(content: &str, query: &str, terms: &[String]) -> f64 {
    let content_lc = content.to_lowercase();
    if content_lc.is_empty() {
        return 0.0;
    }
    let query_lc = query.trim().to_lowercase();
    let exact_phrase_bonus = if query_lc.len() >= 2 && content_lc.contains(&query_lc) {
        0.35
    } else {
        0.0
    };
    if terms.is_empty() {
        return exact_phrase_bonus;
    }
    let doc_len = (content_lc.chars().count() as f64).max(1.0);
    let avg_dl = 500.0;
    let k1 = 1.2;
    let b = 0.75;
    let mut matched = 0usize;
    let mut bm25_sum = 0.0f64;
    for term in terms {
        let tf = content_lc.matches(term.as_str()).count() as f64;
        if tf > 0.0 {
            matched += 1;
            let num = tf * (k1 + 1.0);
            let den = tf + k1 * (1.0 - b + b * (doc_len / avg_dl));
            bm25_sum += num / den;
        }
    }
    if matched == 0 && exact_phrase_bonus == 0.0 {
        return 0.0;
    }
    let coverage = matched as f64 / terms.len() as f64;
    let norm_tf = (bm25_sum / (terms.len() as f64 * (k1 + 1.0))).min(1.0);
    (0.55 * coverage + 0.45 * norm_tf + exact_phrase_bonus).clamp(0.0, 1.0)
}

/// Real PostgreSQL lexical/full-text recall using `ts_rank_cd` + BM25-like term scoring.
pub(crate) async fn search_pg_lexical_candidates(
    pg: &PgClient,
    uid: i64,
    kb_ids: &[String],
    query: &str,
    limit: usize,
) -> Vec<RetrievalCandidate> {
    let terms = extract_query_terms(query);
    let like_patterns: Vec<String> = if terms.is_empty() {
        vec![format!(
            "%{}%",
            query
                .trim()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )]
    } else {
        terms
            .iter()
            .take(8)
            .map(|t| {
                format!(
                    "%{}%",
                    t.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            })
            .collect()
    };
    let fetch_limit = (limit.max(5) * 4).min(80) as i64;
    let rows = match pg
        .query_params(
            "SELECT pc.id::text AS parent_id, d.kb_id::text AS kb_id, pc.doc_id::text AS doc_id, \
             d.file_name, pc.section_path::text AS section_path, pc.content, \
             ts_rank_cd(to_tsvector('simple', pc.content), plainto_tsquery('simple', $4))::float8 AS ts_rank \
             FROM knowledge.parent_chunks pc \
             JOIN knowledge.documents d ON d.id = pc.doc_id \
             WHERE d.user_id = $1 AND d.enabled = true AND d.kb_id::text = ANY($2) \
             AND (pc.content ILIKE ANY($3) OR to_tsvector('simple', pc.content) @@ plainto_tsquery('simple', $4)) \
             ORDER BY ts_rank DESC, pc.chunk_index ASC LIMIT $5",
            &[&uid, &kb_ids, &like_patterns, &query, &fetch_limit],
        )
        .await
    {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    let mut scored: Vec<RetrievalCandidate> = rows
        .iter()
        .filter_map(|r| {
            let content = r.get_str("content");
            let ts_rank = r.get_f64("ts_rank").unwrap_or(0.0).max(0.0);
            let bm25 = compute_lexical_bm25_score(&content, query, &terms);
            let combined = (bm25 + (ts_rank * 0.4).min(0.35)).clamp(0.0, 1.0);
            if combined <= 0.0 {
                return None;
            }
            Some(RetrievalCandidate {
                parent_id: r.get_str("parent_id"),
                kb_id: r.get_str("kb_id"),
                doc_id: r.get_str("doc_id"),
                file_name: r.get_str("file_name"),
                section_path: knowledge_pg::parse_pg_text_array(&r.get_str("section_path")),
                content,
                score: combined,
            })
        })
        .collect();

    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    scored.truncate(limit);
    scored
}

/// Fuse dense vector candidates and lexical BM25 candidates via Reciprocal Rank Fusion (RRF).
pub(crate) fn fuse_candidates_rrf(
    dense: Vec<RetrievalCandidate>,
    lexical: Vec<RetrievalCandidate>,
    limit: usize,
) -> Vec<RetrievalCandidate> {
    if dense.is_empty() {
        return lexical.into_iter().take(limit).collect();
    }
    if lexical.is_empty() {
        return dense.into_iter().take(limit).collect();
    }
    let mut map: HashMap<String, (RetrievalCandidate, f64)> = HashMap::new();
    for (rank, cand) in dense.into_iter().enumerate() {
        let key = format!("{}:{}", cand.doc_id, cand.parent_id);
        let contrib = 1.0 / (RRF_K + (rank as f64) + 1.0);
        map.entry(key)
            .and_modify(|(_, s)| *s += contrib)
            .or_insert((cand, contrib));
    }
    for (rank, cand) in lexical.into_iter().enumerate() {
        let key = format!("{}:{}", cand.doc_id, cand.parent_id);
        let contrib = 1.0 / (RRF_K + (rank as f64) + 1.0);
        map.entry(key)
            .and_modify(|(existing, s)| {
                *s += contrib;
                if existing.section_path.is_empty() && !cand.section_path.is_empty() {
                    existing.section_path = cand.section_path.clone();
                }
            })
            .or_insert((cand, contrib));
    }
    let mut merged: Vec<RetrievalCandidate> = map
        .into_values()
        .map(|(mut c, rrf)| {
            // Normalize RRF score to an intuitive 0..1 range (max theoretical 2/(61) ~= 0.0328)
            c.score = (rrf * (RRF_K + 1.0) / 2.0).clamp(0.0, 1.0);
            c
        })
        .collect();
    merged.sort_by(|a, b| b.score.total_cmp(&a.score));
    merged.truncate(limit);
    merged
}

async fn resolve_rerank_endpoint(
    pg: &PgClient,
    user_id: i64,
    model_hint: &str,
) -> Option<RerankEndpoint> {
    let hint = model_hint.trim();
    let rows = if hint.is_empty() {
        pg.query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.role_bindings rb \
             JOIN model_catalog.models m ON m.id = rb.model_id \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE rb.user_id = $1 AND rb.role = 'rerank' AND m.enabled = true \
             LIMIT 1",
            &[&user_id],
        )
        .await
        .ok()?
    } else {
        pg.query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.models m \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE m.user_id = $1 AND m.enabled = true \
               AND (m.kind = 'rerank' OR m.id = $2 OR m.upstream_name = $2) \
             ORDER BY CASE WHEN m.id = $2 OR m.upstream_name = $2 THEN 0 ELSE 1 END ASC, \
               m.updated_at DESC LIMIT 3",
            &[&user_id, &hint],
        )
        .await
        .ok()?
    };
    let secret = std::env::var("APP_SECRET_KEY")
        .or_else(|_| std::env::var("MODEL_API_KEY_ENCRYPTION_SECRET"))
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let key_ver: u16 = std::env::var("ACTIVE_KEY_VERSION")
        .ok()
        .and_then(|s| s.trim().trim_start_matches('v').parse().ok())
        .unwrap_or(1);
    let cipher = StdCipherEngine::new(key_ver, secret.as_bytes());
    let allow_ollama = std::env::var("ALLOW_LOCAL_OLLAMA")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    for row in rows {
        let model = row.get_str("upstream_name").trim().to_string();
        if model.is_empty() {
            continue;
        }
        let provider = row.get_str("provider").trim().to_ascii_lowercase();
        let raw_base = row.get_str("base_url").trim().to_string();
        let base_url = if raw_base.is_empty() {
            UpstreamChatTarget::default_base_url_for(&provider).to_string()
        } else {
            raw_base
        };
        if validate_outbound_url(&base_url, allow_ollama).is_err() {
            continue;
        }
        let api_key = row
            .get("api_key_ciphertext")
            .and_then(pg_decode_bytea)
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|ct| cipher.decrypt_reversible(&ct).ok())
            .and_then(|(_, plain)| String::from_utf8(plain).ok())
            .unwrap_or_default()
            .trim()
            .to_string();
        if api_key.is_empty() && provider != "ollama" {
            continue;
        }
        return Some(RerankEndpoint {
            provider,
            base_url,
            api_key,
            model,
        });
    }
    None
}

fn build_rerank_request(ep: &RerankEndpoint, query: &str, docs: &[String], top_n: usize) -> (String, String) {
    let base = ep.base_url.trim_end_matches('/');
    let docs_json: Vec<String> = docs.iter().map(|d| json_string(d)).collect();
    if ep.provider == "dashscope" || base.contains("dashscope.aliyuncs.com") {
        let url = "https://dashscope.aliyuncs.com/api/v1/services/rerank/text-rerank/text-rerank".to_string();
        let body = format!(
            r#"{{"model":{},"input":{{"query":{},"documents":[{}]}},"parameters":{{"top_n":{},"return_documents":false}}}}"#,
            json_string(&ep.model),
            json_string(query),
            docs_json.join(","),
            top_n,
        );
        (url, body)
    } else {
        let url = if base.ends_with("/rerank") {
            base.to_string()
        } else {
            format!("{}/rerank", base)
        };
        let body = format!(
            r#"{{"model":{},"query":{},"documents":[{}],"top_n":{}}}"#,
            json_string(&ep.model),
            json_string(query),
            docs_json.join(","),
            top_n,
        );
        (url, body)
    }
}

/// Calls the user's configured upstream Reranker model when enabled.
/// Returns `Ok(reranked)` on success; logs and preserves RRF order if unconfigured or unreachable.
pub(crate) async fn maybe_rerank_candidates(
    pg: &PgClient,
    uid: i64,
    query: &str,
    opts: &KbRetrievalOptions,
    mut candidates: Vec<RetrievalCandidate>,
    top_k: usize,
) -> Vec<RetrievalCandidate> {
    if !opts.rerank_enabled || candidates.len() <= 1 {
        candidates.truncate(top_k);
        return candidates;
    }
    let Some(ep) = resolve_rerank_endpoint(pg, uid, &opts.rerank_model).await else {
        candidates.truncate(top_k);
        return candidates;
    };
    let docs: Vec<String> = candidates
        .iter()
        .map(|c| c.content.chars().take(1800).collect())
        .collect();
    let (url, body) = build_rerank_request(&ep, query, &docs, top_k.min(candidates.len()));
    let mut req = rerank_http_client()
        .post(&url)
        .header("Content-Type", "application/json")
        .body(body);
    if !ep.api_key.is_empty() {
        req = req.header("Authorization", format!("Bearer {}", ep.api_key));
    }
    let resp = match req.send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            eprintln!("[knowledge-rerank] upstream HTTP {} for model={}", r.status(), ep.model);
            candidates.truncate(top_k);
            return candidates;
        }
        Err(err) => {
            eprintln!("[knowledge-rerank] request failed for model={}: {}", ep.model, err);
            candidates.truncate(top_k);
            return candidates;
        }
    };
    let raw = match resp.text().await {
        Ok(t) => t,
        Err(_) => {
            candidates.truncate(top_k);
            return candidates;
        }
    };
    let parsed = match parse_json(&raw) {
        Ok(v) => v,
        Err(_) => {
            candidates.truncate(top_k);
            return candidates;
        }
    };
    let results = parsed
        .get("output")
        .and_then(|o| o.get("results"))
        .and_then(|v| v.as_array())
        .or_else(|| parsed.get("results").and_then(|v| v.as_array()));
    let Some(items) = results else {
        candidates.truncate(top_k);
        return candidates;
    };

    let mut reranked = Vec::with_capacity(items.len());
    let mut used = HashSet::new();
    for item in items {
        let Some(idx) = item.get_u64("index").map(|n| n as usize) else {
            continue;
        };
        if idx >= candidates.len() || !used.insert(idx) {
            continue;
        }
        let mut c = candidates[idx].clone();
        if let Some(score) = item.get_f64("relevance_score").or_else(|| item.get_f64("score")) {
            c.score = score;
        }
        reranked.push(c);
    }
    if reranked.is_empty() {
        candidates.truncate(top_k);
        return candidates;
    }
    reranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    reranked.truncate(top_k);
    reranked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_bm25_scores_relevant_content_higher_than_irrelevant() {
        let terms = extract_query_terms("Rust gateway Redis Streams");
        let hi = compute_lexical_bm25_score(
            "Rust gateway server uses Redis Streams for SSE resume.",
            "Rust gateway Redis Streams",
            &terms,
        );
        let lo = compute_lexical_bm25_score(
            "Unrelated recipe about baking bread and apples.",
            "Rust gateway Redis Streams",
            &terms,
        );
        assert!(hi > 0.5, "expected strong lexical match, got {hi}");
        assert_eq!(lo, 0.0);
    }

    #[test]
    fn rrf_fusion_boosts_documents_present_in_both_dense_and_lexical() {
        let c = |doc: &str, pid: &str, score: f64| RetrievalCandidate {
            parent_id: pid.to_string(),
            kb_id: "kb1".to_string(),
            doc_id: doc.to_string(),
            file_name: "a.md".to_string(),
            section_path: vec![],
            content: "body".to_string(),
            score,
        };
        let dense = vec![c("d1", "p1", 0.9), c("d2", "p2", 0.85)];
        let lexical = vec![c("d2", "p2", 0.8), c("d3", "p3", 0.7)];
        let fused = fuse_candidates_rrf(dense, lexical, 3);
        assert_eq!(fused[0].doc_id, "d2", "overlap doc should rank first via RRF");
        assert!(fused[0].score > fused[1].score);
    }
}
