//! Knowledge retrieval guards & query expansion:
//! - Enforces `knowledge.documents.enabled = true` on Milvus dense vector hits before RRF/rerank.
//! - Optional LLM-based `query_expansion` when the user has bound a `query_expansion` chat model.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::llm::UpstreamChatTarget;
use crate::pg::{pg_decode_bytea, PgClient};

use super::RetrievalCandidate;

fn expansion_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

/// Pure filter applying the PG-verified `doc_id -> file_name` allowlist (`enabled = true AND status = 'ready'`).
pub(crate) fn apply_enabled_doc_filter(
    candidates: Vec<RetrievalCandidate>,
    enabled_ready_map: &HashMap<String, String>,
) -> Vec<RetrievalCandidate> {
    candidates
        .into_iter()
        .filter_map(|mut c| {
            let fname = enabled_ready_map.get(c.doc_id.trim())?;
            if c.file_name.is_empty() && !fname.is_empty() {
                c.file_name = fname.clone();
            }
            Some(c)
        })
        .collect()
}

/// Returns `true` only when the knowledge base explicitly opted into `multi_query` expansion
/// and the query is non-empty and within safe prompt length bounds.
pub(crate) fn should_run_query_expansion(query_strategy: &str, query: &str) -> bool {
    let trimmed = query.trim();
    query_strategy.trim().eq_ignore_ascii_case("multi_query")
        && !trimmed.is_empty()
        && trimmed.chars().count() <= 600
}

/// Filters Milvus dense retrieval candidates against PostgreSQL `knowledge.documents` so
/// disabled (`enabled = false`), non-ready (`status <> 'ready'`), or deleted documents are NEVER
/// returned or fed into RRF/LLM, and populates `file_name` in a single batched query.
pub(crate) async fn filter_enabled_dense_candidates(
    pg: &PgClient,
    uid: i64,
    candidates: Vec<RetrievalCandidate>,
) -> Vec<RetrievalCandidate> {
    if candidates.is_empty() {
        return candidates;
    }
    let mut doc_ids: Vec<String> = candidates
        .iter()
        .map(|c| c.doc_id.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    doc_ids.sort();
    doc_ids.dedup();
    if doc_ids.is_empty() {
        return Vec::new();
    }
    let rows = match pg
        .query_params(
            "SELECT id::text AS id, file_name \
             FROM knowledge.documents \
             WHERE user_id = $1 AND enabled = true AND status = 'ready' AND id::text = ANY($2)",
            &[&uid, &doc_ids],
        )
        .await
    {
        Ok(r) => r,
        Err(err) => {
            eprintln!("[knowledge-filter] failed to verify enabled ready docs for uid={uid}: {err}");
            return Vec::new();
        }
    };
    let enabled_map: HashMap<String, String> = rows
        .into_iter()
        .map(|r| (r.get_str("id"), r.get_str("file_name")))
        .collect();
    apply_enabled_doc_filter(candidates, &enabled_map)
}

/// Expands a retrieval query using the user's bound `query_expansion` chat model ONLY when
/// `query_strategy == "multi_query"`. Preserves the original query on timeout or absence.
pub(crate) async fn maybe_expand_retrieval_query(
    pg: &PgClient,
    uid: i64,
    app_secret_key: &str,
    active_key_version: u16,
    query_strategy: &str,
    query: &str,
) -> String {
    let trimmed = query.trim();
    if !should_run_query_expansion(query_strategy, trimmed) {
        return trimmed.to_string();
    }
    let rows = match pg
        .query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.role_bindings rb \
             JOIN model_catalog.models m ON m.id = rb.model_id \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE rb.user_id = $1 AND m.user_id = $1 AND p.user_id = $1 \
               AND rb.role = 'query_expansion' AND m.enabled = true \
             LIMIT 1",
            &[&uid],
        )
        .await
    {
        Ok(r) if !r.is_empty() => r,
        _ => return trimmed.to_string(),
    };
    let row = &rows[0];
    let model = row.get_str("upstream_name");
    let raw_base = row.get_str("base_url");
    let provider = row.get_str("provider");
    let base_url = if !raw_base.trim().is_empty() {
        raw_base.trim().to_string()
    } else {
        UpstreamChatTarget::default_base_url_for(&provider).to_string()
    };
    if model.trim().is_empty() || base_url.is_empty() {
        return trimmed.to_string();
    }
    let cipher = StdCipherEngine::new(active_key_version, app_secret_key.as_bytes());
    let api_key = row
        .get("api_key_ciphertext")
        .and_then(pg_decode_bytea)
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|ct| !ct.is_empty())
        .and_then(|ct| {
            cipher
                .decrypt_reversible(&ct)
                .ok()
                .and_then(|(_, p)| String::from_utf8(p).ok())
        })
        .unwrap_or_default();
    let is_local = provider.eq_ignore_ascii_case("ollama")
        || base_url.contains("127.0.0.1")
        || base_url.contains("localhost");
    if api_key.trim().is_empty() && !is_local {
        return trimmed.to_string();
    }

    let base = base_url.trim_end_matches('/');
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    let Some(expansion_prompt) = crate::domains::console::http::resolve_system_prompt_value(
        Some(pg),
        &["query_expansion"],
    )
    .await
    else {
        return trimmed.to_string();
    };
    let body = serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "max_tokens": 96,
        "messages": [
            {
                "role": "system",
                "content": expansion_prompt
            },
            { "role": "user", "content": trimmed }
        ]
    });
    let mut req = expansion_http_client().post(&url).json(&body);
    if !api_key.trim().is_empty() {
        req = req.header("authorization", format!("Bearer {}", api_key.trim()));
    }
    let Ok(resp) = req.send().await else {
        return trimmed.to_string();
    };
    if !resp.status().is_success() {
        return trimmed.to_string();
    }
    let Ok(text) = resp.text().await else {
        return trimmed.to_string();
    };
    let extra = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/choices/0/message/content")
                .and_then(|c| c.as_str())
                .map(|s| s.replace('\n', " ").trim().to_string())
        })
        .filter(|s| !s.is_empty());
    match extra {
        Some(keywords) => {
            let capped: String = keywords.chars().take(160).collect();
            format!("{trimmed} {capped}")
        }
        None => trimmed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_run_query_expansion_honors_kb_query_strategy_flag() {
        assert!(!should_run_query_expansion("single", "如何配置 Redis Streams"));
        assert!(!should_run_query_expansion("", "如何配置 Redis Streams"));
        assert!(should_run_query_expansion("multi_query", "如何配置 Redis Streams"));
        assert!(!should_run_query_expansion("multi_query", "   "));
        let too_long = "a".repeat(601);
        assert!(!should_run_query_expansion("multi_query", &too_long));
    }

    #[test]
    fn apply_enabled_doc_filter_drops_disabled_or_unready_docs_and_backfills_file_name() {
        let mk = |doc_id: &str, fname: &str| RetrievalCandidate {
            parent_id: format!("p-{doc_id}"),
            kb_id: "kb-1".to_string(),
            doc_id: doc_id.to_string(),
            file_name: fname.to_string(),
            section_path: vec![],
            content: "body".to_string(),
            score: 0.9,
        };
        let mut allowed = HashMap::new();
        allowed.insert("doc-ready".to_string(), "spec.md".to_string());

        let filtered = apply_enabled_doc_filter(
            vec![
                mk("doc-ready", ""),
                mk("doc-disabled", "old.md"),
                mk("doc-processing", "wip.pdf"),
            ],
            &allowed,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].doc_id, "doc-ready");
        assert_eq!(filtered[0].file_name, "spec.md");
    }
}
