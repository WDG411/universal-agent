use super::*;

#[test]
fn reference_guard_sql_checks_role_bindings_and_knowledge_bases() {
    assert!(REFERENCE_CHECK_SQL.contains("FROM model_catalog.role_bindings"));
    assert!(REFERENCE_CHECK_SQL.contains("FROM knowledge.bases"));
    assert!(REFERENCE_CHECK_SQL.contains("embedding_model = $2"));
    assert!(REFERENCE_CHECK_SQL.contains("rerank_model = $2"));

    let err = format_model_in_use_error(&[
        ModelReference {
            source: "role_binding".to_string(),
            target_name: "embedding".to_string(),
        },
        ModelReference {
            source: "knowledge_base_embedding".to_string(),
            target_name: "研发文档库".to_string(),
        },
    ]);
    assert!(err.starts_with("MODEL_IN_USE:"));
    assert!(err.contains("role_binding:embedding"));
    assert!(err.contains("knowledge_base_embedding:研发文档库"));
}

#[test]
fn partial_model_patch_only_updates_provided_fields_and_bumps_revision() {
    // Toggle enabled only — must NOT touch display_name, upstream_name, platform_id, kind.
    let toggle_patch = ModelPatch {
        id: Some("mdl_chat_1".to_string()),
        enabled: Some(false),
        ..ModelPatch::default()
    };
    let p1 = prepare_patch_user_model("42", &toggle_patch).unwrap();
    assert!(p1.sql.contains("SET enabled = $1 WHERE id = $2 AND user_id = $3"));
    assert_eq!(p1.enabled, Some(false));
    assert_eq!(p1.model_id, "mdl_chat_1");
    assert_eq!(p1.uid, 42);
    assert!(!p1.sql.contains("display_name ="));
    assert!(!p1.sql.contains("upstream_name ="));
    assert!(!p1.sql.contains("platform_id ="));
    assert!(!p1.sql.contains("kind ="));
    assert!(p1.sql.contains("INSERT INTO model_catalog.revision"));
    assert!(p1.sql.contains("model_catalog.revision.version + 1"));

    // Multi-field patch validates and emits only provided columns.
    let multi_patch = ModelPatch {
        id: Some("mdl_chat_1".to_string()),
        display_name: Some("DeepSeek V3".to_string()),
        temperature: Some(0.6),
        disable_thinking: Some(true),
        ..ModelPatch::default()
    };
    let p2 = prepare_patch_user_model("42", &multi_patch).unwrap();
    assert!(p2.sql.contains("display_name = $1"));
    assert!(p2.sql.contains("temperature = $2"));
    assert!(p2.sql.contains("disable_thinking = $3"));
    assert!(p2.sql.contains("WHERE id = $4 AND user_id = $5"));
    assert!(!p2.sql.contains("upstream_name ="));
    assert_eq!(p2.display_name.as_deref(), Some("DeepSeek V3"));
    assert_eq!(p2.temperature, Some(0.6));
    assert_eq!(p2.disable_thinking, Some(true));

    // Invalid patches rejected
    assert!(prepare_patch_user_model("42", &ModelPatch::default()).is_err());
    assert!(prepare_patch_user_model(
        "42",
        &ModelPatch {
            id: Some("mdl_1".to_string()),
            ..ModelPatch::default()
        }
    )
    .is_err());
    assert!(prepare_patch_user_model(
        "42",
        &ModelPatch {
            id: Some("mdl_1".to_string()),
            display_name: Some("   ".to_string()),
            ..ModelPatch::default()
        }
    )
    .is_err());
    assert!(prepare_patch_user_model(
        "42",
        &ModelPatch {
            id: Some("mdl_1".to_string()),
            temperature: Some(2.5),
            ..ModelPatch::default()
        }
    )
    .is_err());
    assert!(prepare_patch_user_model(
        "42",
        &ModelPatch {
            id: Some("mdl_1".to_string()),
            kind: Some("invalid_kind".to_string()),
            ..ModelPatch::default()
        }
    )
    .is_err());
}

#[test]
fn quota_sql_builders_align_with_schema() {
    assert!(RECORD_QUOTA_USAGE_SQL.contains("UPDATE model_catalog.models"));
    assert!(RECORD_QUOTA_USAGE_SQL.contains("quota_used = quota_used + $1"));
    assert!(RECORD_QUOTA_USAGE_SQL
        .contains("quota_total IS NOT NULL AND (quota_used + $1) >= quota_total"));
    assert!(RECORD_QUOTA_USAGE_SQL.contains("WHERE user_id = $2 AND id = $3"));

    assert!(MARK_QUOTA_EXHAUSTED_SQL.contains("SET quota_exhausted = true"));
    assert!(MARK_QUOTA_EXHAUSTED_SQL.contains("WHERE user_id = $1 AND id = $2"));
}

#[tokio::test]
async fn test_platform_connection_blocks_ssrf_before_network() {
    assert!(test_platform_connection("http://169.254.169.254/latest", None, None)
        .await
        .is_err());
    assert!(test_platform_connection("http://127.0.0.1:11434/v1", None, None)
        .await
        .is_err());
    assert!(test_platform_connection("http://10.0.0.1/v1", Some("sk-x"), Some("gpt"))
        .await
        .is_err());
    assert!(test_platform_connection("file:///etc/passwd", None, None)
        .await
        .is_err());
}

#[test]
fn parses_curl_status_and_upstream_error_json() {
    let (body, code) = split_curl_body_and_status("{\"error\":{\"message\":\"Invalid API key\"}}\n401\n");
    assert_eq!(code, 401);
    assert_eq!(
        extract_upstream_error_message(body, code),
        "HTTP 401: Invalid API key"
    );
}
