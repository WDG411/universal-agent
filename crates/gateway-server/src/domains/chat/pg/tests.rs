use super::*;

#[test]
fn compliance_status_strictly_matches_schema_check() {
    assert_eq!(
        PgComplianceStatus::VALID_VALUES,
        &["pending", "passed", "flagged", "blocked"]
    );
    assert_eq!(
        PgComplianceStatus::parse("pending"),
        Some(PgComplianceStatus::Pending)
    );
    assert_eq!(
        PgComplianceStatus::parse("PASSED"),
        Some(PgComplianceStatus::Passed)
    );
    assert_eq!(
        PgComplianceStatus::parse("flagged"),
        Some(PgComplianceStatus::Flagged)
    );
    assert_eq!(
        PgComplianceStatus::parse("blocked"),
        Some(PgComplianceStatus::Blocked)
    );
    // Legacy "clean" must be rejected to enforce 001_schema.sql CHECK constraint
    assert_eq!(PgComplianceStatus::parse("clean"), None);
    assert!(!PgComplianceStatus::is_valid_str("clean"));
    assert!(!PgComplianceStatus::is_valid_str("unknown"));
    assert!(PgComplianceStatus::Flagged.is_violation());
    assert!(PgComplianceStatus::Blocked.is_violation());
    assert!(!PgComplianceStatus::Passed.is_violation());
}

#[test]
fn state_machine_enum_mappings_align_with_schema() {
    assert_eq!(PgTitleSource::Default.as_str(), "default");
    assert_eq!(PgTitleSource::Auto.as_str(), "auto");
    assert_eq!(PgTitleSource::User.as_str(), "user");
    assert_eq!(PgTitleSource::parse("invalid"), None);

    assert_eq!(RunOperation::Start.as_str(), "start");
    assert_eq!(RunOperation::Resume.as_str(), "resume");
    assert_eq!(RunOperation::parse("cancel"), None);

    assert_eq!(RunTerminalStatus::Completed.as_str(), "completed");
    assert_eq!(RunTerminalStatus::Interrupted.as_str(), "interrupted");
    assert_eq!(RunTerminalStatus::Cancelled.as_str(), "cancelled");
    assert_eq!(RunTerminalStatus::Error.as_str(), "error");
    // "running" is not a terminal status
    assert_eq!(RunTerminalStatus::parse("running"), None);

    assert_eq!(ToolCallStatus::Pending.as_str(), "pending");
    assert_eq!(ToolCallStatus::Running.as_str(), "running");
    assert_eq!(ToolCallStatus::Succeeded.as_str(), "succeeded");
    assert_eq!(ToolCallStatus::Failed.as_str(), "failed");
    assert_eq!(ToolCallStatus::Cancelled.as_str(), "cancelled");
    assert!(!ToolCallStatus::Running.is_terminal());
    assert!(ToolCallStatus::Succeeded.is_terminal());

    assert_eq!(HitlDecisionStatus::Approved.as_str(), "approved");
    assert_eq!(HitlDecisionStatus::Rejected.as_str(), "rejected");
    assert_eq!(HitlDecisionStatus::Expired.as_str(), "expired");
    assert_eq!(HitlDecisionStatus::parse("pending"), None);
}

#[test]
fn set_pinned_sql_never_modifies_updated_at() {
    assert!(SET_PINNED_SQL.contains("SET pinned_at = CASE WHEN $1 THEN now() ELSE NULL END"));
    assert!(!SET_PINNED_SQL.contains("updated_at ="));
    assert!(SET_PINNED_SQL.contains("WHERE id = $2::uuid AND user_id = $3"));
}

#[test]
fn rename_and_auto_title_sql_respect_title_source_guard() {
    assert!(RENAME_THREAD_SQL.contains("SET title = $1, title_source = 'user'"));
    assert!(RENAME_THREAD_SQL.contains("WHERE id = $2::uuid AND user_id = $3"));

    assert!(APPLY_AUTO_TITLE_SQL.contains("SET title = $1, title_source = 'auto'"));
    assert!(APPLY_AUTO_TITLE_SQL.contains("AND title_source = 'default'"));

    assert_eq!(validate_title("Rust 网关重构").unwrap(), "Rust 网关重构");
    assert!(matches!(
        validate_title("   "),
        Err(PgStoreError::InvalidInput(_))
    ));
}

#[test]
fn compliance_cas_and_append_message_sql_structure() {
    assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("SET compliance_status = $1"));
    assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("COALESCE($2, compliance_reason)"));
    assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("COALESCE($3, content)"));
    assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("WHERE id = $4::uuid AND compliance_status = $5"));
    assert!(ATOMIC_COMPLIANCE_UPDATE_CAS_SQL.contains("RETURNING id::text AS id"));
    assert!(ATOMIC_COMPLIANCE_UPDATE_SQL.contains("WHERE id = $4::uuid "));
    assert!(CHECK_MESSAGE_COMPLIANCE_SQL.contains("WHERE id = $1::uuid"));

    assert!(APPEND_MESSAGE_FULL_SQL.contains("INSERT INTO conversation.messages"));
    assert!(APPEND_MESSAGE_FULL_SQL.contains("reasoning_content, model_id, metadata, compliance_status"));
    assert!(APPEND_MESSAGE_FULL_SQL.contains("$8::jsonb, $9"));
    assert!(APPEND_MESSAGE_FULL_SQL.contains("RETURNING id::text AS id"));

    // Non-object metadata must be rejected to satisfy ck_messages_metadata_object
    assert!(validate_json_object(r#"{"duration_ms":320}"#, "metadata").is_ok());
    assert!(matches!(
        validate_json_object("[1,2,3]", "metadata"),
        Err(PgStoreError::InvalidInput(_))
    ));
}

#[test]
fn run_tracking_and_hitl_sql_templates() {
    assert!(CREATE_RUN_ATTEMPT_SQL.contains("VALUES ($1::uuid, $2, $3, $4, 'running', NULL)"));
    assert!(CREATE_RUN_ATTEMPT_SQL.contains("RETURNING id::text AS id"));

    assert!(FINISH_RUN_ATTEMPT_SQL.contains("SET status = $1"));
    assert!(FINISH_RUN_ATTEMPT_SQL.contains("finished_at = GREATEST(now(), created_at)"));
    assert!(FINISH_RUN_ATTEMPT_SQL.contains("WHERE id = $4::uuid AND status = 'running'"));

    assert!(RECORD_TOOL_CALL_SQL.contains("INSERT INTO conversation.tool_calls"));
    assert!(RECORD_TOOL_CALL_SQL.contains("$6::jsonb, $7::jsonb, $8, $9, CASE WHEN $10 THEN now() ELSE NULL END"));
    assert!(LIST_TOOL_CALLS_FOR_THREAD_SQL.contains("WHERE thread_id = $1::uuid"));

    assert!(CREATE_HITL_REQUEST_SQL.contains("VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, 'pending', 'pending')"));
    assert!(DECIDE_HITL_REQUEST_SQL.contains("SET status = $1"));
    assert!(DECIDE_HITL_REQUEST_SQL.contains("WHERE id = $4::uuid AND user_id = $2 AND status = 'pending'"));
    assert!(CHECK_HITL_REQUEST_SQL.contains("WHERE id = $1::uuid"));
    assert!(LIST_PENDING_HITL_FOR_THREAD_SQL.contains("WHERE thread_id = $1::uuid AND status = 'pending'"));
}
