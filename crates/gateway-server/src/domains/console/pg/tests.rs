use super::*;
use crate::crypto::StdCipherEngine;

#[test]
fn anti_self_lockout_guard_blocks_all_four_dangerous_mutations() {
    // 1. Self-disable blocked
    assert_eq!(
        validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::Disable),
        Err(AdminMutationGuardError::CannotDisableSelf)
    );
    // 2. Self-delete blocked
    assert_eq!(
        validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::Delete),
        Err(AdminMutationGuardError::CannotDeleteSelf)
    );
    // 3. Self-revoke-admin blocked
    assert_eq!(
        validate_admin_user_mutation(1, 1, 2, AdminUserMutationAction::RevokeAdmin),
        Err(AdminMutationGuardError::CannotRevokeOwnAdmin)
    );
    // 4. Clearing the last remaining admin blocked for Disable / Delete / RevokeAdmin
    for action in [
        AdminUserMutationAction::Disable,
        AdminUserMutationAction::Delete,
        AdminUserMutationAction::RevokeAdmin,
    ] {
        assert_eq!(
            validate_admin_user_mutation(1, 2, 0, action),
            Err(AdminMutationGuardError::LastAdminRequired)
        );
    }
    // Safe mutations succeed when actor != target and at least 1 admin remains
    assert!(validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::Disable).is_ok());
    assert!(validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::Delete).is_ok());
    assert!(
        validate_admin_user_mutation(1, 2, 1, AdminUserMutationAction::RevokeAdmin).is_ok()
    );
    assert!(
        validate_admin_user_mutation(1, 1, 1, AdminUserMutationAction::UpdateProfile).is_ok()
    );
}

#[test]
fn mail_account_password_is_sec01_encrypted_and_from_email_lowercased() {
    let cipher = StdCipherEngine::new(1, b"console-mail-master-key-32bytes!");
    let input = CreateMailAccountInput {
        name: "Primary SMTP".to_string(),
        smtp_host: "smtp.example.com".to_string(),
        smtp_port: 465,
        use_tls: true,
        username: "noreply@example.com".to_string(),
        raw_password: "SmtpSecretPassword#2026".to_string(),
        from_email: "NoReply@Example.COM".to_string(),
        from_name: "Agent System".to_string(),
        enabled: true,
        priority: 10,
    };

    let prepared = prepare_create_mail_account(&cipher, &input).expect("valid mail params");
    assert!(CREATE_MAIL_ACCOUNT_SQL.contains("INSERT INTO system.mail_accounts"));
    assert!(CREATE_MAIL_ACCOUNT_SQL.contains("VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"));
    assert_eq!(prepared.from_email, "noreply@example.com");
    let ct_str = String::from_utf8(prepared.password_ciphertext).expect("utf8 ciphertext");
    assert!(ct_str.starts_with("sec01:v1:"));
    assert!(!ct_str.contains(&input.raw_password));

    // Invalid port rejected
    let mut bad_port = input.clone();
    bad_port.smtp_port = 70000;
    assert!(prepare_create_mail_account(&cipher, &bad_port).is_err());
}

#[test]
fn published_announcements_query_filters_out_drafts() {
    let sql = build_list_published_announcements_sql();
    assert!(sql.contains("FROM system.announcements"));
    assert!(sql.contains("WHERE published = true"));
}
