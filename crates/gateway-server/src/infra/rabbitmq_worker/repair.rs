//! Optional LLM-assisted Markdown repair step for `q.knowledge.ingest` using the admin-configured
//! `document_repair` prompt and optional user-bound `document_repair` chat model.

use std::time::Duration;

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::llm::UpstreamChatTarget;
use crate::pg::pg_decode_bytea;

use super::consumers::{resolve_worker_chat_llm, worker_llm_client, WorkerLlmEndpoint};
use super::WorkerDeps;

const MIN_REPAIR_RETENTION_RATIO: f64 = 0.45;
const MAX_REPAIR_RETENTION_RATIO: f64 = 1.85;

/// Guardrail from `docs/modules/05-knowledge.md`: accepts LLM-repaired Markdown only when its
/// character length stays within `[0.45x, 1.85x]` of the original text, rejecting both truncation
/// and hallucinated expansion.
pub(super) fn accept_repaired_markdown(raw_trimmed: &str, candidate: &str) -> Option<String> {
    let orig_len = raw_trimmed.chars().count();
    let cand_trimmed = candidate.trim();
    let cand_len = cand_trimmed.chars().count();
    if orig_len == 0 || cand_len == 0 {
        return None;
    }
    let ratio = cand_len as f64 / orig_len as f64;
    if (MIN_REPAIR_RETENTION_RATIO..=MAX_REPAIR_RETENTION_RATIO).contains(&ratio) {
        Some(cand_trimmed.to_string())
    } else {
        None
    }
}

pub(super) async fn maybe_repair_extracted_markdown(
    deps: &WorkerDeps,
    user_id: i64,
    is_binary: bool,
    raw_text: String,
) -> String {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 24_000 {
        return raw_text;
    }
    let Some(repair_prompt) = crate::domains::console::http::resolve_system_prompt_value(
        Some(&deps.pg),
        &["document_repair"],
    )
    .await
    else {
        return raw_text;
    };
    let bound_ep = resolve_role_bound_llm(deps, user_id, "document_repair").await;
    if !is_binary && bound_ep.is_none() {
        return raw_text;
    }
    let Some(ep) = (match bound_ep {
        Some(ep) => Some(ep),
        None => resolve_worker_chat_llm(deps, user_id).await,
    }) else {
        return raw_text;
    };
    let base = ep.base_url.trim().trim_end_matches('/');
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    let body = serde_json::json!({
        "model": ep.model,
        "temperature": 0.0,
        "max_tokens": 4096,
        "messages": [
            { "role": "system", "content": repair_prompt },
            { "role": "user", "content": raw_text }
        ]
    });
    let mut req = worker_llm_client()
        .post(&url)
        .timeout(Duration::from_secs(30))
        .json(&body);
    if !ep.api_key.trim().is_empty() {
        req = req.header("authorization", format!("Bearer {}", ep.api_key.trim()));
    }
    let Ok(resp) = req.send().await else {
        return raw_text;
    };
    if !resp.status().is_success() {
        return raw_text;
    }
    let Ok(text) = resp.text().await else {
        return raw_text;
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/choices/0/message/content")
                .and_then(|c| c.as_str())
                .and_then(|s| accept_repaired_markdown(trimmed, s))
        })
        .unwrap_or(raw_text)
}

async fn resolve_role_bound_llm(
    deps: &WorkerDeps,
    user_id: i64,
    role: &str,
) -> Option<WorkerLlmEndpoint> {
    let rows = deps
        .pg
        .query_params(
            "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
             FROM model_catalog.role_bindings rb \
             JOIN model_catalog.models m ON m.id = rb.model_id \
             JOIN model_catalog.platforms p ON p.id = m.platform_id \
             WHERE rb.user_id = $1 AND m.user_id = $1 AND p.user_id = $1 \
               AND rb.role = $2 AND m.enabled = true LIMIT 1",
            &[&user_id, &role],
        )
        .await
        .ok()?;
    let row = rows.first()?;
    let cipher = StdCipherEngine::new(
        deps.config.active_key_version,
        deps.config.app_secret_key.as_bytes(),
    );
    let model = row.get_str("upstream_name");
    let raw_base = row.get_str("base_url");
    let base_url = if !raw_base.trim().is_empty() {
        raw_base.trim().to_string()
    } else {
        UpstreamChatTarget::default_base_url_for(&row.get_str("provider")).to_string()
    };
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
    (!model.trim().is_empty() && !base_url.is_empty()).then_some(WorkerLlmEndpoint {
        base_url,
        api_key,
        model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_repaired_markdown_enforces_45_to_185_percent_guardrail() {
        let orig = "a".repeat(100);
        // 0.30x truncation rejected
        assert_eq!(accept_repaired_markdown(&orig, &"a".repeat(30)), None);
        // 0.44x rejected, 0.45x accepted
        assert_eq!(accept_repaired_markdown(&orig, &"a".repeat(44)), None);
        assert!(accept_repaired_markdown(&orig, &"a".repeat(45)).is_some());
        // 1.20x normal formatting accepted
        assert!(accept_repaired_markdown(&orig, &"a".repeat(120)).is_some());
        // 1.85x accepted, 1.86x and 2.10x hallucinated expansion rejected
        assert!(accept_repaired_markdown(&orig, &"a".repeat(185)).is_some());
        assert_eq!(accept_repaired_markdown(&orig, &"a".repeat(186)), None);
        assert_eq!(accept_repaired_markdown(&orig, &"a".repeat(210)), None);
        // Empty candidate or empty original rejected
        assert_eq!(accept_repaired_markdown(&orig, "   "), None);
        assert_eq!(accept_repaired_markdown("", "hello"), None);
    }
}
