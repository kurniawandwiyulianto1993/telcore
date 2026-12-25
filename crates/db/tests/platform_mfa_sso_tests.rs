use chrono::Utc;
use sqlx::PgPool;
use telcore_core::{encode_oidc_hs256_token, generate_totp_code, OidcIdTokenClaims, SecretString};
use telcore_core::{hash_password, MasterKey, OidcMatchType, OidcSigningAlg};
use telcore_db::platform::mfa_sso::*;
use uuid::Uuid;

use telcore_db::platform::auth::{AuthRepo, CreateUserInput};

#[sqlx::test(migrations = "./migrations")]
async fn totp_enrollment_replay_protection_encrypted_recovery_code_and_session_revocation(
    pool: PgPool,
) {
    let master_key = MasterKey::from_bytes([9u8; 32]);
    let pw_hash = hash_password(&SecretString::new("Pass12345!".to_string()).unwrap()).unwrap();
    let user = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "totp_noc".into(),
            email: "totp_noc@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "NOC 2FA".into(),
            role_slugs: vec!["noc_engineer".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("user");

    assert!(!is_totp_enabled(&pool, user.id).await.expect("check"));

    let enrolled = enroll_totp(&pool, &master_key, user.id, "Telcore", &user.email)
        .await
        .expect("enroll");
    assert_eq!(enrolled.recovery_codes.len(), 8);
    assert!(enrolled.otpauth_uri.starts_with("otpauth://totp/Telcore:"));

    let now = Utc::now();
    let secret = SecretString::new(enrolled.secret_base32.clone()).unwrap();
    let code_now = generate_totp_code(&secret, now.timestamp(), 30, 6).unwrap();

    // Confirm enrollment
    assert!(
        confirm_totp_enrollment(&pool, &master_key, user.id, &code_now, now)
            .await
            .expect("confirm")
    );
    assert!(is_totp_enabled(&pool, user.id).await.expect("enabled"));

    // Replaying the same step must be rejected
    assert_eq!(
        verify_user_totp_or_recovery(&pool, &master_key, user.id, Some(&code_now), None, now)
            .await
            .expect("replay"),
        None
    );

    // Next time step (+30s) succeeds
    let later = now + chrono::Duration::seconds(30);
    let code_next = generate_totp_code(&secret, later.timestamp(), 30, 6).unwrap();
    assert_eq!(
        verify_user_totp_or_recovery(&pool, &master_key, user.id, Some(&code_next), None, later)
            .await
            .expect("next step"),
        Some(MfaVerificationMethod::Totp)
    );

    // Encrypted recovery code works once and cannot be reused
    let rec = &enrolled.recovery_codes[0];
    assert_eq!(
        verify_user_totp_or_recovery(&pool, &master_key, user.id, None, Some(rec), later)
            .await
            .expect("recovery"),
        Some(MfaVerificationMethod::RecoveryCode)
    );
    assert_eq!(
        verify_user_totp_or_recovery(&pool, &master_key, user.id, None, Some(rec), later)
            .await
            .expect("recovery reuse"),
        None
    );

    // Create session then disable TOTP -> revokes active session
    let _sess = AuthRepo::create_session(
        &pool,
        user.id,
        "hash_totp_sess_1",
        later + chrono::Duration::days(7),
        None,
        None,
    )
    .await
    .expect("session");
    let revoked_count = disable_totp_and_revoke_sessions(&pool, user.id)
        .await
        .expect("disable");
    assert_eq!(revoked_count, 1);
    assert!(!is_totp_enabled(&pool, user.id).await.expect("disabled"));
}

#[sqlx::test(migrations = "./migrations")]
async fn oidc_google_workspace_sso_verifies_token_provisions_user_and_maps_rbac_and_branches(
    pool: PgPool,
) {
    let master_key = MasterKey::from_bytes([11u8; 32]);
    let branch_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'SSOJ', 'Jakarta SSO', true)",
    )
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("branch");

    let signing_secret = "google-workspace-sso-secret-0123456789";
    let provider = create_oidc_provider(
        &pool,
        &master_key,
        CreateOidcProviderInput {
            provider_slug: "google_workspace".into(),
            display_name: "Google Workspace Telcore".into(),
            issuer: "https://accounts.google.com".into(),
            client_id: "telcore-erp.apps.googleusercontent.com".into(),
            hosted_domain: Some("telcore.co.id".into()),
            signing_alg: OidcSigningAlg::Hs256,
            verification_key: signing_secret.into(),
        },
    )
    .await
    .expect("provider");
    assert_eq!(provider.provider_slug, "google_workspace");

    add_oidc_role_mapping(
        &pool,
        CreateOidcRoleMappingInput {
            provider_slug: "google_workspace".into(),
            match_type: OidcMatchType::Group,
            match_value: "finance-team@telcore.co.id".into(),
            role_slug: "finance_manager".into(),
            branch_id: Some(branch_id),
            all_branches: false,
        },
    )
    .await
    .expect("mapping");

    let now = Utc::now();
    let claims = OidcIdTokenClaims {
        iss: "https://accounts.google.com".into(),
        sub: "gws-subject-998877".into(),
        aud: "telcore-erp.apps.googleusercontent.com".into(),
        exp: (now.timestamp() + 600) as usize,
        email: "siti.finance@telcore.co.id".into(),
        email_verified: true,
        name: Some("Siti Finance".into()),
        hd: Some("telcore.co.id".into()),
        groups: vec!["finance-team@telcore.co.id".into()],
    };
    let id_token = encode_oidc_hs256_token(&claims, signing_secret).unwrap();

    let login = authenticate_oidc_user(&pool, &master_key, "google_workspace", &id_token, now)
        .await
        .expect("oidc login");
    assert_eq!(login.email, "siti.finance@telcore.co.id");
    assert_eq!(login.role_slugs, vec!["finance_manager".to_string()]);
    assert_eq!(login.branch_ids, vec![branch_id]);
    assert!(!login.all_branches);

    // Verify AuthRepo::load_auth_context reflects mapped role & branch
    let ctx = AuthRepo::load_auth_context(&pool, login.user_id, Uuid::new_v4())
        .await
        .expect("ctx")
        .expect("some ctx");
    assert_eq!(ctx.roles, vec!["finance_manager".to_string()]);
    assert_eq!(ctx.branch_ids, vec![branch_id]);
}
