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

#[test]
fn rrf_deduplicates_duplicate_parent_chunks_and_matches_exact_formula() {
    let c = |doc: &str, pid: &str, score: f64| RetrievalCandidate {
        parent_id: pid.to_string(),
        kb_id: "kb1".to_string(),
        doc_id: doc.to_string(),
        file_name: "a.md".to_string(),
        section_path: vec![],
        content: "body".to_string(),
        score,
    };
    let dense = vec![
        c("d1", "p1", 0.95),
        c("d1", "p1", 0.94),
        c("d1", "p1", 0.93),
        c("d2", "p2", 0.80),
    ];
    let lexical = vec![c("d2", "p2", 0.90)];
    let fused = fuse_candidates_rrf(dense, lexical, 5);
    assert_eq!(fused.len(), 2);
    assert_eq!(fused[0].doc_id, "d2");
    assert_eq!(fused[1].doc_id, "d1");
    assert!((fused[1].score - 0.5).abs() < 1e-6);

    let dual_top = fuse_candidates_rrf(vec![c("d9", "p9", 0.9)], vec![c("d9", "p9", 0.8)], 5);
    assert!((dual_top[0].score - 1.0).abs() < 1e-6);
}

#[test]
fn extract_kb_retrieval_options_and_rerank_request_format() {
    let kb = knowledge_pg::KnowledgeBaseRecord {
        id: "kb-1".to_string(),
        user_id: 1,
        name: "Docs".to_string(),
        description: String::new(),
        embedding_model: "emb-base".to_string(),
        config_json: r#"{"embedding_model":"emb-cfg","hybrid_bm25":false,"rerank_enabled":true,"rerank_model":"gte-rerank","query_strategy":"multi_query","top_k":8}"#.to_string(),
        rerank_model: Some("gte-rerank".to_string()),
        created_at: 0,
        updated_at: 0,
    };
    let opts = extract_kb_retrieval_options(&[kb], &["kb-1".to_string()]);
    assert_eq!(opts.embedding_model, "emb-cfg");
    assert!(!opts.hybrid_bm25);
    assert!(opts.rerank_enabled);
    assert_eq!(opts.rerank_model, "gte-rerank");
    assert_eq!(opts.query_strategy, "multi_query");
    assert_eq!(opts.top_k, Some(8));

    let ds_ep = RerankEndpoint {
        provider: "dashscope".to_string(),
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
        api_key: "sk".to_string(),
        model: "gte-rerank".to_string(),
    };
    let (ds_url, ds_body) = build_rerank_request(&ds_ep, "q", &["doc1".to_string()], 3);
    assert!(ds_url.contains("text-rerank"));
    assert!(ds_body.contains("\"return_documents\":false"));

    let oa_ep = RerankEndpoint {
        provider: "openai".to_string(),
        base_url: "https://rerank.example.com/v1".to_string(),
        api_key: "sk".to_string(),
        model: "bge-reranker".to_string(),
    };
    let (oa_url, oa_body) = build_rerank_request(&oa_ep, "q", &["doc1".to_string()], 3);
    assert_eq!(oa_url, "https://rerank.example.com/v1/rerank");
    assert!(oa_body.contains("\"top_n\":3"));
}
