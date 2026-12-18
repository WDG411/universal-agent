//! Enriched hybrid RAG retrieval (`file_name` + `section_path`), `KnowledgeSource[]` JSON
//! formatting, and LLM intent-router response parsing for chat turns.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::http::GatewayApp;
use crate::http_knowledge::{
    extract_kb_retrieval_options, filter_enabled_dense_candidates, fuse_candidates_rrf,
    maybe_expand_retrieval_query, maybe_rerank_candidates, search_pg_lexical_candidates,
    RetrievalCandidate,
};
use crate::modules::knowledge_pg;
use crate::pg::PgClient;

/// Parsed result of running the admin-configured `router` prompt against the router LLM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouterDecision {
    pub route: &'static str, // "chitchat" | "normal"
    pub title: Option<String>,
}

/// Parses the LLM response from the admin-configured `router` prompt.
pub(crate) fn parse_router_decision(raw: &str) -> Option<RouterDecision> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = if let Some(rest) = trimmed.strip_prefix("```") {
        let body = rest
            .strip_prefix("json")
            .or_else(|| rest.strip_prefix("JSON"))
            .unwrap_or(rest)
            .trim_start_matches(['\r', '\n']);
        body.strip_suffix("```").unwrap_or(body).trim()
    } else {
        trimmed
    };

    if let Ok(val) = serde_json::from_str::<Value>(cleaned) {
        let route_raw = val
            .get("route")
            .or_else(|| val.get("branch"))
            .or_else(|| val.get("intent"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let route = match route_raw.as_str() {
            "chitchat" | "casual" | "chat" => "chitchat",
            "normal" | "task" | "rag" => "normal",
            _ => return None,
        };
        let title = val
            .get("title")
            .and_then(|v| v.as_str())
            .and_then(ai_runtime::context::sanitize_generated_title);
        return Some(RouterDecision { route, title });
    }

    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("chitchat") || lower.contains("\"chitchat\"") || lower == "闲聊" {
        return Some(RouterDecision {
            route: "chitchat",
            title: None,
        });
    }
    if lower.starts_with("normal") || lower.contains("\"normal\"") || lower == "正常" {
        return Some(RouterDecision {
            route: "normal",
            title: None,
        });
    }
    None
}

/// Performs unified hybrid RAG retrieval (Milvus dense + PG lexical + RRF + optional rerank)
/// and enriches every candidate with real `file_name` and `section_path` from PostgreSQL.
pub(crate) async fn retrieve_rag_candidates(
    app: &GatewayApp,
    pg: &PgClient,
    uid: i64,
    kb_ids: &[String],
    query: &str,
    top_k: usize,
) -> Vec<RetrievalCandidate> {
    if kb_ids.is_empty() || query.trim().is_empty() {
        return Vec::new();
    }
    let top_k_clamped = top_k.clamp(1, 8);
    let bases = knowledge_pg::list_bases(pg, uid).await.unwrap_or_default();
    let opts = extract_kb_retrieval_options(&bases, kb_ids);
    let effective_query = maybe_expand_retrieval_query(
        pg,
        uid,
        &app.config.app_secret_key,
        app.config.active_key_version,
        &opts.query_strategy,
        query,
    )
    .await;
    let recall_limit = if opts.rerank_enabled {
        (top_k_clamped * 3).clamp(top_k_clamped, 24)
    } else {
        top_k_clamped
    };

    let mut dense_candidates = Vec::new();
    if let Some(ref milvus) = app.milvus_v2 {
        match GatewayApp::embed_texts_real(
            Some(pg),
            uid,
            &opts.embedding_model,
            &[effective_query.clone()],
        )
        .await
        {
            Ok((vecs, _dim)) => {
                if let Some(query_vec) = vecs.into_iter().next().filter(|v| !v.is_empty()) {
                    match milvus
                        .search_chunks(
                            crate::infra::rabbitmq_worker::DEFAULT_MILVUS_KB_COLLECTION,
                            uid,
                            kb_ids,
                            &query_vec,
                            recall_limit.saturating_mul(2).max(recall_limit),
                        )
                        .await
                    {
                        Ok(hits) => {
                            for h in hits {
                                dense_candidates.push(RetrievalCandidate {
                                    parent_id: h.parent_id,
                                    kb_id: h.kb_id,
                                    doc_id: h.doc_id,
                                    file_name: String::new(),
                                    section_path: Vec::new(),
                                    content: h.chunk_text,
                                    score: h.score as f64,
                                });
                            }
                        }
                        Err(err) => {
                            eprintln!(
                                "[chat-rag] milvus search failed (dim={}): {err}",
                                query_vec.len()
                            );
                        }
                    }
                }
            }
            Err(err) => {
                eprintln!("[chat-rag] embedding failed, falling back to PG lexical RAG: {err}");
            }
        }
    }
    dense_candidates = filter_enabled_dense_candidates(pg, uid, dense_candidates).await;
    dense_candidates.truncate(recall_limit);

    let lexical_candidates = if opts.hybrid_bm25 || dense_candidates.is_empty() {
        search_pg_lexical_candidates(pg, uid, kb_ids, &effective_query, recall_limit).await
    } else {
        Vec::new()
    };

    let fused = fuse_candidates_rrf(dense_candidates, lexical_candidates, recall_limit);
    let mut final_hits = maybe_rerank_candidates(pg, uid, query, &opts, fused, top_k_clamped).await;
    enrich_rag_candidate_metadata(pg, uid, &mut final_hits).await;
    final_hits
}

/// Fills missing `file_name` and `section_path` on dense Milvus candidates from PostgreSQL
/// using at most two batched lookups instead of per-hit N+1 queries.
async fn enrich_rag_candidate_metadata(
    pg: &PgClient,
    uid: i64,
    hits: &mut [RetrievalCandidate],
) {
    let mut parent_id_set: HashSet<String> = HashSet::new();
    let mut doc_id_set: HashSet<String> = HashSet::new();
    for hit in hits.iter() {
        if !hit.file_name.is_empty() && !hit.section_path.is_empty() {
            continue;
        }
        if !hit.parent_id.is_empty() {
            parent_id_set.insert(hit.parent_id.clone());
        }
        if !hit.doc_id.is_empty() {
            doc_id_set.insert(hit.doc_id.clone());
        }
    }
    if parent_id_set.is_empty() && doc_id_set.is_empty() {
        return;
    }

    let parent_ids: Vec<String> = parent_id_set.into_iter().collect();
    let doc_ids: Vec<String> = doc_id_set.into_iter().collect();

    let parent_fut = async {
        if parent_ids.is_empty() {
            return Vec::new();
        }
        match pg
            .query_params(
                "SELECT p.id::text AS id, d.file_name, p.section_path::text AS section_path \
                 FROM knowledge.parent_chunks p \
                 JOIN knowledge.documents d ON d.id = p.doc_id \
                 WHERE p.id::text = ANY($1) AND d.user_id = $2",
                &[&parent_ids, &uid],
            )
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                eprintln!("[chat-rag] parent metadata batch lookup failed: {err}");
                Vec::new()
            }
        }
    };
    let doc_fut = async {
        if doc_ids.is_empty() {
            return Vec::new();
        }
        match pg
            .query_params(
                "SELECT id::text AS id, file_name \
                 FROM knowledge.documents \
                 WHERE id::text = ANY($1) AND user_id = $2",
                &[&doc_ids, &uid],
            )
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                eprintln!("[chat-rag] document name batch lookup failed: {err}");
                Vec::new()
            }
        }
    };
    let (parent_rows, doc_rows) = tokio::join!(parent_fut, doc_fut);

    let mut parent_meta: HashMap<String, (String, Vec<String>)> = HashMap::new();
    for row in &parent_rows {
        let id = row.get_str("id");
        if !id.is_empty() {
            let fname = row.get_str("file_name");
            let sec = knowledge_pg::parse_pg_text_array(&row.get_str("section_path"));
            parent_meta.insert(id, (fname, sec));
        }
    }
    let mut doc_names: HashMap<String, String> = HashMap::new();
    for row in &doc_rows {
        let id = row.get_str("id");
        if !id.is_empty() {
            doc_names.insert(id, row.get_str("file_name"));
        }
    }

    for hit in hits.iter_mut() {
        if let Some((fname, sec)) = parent_meta.get(&hit.parent_id) {
            if hit.file_name.is_empty() && !fname.is_empty() {
                hit.file_name = fname.clone();
            }
            if hit.section_path.is_empty() && !sec.is_empty() {
                hit.section_path = sec.clone();
            }
        }
        if hit.file_name.is_empty() {
            if let Some(fname) = doc_names.get(&hit.doc_id) {
                hit.file_name = fname.clone();
            }
        }
        if hit.file_name.is_empty() {
            hit.file_name = "知识库文档".to_string();
        }
    }
}

/// Serializes RAG hits into the exact `KnowledgeSource[]` JSON expected by Web & Android clients.
pub(crate) fn format_sources_json(hits: &[RetrievalCandidate]) -> String {
    let items: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "parent_id": h.parent_id,
                "kb_id": h.kb_id,
                "doc_id": h.doc_id,
                "file_name": if h.file_name.is_empty() { "知识库文档" } else { h.file_name.as_str() },
                "section_path": h.section_path,
                "content": h.content,
            })
        })
        .collect();
    Value::Array(items).to_string()
}

/// Formats RAG hits into a compact readable summary for `tool_result.output`.
pub(crate) fn format_rag_tool_output(hits: &[RetrievalCandidate]) -> String {
    if hits.is_empty() {
        return "未在当前知识库中检索到相关片段。".to_string();
    }
    let mut out = format!("共命中 {} 条知识库片段：\n", hits.len());
    for (idx, hit) in hits.iter().enumerate() {
        let title = if hit.file_name.is_empty() {
            "知识库文档"
        } else {
            hit.file_name.as_str()
        };
        let sec = if hit.section_path.is_empty() {
            String::new()
        } else {
            format!(" / {}", hit.section_path.join(" > "))
        };
        let snippet: String = hit.content.trim().chars().take(260).collect();
        out.push_str(&format!("[{}] {}{}\n{}\n", idx + 1, title, sec, snippet));
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_decision_parses_json_fenced_and_plain_text() {
        assert_eq!(
            parse_router_decision(r#"{"route":"chitchat","title":"日常问候"}"#),
            Some(RouterDecision {
                route: "chitchat",
                title: Some("日常问候".to_string()),
            })
        );
        assert_eq!(
            parse_router_decision("```json\n{\"route\":\"normal\",\"title\":\"周末旅行规划\"}\n```"),
            Some(RouterDecision {
                route: "normal",
                title: Some("周末旅行规划".to_string()),
            })
        );
        assert_eq!(
            parse_router_decision("normal"),
            Some(RouterDecision {
                route: "normal",
                title: None,
            })
        );
        assert_eq!(parse_router_decision(""), None);
    }

    #[test]
    fn rag_sources_preserve_commas_and_quotes_in_section_path_and_format_tool_output() {
        let parsed_sections =
            knowledge_pg::parse_pg_text_array(r#"{"第一章, 背景","1.2 \"权限\""}"#);
        assert_eq!(
            parsed_sections,
            vec!["第一章, 背景".to_string(), "1.2 \"权限\"".to_string()]
        );

        let hits = vec![RetrievalCandidate {
            parent_id: "p-1".to_string(),
            kb_id: "kb-1".to_string(),
            doc_id: "d-1".to_string(),
            file_name: "安全规范.md".to_string(),
            section_path: parsed_sections,
            content: "所有接口必须按 user_id 强隔离。".to_string(),
            score: 0.92,
        }];
        let sources_json = format_sources_json(&hits);
        let arr: Value = serde_json::from_str(&sources_json).expect("valid sources json");
        assert_eq!(arr[0]["file_name"], "安全规范.md");
        assert_eq!(arr[0]["section_path"][0], "第一章, 背景");
        assert_eq!(arr[0]["section_path"][1], "1.2 \"权限\"");

        let summary = format_rag_tool_output(&hits);
        assert!(summary.contains("共命中 1 条知识库片段"));
        assert!(summary.contains("安全规范.md / 第一章, 背景 > 1.2 \"权限\""));
        assert_eq!(format_rag_tool_output(&[]), "未在当前知识库中检索到相关片段。");
    }
}
