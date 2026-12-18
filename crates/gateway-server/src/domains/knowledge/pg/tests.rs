use super::*;
use crate::crypto::StdCipherEngine;

#[test]
fn mineru_token_is_encrypted_via_sec01_and_never_plaintext_in_sql() {
    let cipher = StdCipherEngine::new(1, b"knowledge-test-master-key-32byte");
    let raw_token = "mineru_live_secret_token_987654";

    let ct_bytes = encrypt_mineru_token(&cipher, raw_token).expect("encrypt");
    let ct_str = String::from_utf8(ct_bytes.clone()).expect("utf8 ciphertext");
    assert!(ct_str.starts_with("sec01:v1:"));
    assert!(!ct_str.contains(raw_token));

    let encoded = encode_optional_mineru_token(&cipher, Some(raw_token))
        .expect("encode")
        .expect("some bytes");
    let encoded_str = String::from_utf8(encoded).expect("utf8");
    assert!(encoded_str.starts_with("sec01:v1:"));
    assert!(!encoded_str.contains(raw_token));
    assert!(UPSERT_USER_SETTINGS_SQL.contains("knowledge.user_settings"));
    assert!(UPSERT_USER_SETTINGS_SQL.contains("VALUES ($1, $2)"));

    let settings = KnowledgeUserSettingsRecord {
        user_id: 42,
        has_mineru_token: true,
        mineru_token_encrypted: Some(ct_str),
        created_at: 100,
        updated_at: 100,
    };
    assert_eq!(
        decrypt_mineru_token(&cipher, &settings).unwrap(),
        Some(raw_token.to_string())
    );

    let cleared = encode_optional_mineru_token(&cipher, Some("   ")).expect("clear");
    assert!(cleared.is_none());
}

#[test]
fn validates_base_inputs_and_enforces_user_id_scope_in_sql() {
    assert!(validate_create_base_inputs("   ", "", "", "{}").is_err());
    assert!(validate_create_base_inputs("Docs", "", "", "[1,2]").is_err());

    let (name, desc, emb, cfg) = validate_create_base_inputs(
        "Engineering Wiki",
        "Internal docs",
        "bge-m3",
        r#"{"top_k":6,"rerank_model":"bge-reranker"}"#,
    )
    .expect("valid create inputs");
    assert!(CREATE_BASE_SQL.contains("INSERT INTO knowledge.bases"));
    assert!(CREATE_BASE_SQL.contains("VALUES ($1, $2, $3, $4, $5::jsonb)"));
    assert_eq!(name, "Engineering Wiki");
    assert_eq!(desc, "Internal docs");
    assert_eq!(emb, "bge-m3");
    assert!(cfg.contains("bge-reranker"));

    let upd = prepare_update_base(
        "550e8400-e29b-41d4-a716-446655440000",
        "Renamed Wiki",
        "Updated",
        Some("text-embedding-3-large"),
        None,
    )
    .expect("valid update plan");
    assert!(upd.sql.contains("embedding_model = $3"));
    assert!(upd.sql.contains("WHERE id::text = $4 AND user_id = $5"));
    assert_eq!(upd.kb_id, "550e8400-e29b-41d4-a716-446655440000");
}

#[test]
fn parses_pg_text_array_for_parent_chunk_section_path() {
    assert_eq!(parse_pg_text_array("{}"), Vec::<String>::new());
    assert_eq!(
        parse_pg_text_array(r#"{"Chapter 1, Overview","Section 1.2 \"Auth\"",Intro}"#),
        vec![
            "Chapter 1, Overview".to_string(),
            "Section 1.2 \"Auth\"".to_string(),
            "Intro".to_string(),
        ]
    );
}

#[test]
fn validate_kb_retrieval_config_enforces_chunking_top_k_and_strategy_bounds() {
    let valid = crate::json::parse_json(
        r#"{"chunk_strategy":"parent_child_markdown","child_chunk_size":500,"child_chunk_overlap":80,"top_k":5,"query_strategy":"single"}"#,
    )
    .unwrap();
    assert!(validate_kb_retrieval_config(&valid).is_ok());

    let valid_recursive = crate::json::parse_json(
        r#"{"chunk_strategy":"recursive_character","child_chunk_size":128,"child_chunk_overlap":127,"top_k":20,"query_strategy":"multi_query"}"#,
    )
    .unwrap();
    assert!(validate_kb_retrieval_config(&valid_recursive).is_ok());

    // overlap >= size must fail
    let bad_overlap = crate::json::parse_json(
        r#"{"child_chunk_size":256,"child_chunk_overlap":256}"#,
    )
    .unwrap();
    assert!(validate_kb_retrieval_config(&bad_overlap)
        .unwrap_err()
        .contains("child_chunk_overlap"));

    // size out of bounds
    let bad_size = crate::json::parse_json(r#"{"child_chunk_size":64}"#).unwrap();
    assert!(validate_kb_retrieval_config(&bad_size).is_err());

    // top_k out of bounds (0 and 21)
    let bad_k0 = crate::json::parse_json(r#"{"top_k":0}"#).unwrap();
    let bad_k21 = crate::json::parse_json(r#"{"top_k":21}"#).unwrap();
    assert!(validate_kb_retrieval_config(&bad_k0).is_err());
    assert!(validate_kb_retrieval_config(&bad_k21).is_err());

    // unsupported strategies
    let bad_chunk_strat = crate::json::parse_json(r#"{"chunk_strategy":"magic"}"#).unwrap();
    let bad_query_strat = crate::json::parse_json(r#"{"query_strategy":"hyde"}"#).unwrap();
    assert!(validate_kb_retrieval_config(&bad_chunk_strat).is_err());
    assert!(validate_kb_retrieval_config(&bad_query_strat).is_err());
}
