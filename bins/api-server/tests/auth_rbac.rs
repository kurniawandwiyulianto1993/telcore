mod common;
use api_server::build_router;
use api_server::AppState;
use api_server::TokenResponse;
use axum::body::Body;
use axum::http::header;
use chrono::Utc;
use common::{test_jwt_service, test_metrics_handle};
use http::Request;
use http::StatusCode;
use http_body_util::BodyExt;
use sqlx::PgPool;
use telcore_core::hash_password;
use telcore_core::BranchCode;
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_core::TRACE_ID_HEADER;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use telcore_db::platform::branches::BranchRepo;
use telcore_db::platform::branches::CreateBranchInput;
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
async fn healthz_returns_ok_and_preserves_incoming_trace_id() {
    let app = build_router(AppState::with_default_limiter(
        None,
        None,
        test_metrics_handle(),
        None,
    ));

    let req = Request::builder()
        .uri("/healthz")
        .header(TRACE_ID_HEADER, "trace-api-healthz-001")
        .body(Body::empty())
        .expect("request");

    let resp = app.oneshot(req).await.expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(TRACE_ID_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some("trace-api-healthz-001")
    );

    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(json["status"], "ok");
    assert_eq!(json["service"], "api-server");
}

#[tokio::test]
async fn healthz_generates_trace_id_when_header_is_absent() {
    let app = build_router(AppState::with_default_limiter(
        None,
        None,
        test_metrics_handle(),
        None,
    ));

    let req = Request::builder()
        .uri("/healthz")
        .body(Body::empty())
        .expect("request");

    let resp = app.oneshot(req).await.expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let trace_header = resp
        .headers()
        .get(TRACE_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .expect("x-trace-id header should be generated");
    assert!(!trace_header.is_empty());
}

#[tokio::test]
async fn metrics_endpoint_exposes_prometheus_format_after_requests() {
    let state = AppState::with_default_limiter(None, None, test_metrics_handle(), None);

    let _ = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("healthz response");

    let resp = build_router(state)
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("metrics response");

    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let text = String::from_utf8(body.to_vec()).expect("utf8");
    assert!(
        text.contains("telcore_http_requests_total"),
        "expected telcore_http_requests_total in /metrics output, got:\n{text}"
    );
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn rbac_middleware_enforces_auditor_readonly_branch_scope_and_refresh_theft(pool: PgPool) {
    let b1 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-A").expect("code"),
            name: "Branch A".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b1");
    let b2 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-B").expect("code"),
            name: "Branch B".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b2");

    let pw_hash = hash_password(&SecretString::new("Password#2026").expect("pw")).expect("hash");

    let auditor = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "auditor1".to_string(),
            email: "auditor@telcore.id".to_string(),
            password_hash: pw_hash.clone(),
            full_name: "Internal Auditor".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![b1.id],
            all_branches: false,
        },
    )
    .await
    .expect("auditor user");

    let admin = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "superadmin".to_string(),
            email: "admin@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Super Admin".to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin user");

    let state = AppState::with_default_limiter(
        Some(pool),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    // 1. Login as auditor
    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"auditor@telcore.id","password":"Password#2026"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let aud_tokens: TokenResponse = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes(),
    )
    .expect("tokens");

    // 2. Auditor can read branch within scope (b1) -> 200 OK
    let read_b1 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/branches/{}", b1.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", aud_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(read_b1.status(), StatusCode::OK);

    // 3. Auditor CANNOT read branch outside scope (b2) -> 403 Forbidden
    let read_b2 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/branches/{}", b2.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", aud_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(read_b2.status(), StatusCode::FORBIDDEN);

    // 4. Auditor has ZERO write rights on ALL mutation endpoints -> 403 Forbidden
    let mutations = [
        (
            "POST",
            "/api/v1/branches".to_string(),
            r#"{"code":"NEW-01","name":"Forbidden"}"#,
        ),
        (
            "PATCH",
            format!("/api/v1/branches/{}", b1.id),
            r#"{"name":"Hacked"}"#,
        ),
        ("POST", format!("/api/v1/branches/{}/deactivate", b1.id), ""),
        ("DELETE", format!("/api/v1/branches/{}", b1.id), ""),
        (
            "POST",
            format!("/api/v1/auth/users/{}/force-logout", admin.id),
            "",
        ),
    ];

    for (method, uri, body_str) in mutations {
        let mut builder = Request::builder().method(method).uri(&uri).header(
            header::AUTHORIZATION,
            format!("Bearer {}", aud_tokens.access_token),
        );
        if !body_str.is_empty() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        let resp = build_router(state.clone())
            .oneshot(builder.body(Body::from(body_str)).expect("req"))
            .await
            .expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "auditor must receive 403 on {method} {uri}"
        );
    }

    // 5. Refresh rotation & reuse theft detection
    let rot1 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/refresh")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({"refresh_token": aud_tokens.refresh_token}).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rot1.status(), StatusCode::OK);
    let rotated_tokens: TokenResponse =
        serde_json::from_slice(&rot1.into_body().collect().await.expect("body").to_bytes())
            .expect("rotated");

    // Reusing old refresh token triggers theft detection (401) and kills session chain
    let reuse_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/refresh")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({"refresh_token": aud_tokens.refresh_token}).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(reuse_resp.status(), StatusCode::UNAUTHORIZED);

    // Even the newly rotated access token is now rejected because session was revoked
    let post_theft = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/branches/{}", b1.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", rotated_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(post_theft.status(), StatusCode::UNAUTHORIZED);

    // 6. Super Admin can force-logout auditor
    let admin_login = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"superadmin","password":"Password#2026"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(admin_login.status(), StatusCode::OK);
    let admin_tokens: TokenResponse = serde_json::from_slice(
        &admin_login
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes(),
    )
    .expect("admin tokens");

    let force_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/auth/users/{}/force-logout", auditor.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", admin_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(force_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn rbac_middleware_fails_closed_when_jwt_is_not_configured() {
    let app = build_router(AppState::with_default_limiter(
        None,
        None,
        test_metrics_handle(),
        None,
    ));

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/branches")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(
        resp.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "protected routes must fail-closed when JWT service is absent"
    );
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn totp_2fa_login_challenge_recovery_oidc_sso_and_session_revocation_http(pool: PgPool) {
    use telcore_core::{encode_oidc_hs256_token, generate_totp_code, OidcIdTokenClaims};

    let bid_jkt = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'SSO1', 'Jakarta SSO', true)",
    )
    .bind(bid_jkt)
    .execute(&pool)
    .await
    .expect("branch");

    let pw_hash =
        telcore_core::hash_password(&SecretString::new("Admin2fa#2026".to_string()).unwrap())
            .expect("hash");
    let admin = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "admin_2fa_http".into(),
            email: "admin_2fa_http@telcore.local".into(),
            password_hash: pw_hash.clone(),
            full_name: "Admin 2FA".into(),
            role_slugs: vec!["super_admin".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let auditor = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "aud_sso_http".into(),
            email: "aud_sso_http@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Auditor SSO".into(),
            role_slugs: vec!["auditor".into()],
            branch_ids: vec![bid_jkt],
            all_branches: false,
        },
    )
    .await
    .expect("auditor");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-23-mfa-sso".to_string()).unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    // 1. Initial password login for super_admin flags mfa_enrollment_required = true
    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "identifier": admin.username,
                        "password": "Admin2fa#2026"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let initial_tok: TokenResponse = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tok");
    assert!(initial_tok.mfa_enrollment_required);
    let admin_bearer = format!("Bearer {}", initial_tok.access_token);

    // 2. Enroll TOTP and confirm with live RFC 6238 code
    let enroll_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/2fa/enroll")
                .header(header::AUTHORIZATION, &admin_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(enroll_resp.status(), StatusCode::CREATED);
    let enroll_json: serde_json::Value = serde_json::from_slice(
        &enroll_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    let secret_b32 = enroll_json["secret_base32"].as_str().expect("secret");
    let recovery_codes: Vec<String> = enroll_json["recovery_codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(recovery_codes.len(), 8);

    let totp_code = generate_totp_code(
        &SecretString::new(secret_b32.to_string()).unwrap(),
        Utc::now().timestamp(),
        30,
        6,
    )
    .expect("totp");

    let confirm_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/2fa/confirm")
                .header(header::AUTHORIZATION, &admin_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "totp_code": totp_code }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(confirm_resp.status(), StatusCode::OK);

    // 3. Subsequent password login now returns mfa_required challenge (not access_token)
    let challenge_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "identifier": admin.username,
                        "password": "Admin2fa#2026"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(challenge_resp.status(), StatusCode::OK);
    let challenge_json: serde_json::Value = serde_json::from_slice(
        &challenge_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(challenge_json["mfa_required"], true);
    let challenge_token = challenge_json["mfa_challenge_token"]
        .as_str()
        .expect("challenge token");

    // 4. Verify challenge using encrypted recovery code -> issues full access token
    let verify_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/2fa/verify")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "mfa_challenge_token": challenge_token,
                        "recovery_code": recovery_codes[0]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(verify_resp.status(), StatusCode::OK);
    let verified_tok: TokenResponse = serde_json::from_slice(
        &verify_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tok");
    let verified_bearer = format!("Bearer {}", verified_tok.access_token);

    // 5. Mandatory 2FA policy blocks disabling 2FA for super_admin without force override
    let blocked_disable = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/2fa/disable")
                .header(header::AUTHORIZATION, &verified_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "recovery_code": recovery_codes[1] }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(blocked_disable.status(), StatusCode::FORBIDDEN);

    // 6. Auditor cannot manage SSO providers (403)
    let aud_login = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "identifier": auditor.username,
                        "password": "Admin2fa#2026"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    let aud_tok: TokenResponse =
        serde_json::from_slice(&aud_login.into_body().collect().await.expect("b").to_bytes())
            .expect("tok");
    assert!(!aud_tok.mfa_enrollment_required);

    let aud_sso = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/sso/providers")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", aud_tok.access_token),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "provider_slug": "google_workspace",
                        "display_name": "Google Workspace",
                        "issuer": "https://accounts.google.com",
                        "client_id": "client-1",
                        "hosted_domain": "telcore.co.id",
                        "signing_alg": "HS256",
                        "verification_key": "secret-1234567890"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_sso.status(), StatusCode::FORBIDDEN);

    // 7. Super Admin registers Google Workspace OIDC provider & group -> role/branch mapping
    let oidc_secret = "google-workspace-http-secret-0123456789";
    let create_prov = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/sso/providers")
                .header(header::AUTHORIZATION, &verified_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "provider_slug": "google_workspace",
                        "display_name": "Google Workspace Telcore",
                        "issuer": "https://accounts.google.com",
                        "client_id": "telcore-sso-client",
                        "hosted_domain": "telcore.co.id",
                        "signing_alg": "HS256",
                        "verification_key": oidc_secret
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_prov.status(), StatusCode::CREATED);

    let create_map = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/sso/mappings")
                .header(header::AUTHORIZATION, &verified_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "provider_slug": "google_workspace",
                        "match_type": "group",
                        "match_value": "noc-team@telcore.co.id",
                        "role_slug": "noc_engineer",
                        "branch_id": bid_jkt,
                        "all_branches": false
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_map.status(), StatusCode::CREATED);

    // 8. OIDC SSO callback logs in user, maps RBAC role & branch, and flags mandatory 2FA
    let claims = OidcIdTokenClaims {
        iss: "https://accounts.google.com".into(),
        sub: "gws-noc-001".into(),
        aud: "telcore-sso-client".into(),
        exp: (Utc::now().timestamp() + 600) as usize,
        email: "budi.noc@telcore.co.id".into(),
        email_verified: true,
        name: Some("Budi NOC".into()),
        hd: Some("telcore.co.id".into()),
        groups: vec!["noc-team@telcore.co.id".into()],
    };
    let id_token = encode_oidc_hs256_token(&claims, oidc_secret).expect("id_token");
    let sso_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/sso/oidc/callback")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "provider_slug": "google_workspace",
                        "id_token": id_token
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sso_resp.status(), StatusCode::OK);
    let sso_tok: TokenResponse =
        serde_json::from_slice(&sso_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("tok");
    assert!(sso_tok.mfa_enrollment_required);

    let me_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/auth/me")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", sso_tok.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(me_resp.status(), StatusCode::OK);
    let me_json: serde_json::Value =
        serde_json::from_slice(&me_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("me");
    assert_eq!(me_json["roles"], serde_json::json!(["noc_engineer"]));
    assert_eq!(me_json["branch_ids"], serde_json::json!([bid_jkt]));

    // 9. Force-disabling 2FA revokes all active sessions for admin
    let disable_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/2fa/disable")
                .header(header::AUTHORIZATION, &verified_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "recovery_code": recovery_codes[1],
                        "force": true
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(disable_resp.status(), StatusCode::OK);
    let disable_json: serde_json::Value = serde_json::from_slice(
        &disable_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("disable");
    assert!(disable_json["revoked_sessions"].as_u64().unwrap_or(0) >= 1);

    // Previous verified bearer token is now immediately rejected (401 session revoked)
    let revoked_check = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/auth/me")
                .header(header::AUTHORIZATION, &verified_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(revoked_check.status(), StatusCode::UNAUTHORIZED);

    // 10. Audit logs capture full 2FA + SSO lifecycle
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT action FROM audit_logs WHERE action LIKE 'auth.%'")
            .fetch_all(&pool)
            .await
            .expect("audit actions");
    for expected in [
        "auth.2fa_enrolled",
        "auth.2fa_enabled",
        "auth.login_mfa_challenge",
        "auth.2fa_verified",
        "auth.sso_provider_created",
        "auth.sso_mapping_created",
        "auth.sso_login",
        "auth.2fa_disabled",
    ] {
        assert!(
            actions.iter().any(|a| a == expected),
            "missing audit action {expected}; got {actions:?}"
        );
    }
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn login_refresh_and_logout_manage_httponly_samesite_refresh_cookie(pool: PgPool) {
    let pw = SecretString::new("StrongPass!2026").expect("secret");
    let pw_hash = hash_password(&pw).expect("hash");
    let _user = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "cookie_user".to_string(),
            email: "cookie_user@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Cookie Test User".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("create user");

    let state = AppState::with_default_limiter(
        Some(pool),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    )
    .with_security(api_server::HttpSecurityConfig {
        is_production: true,
        ..Default::default()
    });

    // 1. Login returns HttpOnly; SameSite=Strict; Secure refresh cookie
    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "identifier": "cookie_user",
                        "password": "StrongPass!2026"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("Set-Cookie header on login")
        .to_string();
    assert!(set_cookie.starts_with("telcore_refresh_token="));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.contains("Path=/api/v1/auth"));
    let cookie_pair = set_cookie
        .split(';')
        .next()
        .expect("cookie key=val")
        .to_string();

    // 2. Refresh succeeds with Cookie header and empty body, rotating Set-Cookie
    let refresh_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/refresh")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(refresh_resp.status(), StatusCode::OK);
    let rotated_cookie = refresh_resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("rotated Set-Cookie header on refresh")
        .to_string();
    assert!(rotated_cookie.contains("HttpOnly"));
    assert!(rotated_cookie.contains("SameSite=Strict"));
    let rotated_pair = rotated_cookie
        .split(';')
        .next()
        .expect("rotated cookie key=val")
        .to_string();
    assert_ne!(rotated_pair, cookie_pair);

    let refreshed_tokens: TokenResponse = serde_json::from_slice(
        &refresh_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes(),
    )
    .expect("tokens");

    // 3. Logout clears refresh cookie with Max-Age=0
    let logout_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/logout")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", refreshed_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(logout_resp.status(), StatusCode::NO_CONTENT);
    let clear_cookie = logout_resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("clear Set-Cookie header on logout");
    assert!(clear_cookie.starts_with("telcore_refresh_token="));
    assert!(clear_cookie.contains("Max-Age=0"));
    assert!(clear_cookie.contains("HttpOnly"));
    assert!(clear_cookie.contains("SameSite=Strict"));
}

fn login_req_from_peer(identifier: &str, password: &str, peer: &str) -> Request<Body> {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "identifier": identifier,
                "password": password
            })
            .to_string(),
        ))
        .expect("req");
    req.extensions_mut().insert(axum::extract::ConnectInfo(
        peer.parse::<std::net::SocketAddr>().expect("peer addr"),
    ));
    req
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn login_failures_from_one_ip_do_not_lock_other_ip_and_are_shared_across_states(
    pool: PgPool,
) {
    let pw = SecretString::new("StrongPass!2026".to_string()).expect("pw");
    let pw_hash = hash_password(&pw).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "lockout_target".to_string(),
            email: "lockout_target@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Lockout Target".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("create user");

    let state_a = AppState::with_default_limiter(
        Some(pool.clone()),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );
    let state_b = AppState::with_default_limiter(
        Some(pool.clone()),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    // 5 failed attempts from IP A via state_a trigger lockout on (user, IP A).
    for _ in 0..telcore_core::LOGIN_PAIR_MAX_FAILURES {
        let resp = build_router(state_a.clone())
            .oneshot(login_req_from_peer(
                "lockout_target",
                "WrongPassword!",
                "203.0.113.10:40001",
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    // Second AppState replica sharing the same DB enforces the lockout for IP A.
    let locked_resp = build_router(state_b.clone())
        .oneshot(login_req_from_peer(
            "lockout_target",
            "StrongPass!2026",
            "203.0.113.10:40002",
        ))
        .await
        .expect("resp");
    assert_eq!(locked_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(locked_resp.headers().get(header::RETRY_AFTER).is_some());

    // Valid login for the same user from IP B succeeds without being locked out.
    let other_ip_resp = build_router(state_b)
        .oneshot(login_req_from_peer(
            "lockout_target",
            "StrongPass!2026",
            "203.0.113.20:40003",
        ))
        .await
        .expect("resp");
    assert_eq!(other_ip_resp.status(), StatusCode::OK);

    // Lockout event must be recorded in audit_logs.
    let lockout_audits: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE action = 'auth.login_lockout' AND resource_id = 'pair'",
    )
    .fetch_one(&pool)
    .await
    .expect("audit count");
    assert!(lockout_audits >= 1, "expected lockout event in audit_logs");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn login_failures_across_many_identifiers_hit_per_ip_limit(pool: PgPool) {
    let state = AppState::with_default_limiter(
        Some(pool.clone()),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    for i in 0..telcore_core::LOGIN_IP_MAX_FAILURES {
        let resp = build_router(state.clone())
            .oneshot(login_req_from_peer(
                &format!("spray_user_{i}"),
                "WrongPassword!",
                "198.51.100.77:51000",
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let throttled = build_router(state)
        .oneshot(login_req_from_peer(
            "spray_user_fresh",
            "WrongPassword!",
            "198.51.100.77:51001",
        ))
        .await
        .expect("resp");
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().get(header::RETRY_AFTER).is_some());

    let ip_lockout_audits: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE action = 'auth.login_lockout' AND resource_id = 'ip'",
    )
    .fetch_one(&pool)
    .await
    .expect("ip audit count");
    assert!(
        ip_lockout_audits >= 1,
        "expected per-IP lockout event in audit_logs"
    );
}
