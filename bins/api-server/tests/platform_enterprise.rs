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
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_core::TRACE_ID_HEADER;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn branches_crud_http_api_and_matched_path_metrics(pool: PgPool) {
    let pw_hash = hash_password(&SecretString::new("AdminPass#2026").expect("pw")).expect("hash");
    let _admin = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "branch.admin".to_string(),
            email: "branch.admin@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Branch Admin".to_string(),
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

    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"branch.admin","password":"AdminPass#2026"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("login resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let tokens: TokenResponse = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tokens");
    let bearer = format!("Bearer {}", tokens.access_token);

    // 1. Create branch
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/branches")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::from(
                    r#"{"code":"mdn-01","name":"Cabang Medan","region":"Sumut"}"#,
                ))
                .expect("request"),
        )
        .await
        .expect("create response");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created_bytes = create_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let created: serde_json::Value = serde_json::from_slice(&created_bytes).expect("json");
    assert_eq!(created["code"], "MDN-01");
    assert_eq!(created["is_active"], true);
    let branch_id = created["id"].as_str().expect("id string").to_string();

    // 2. Duplicate code -> 409 Conflict
    let dup_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/branches")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::from(r#"{"code":"MDN-01","name":"Cabang Duplikat"}"#))
                .expect("request"),
        )
        .await
        .expect("dup response");
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

    // 3. Get by ID
    let get_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/branches/{branch_id}"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("get response");
    assert_eq!(get_resp.status(), StatusCode::OK);

    // 4. Deactivate
    let deact_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/branches/{branch_id}/deactivate"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("deactivate response");
    assert_eq!(deact_resp.status(), StatusCode::OK);
    let deact_bytes = deact_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let deact_json: serde_json::Value = serde_json::from_slice(&deact_bytes).expect("json");
    assert_eq!(deact_json["is_active"], false);

    // 5. Verify MatchedPath prevents high-cardinality UUID labels in /metrics
    let metrics_resp = build_router(state)
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("metrics response");
    let metrics_bytes = metrics_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let metrics_text = String::from_utf8(metrics_bytes.to_vec()).expect("utf8");
    assert!(
        metrics_text.contains(r#"path="/api/v1/branches/{id}""#),
        "expected MatchedPath template in metrics, got:\n{metrics_text}"
    );
    assert!(
        !metrics_text.contains(&branch_id),
        "raw UUID must not appear in Prometheus path label"
    );
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn sensitive_mutations_record_audit_logs_and_admin_dlq_requeue_enforces_rbac(pool: PgPool) {
    use telcore_db::platform::outbox::{NewOutboxEvent, OutboxRepo};

    let pw_hash = hash_password(&SecretString::new("Password#2026").expect("pw")).expect("hash");

    let _admin = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "audit.admin".to_string(),
            email: "audit.admin@telcore.id".to_string(),
            password_hash: pw_hash.clone(),
            full_name: "Audit Admin".to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let _auditor = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "audit.viewer".to_string(),
            email: "audit.viewer@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Auditor Viewer".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("auditor");

    let state = AppState::with_default_limiter(
        Some(pool.clone()),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    // Login admin & auditor
    let login = |identifier: &str| {
        let st = state.clone();
        let body =
            serde_json::json!({"identifier": identifier, "password": "Password#2026"}).to_string();
        async move {
            let resp = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice::<TokenResponse>(
                &resp.into_body().collect().await.expect("b").to_bytes(),
            )
            .expect("tokens")
        }
    };

    let admin_tokens = login("audit.admin").await;
    let auditor_tokens = login("audit.viewer").await;

    // 1. Admin creates branch with explicit X-Trace-Id -> must create audit_log + outbox_event
    let trace_id = "trace-audit-branch-create-001";
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/branches")
                .header(header::CONTENT_TYPE, "application/json")
                .header(TRACE_ID_HEADER, trace_id)
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", admin_tokens.access_token),
                )
                .body(Body::from(r#"{"code":"AUD-01","name":"POP Audit"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);

    // Auditor queries GET /api/v1/audit-logs?request_id=...
    let audit_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/audit-logs?request_id={trace_id}"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", auditor_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit_json: Vec<serde_json::Value> = serde_json::from_slice(
        &audit_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("audit json");
    assert_eq!(audit_json.len(), 1);
    assert_eq!(audit_json[0]["action"], "branch.created");
    assert_eq!(audit_json[0]["request_id"], trace_id);
    assert_eq!(audit_json[0]["after_payload"]["code"], "AUD-01");

    // 2. Seed a DLQ event and verify admin inspect/requeue + auditor 403 on requeue
    let ev = OutboxRepo::enqueue(
        &pool,
        NewOutboxEvent {
            aggregate_type: "branch".to_string(),
            aggregate_id: "AUD-01".to_string(),
            event_type: "branch.created".to_string(),
            subject: "telcore.platform.branch.created".to_string(),
            trace_id: trace_id.to_string(),
            payload: serde_json::json!({"code": "AUD-01"}),
            max_attempts: 1,
        },
    )
    .await
    .expect("enqueue");
    OutboxRepo::record_failure(&pool, ev.id, "fatal test", Utc::now(), true)
        .await
        .expect("move to dlq");

    // Auditor can inspect DLQ (200)
    let aud_dlq = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/outbox/dlq")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", auditor_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_dlq.status(), StatusCode::OK);

    // Auditor CANNOT requeue DLQ (403)
    let aud_requeue = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/outbox/dlq/{}/requeue", ev.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", auditor_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_requeue.status(), StatusCode::FORBIDDEN);

    // Admin CAN requeue DLQ (200)
    let admin_requeue = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/outbox/dlq/{}/requeue", ev.id))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", admin_tokens.access_token),
                )
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(admin_requeue.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn executive_analytics_kpis_http_filters_branch_scope_and_rbac(pool: PgPool) {
    let jwt = JwtService::new(
        SecretString::new("analytics-test-secret-0123456789".to_string()).expect("secret"),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let bid_a = Uuid::new_v4();
    let bid_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'ANHA', 'Branch A', true), ($2, 'ANHB', 'Branch B', true)",
    )
    .bind(bid_a)
    .bind(bid_b)
    .execute(&pool)
    .await
    .expect("branches");

    let pw_hash =
        telcore_core::hash_password(&SecretString::new("Pass12345!".to_string()).expect("pw"))
            .expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "an_auditor".into(),
            email: "an_auditor@telcore.local".into(),
            password_hash: pw_hash.clone(),
            full_name: "Auditor Analytics".into(),
            role_slugs: vec!["auditor".into()],
            branch_ids: vec![bid_a],
            all_branches: false,
        },
    )
    .await
    .expect("auditor");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "an_tech".into(),
            email: "an_tech@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Field Tech".into(),
            role_slugs: vec!["field_technician".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("tech");

    let login = |u: &str| {
        let st = state.clone();
        let u = u.to_string();
        async move {
            let r = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(format!(
                            r#"{{"identifier":"{u}","password":"Pass12345!"}}"#
                        )))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(r.status(), StatusCode::OK);
            let body: serde_json::Value =
                serde_json::from_slice(&r.into_body().collect().await.expect("b").to_bytes())
                    .expect("json");
            format!("Bearer {}", body["access_token"].as_str().expect("tok"))
        }
    };

    let aud_bearer = login("an_auditor").await;
    let tech_bearer = login("an_tech").await;

    // Field technician without analytics:read gets 403
    let tech_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/analytics/executive-kpis")
                .header(header::AUTHORIZATION, &tech_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(tech_resp.status(), StatusCode::FORBIDDEN);

    // Auditor scoped to bid_a cannot query bid_b (403)
    let forbidden_branch = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/analytics/executive-kpis?branch_id={bid_b}"
                ))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(forbidden_branch.status(), StatusCode::FORBIDDEN);

    // Invalid customer_segment gets 400
    let bad_seg = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/analytics/executive-kpis?customer_segment=unknown")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bad_seg.status(), StatusCode::BAD_REQUEST);

    // Auditor scoped to bid_a gets 200 with valid KPI payload and only bid_a in branch_breakdown
    let ok_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/analytics/executive-kpis?branch_id={bid_a}&customer_segment=residential"
                ))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let kpi: serde_json::Value =
        serde_json::from_slice(&ok_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(kpi["customer_segment"], "residential");
    assert_eq!(kpi["currency"], "IDR");
    assert_eq!(kpi["branch_breakdown"].as_array().expect("arr").len(), 1);
    assert!(kpi["query_duration_ms"].as_i64().unwrap_or(999) < 200);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn platform_multi_entity_approval_api_keys_and_webhooks_http_e2e(pool: PgPool) {
    let pw_hash =
        telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
            .expect("hash");
    let _admin = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "plat_admin".into(),
            email: "plat_admin@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Platform Admin".into(),
            role_slugs: vec!["super_admin".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-28-platform".to_string()).unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"plat_admin","password":"SuperPass123!"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let login_json: serde_json::Value = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("login");
    let token = login_json["access_token"].as_str().expect("access_token");
    let bearer = format!("Bearer {token}");

    // 1. Create two isolated legal entities (subsidiary + reseller)
    let ent_a_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/entities")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "code": "SUB-JKT",
                        "name": "PT Telcore Jakarta",
                        "entity_kind": "subsidiary",
                        "npwp": "01.333.444.5-011.000",
                        "tax_address": "Jakarta Selatan",
                        "invoice_prefix": "JKT"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ent_a_resp.status(), StatusCode::CREATED);
    let ent_a: serde_json::Value = serde_json::from_slice(
        &ent_a_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("ent_a");
    let ent_a_id = ent_a["id"].as_str().expect("id");

    let ent_b_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/entities")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "code": "RES-MDN",
                        "name": "CV Mitra Medan",
                        "entity_kind": "reseller",
                        "npwp": "02.666.777.8-022.000",
                        "tax_address": "Medan Tembung",
                        "invoice_prefix": "MDN"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ent_b_resp.status(), StatusCode::CREATED);
    let ent_b: serde_json::Value = serde_json::from_slice(
        &ent_b_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("ent_b");
    let ent_b_id = ent_b["id"].as_str().expect("id");

    // Allocate isolated invoice numbers per entity
    let inv_a_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/platform/entities/{ent_a_id}/invoice-number"
                ))
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"period_ym":"202612"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(inv_a_resp.status(), StatusCode::CREATED);
    let inv_a: serde_json::Value = serde_json::from_slice(
        &inv_a_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("inv_a");
    assert_eq!(inv_a["invoice_number"], "INV-JKT-202612-000001");

    let inv_b_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/platform/entities/{ent_b_id}/invoice-number"
                ))
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"period_ym":"202612"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(inv_b_resp.status(), StatusCode::CREATED);
    let inv_b: serde_json::Value = serde_json::from_slice(
        &inv_b_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("inv_b");
    assert_eq!(inv_b["invoice_number"], "INV-MDN-202612-000001");

    // Tax report endpoint returns isolated NPWP
    let tax_a_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/platform/entities/{ent_a_id}/tax-report"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(tax_a_resp.status(), StatusCode::OK);
    let tax_a: serde_json::Value = serde_json::from_slice(
        &tax_a_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tax_a");
    assert_eq!(tax_a["npwp"], "013334445011000");

    // 2. Custom Approval Workflow Builder -> submit & decide multi-step
    let wf_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/approval-workflows")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "legal_entity_id": ent_a_id,
                        "name": "PO Nominal Tinggi",
                        "resource_type": "purchase_order",
                        "steps": [
                            {"step_order": 1, "approver_role": "branch_manager", "min_threshold": "10000000", "max_threshold": null},
                            {"step_order": 2, "approver_role": "finance_director", "min_threshold": "50000000", "max_threshold": null}
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(wf_resp.status(), StatusCode::CREATED);
    let wf: serde_json::Value =
        serde_json::from_slice(&wf_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("wf");
    let wf_id = wf["id"].as_str().expect("wf_id");

    let req_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/approval-requests")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "legal_entity_id": ent_a_id,
                        "workflow_id": wf_id,
                        "resource_id": Uuid::new_v4(),
                        "metric_value": "75000000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(req_resp.status(), StatusCode::CREATED);
    let ap_req: serde_json::Value =
        serde_json::from_slice(&req_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("ap_req");
    assert_eq!(ap_req["status"], "pending");
    assert_eq!(ap_req["total_steps"], 2);
    let ap_req_id = ap_req["id"].as_str().expect("ap_req_id");

    for role in ["branch_manager", "finance_director"] {
        let dec_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/platform/approval-requests/{ap_req_id}/decide"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({"approve": true, "actor_role": role}).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dec_resp.status(), StatusCode::OK);
    }

    // 3. Public OpenAPI 3.1 spec + Public API Key (X-API-Key) + revocation
    let openapi_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/public/v1/openapi.json")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(openapi_resp.status(), StatusCode::OK);
    let spec: serde_json::Value = serde_json::from_slice(
        &openapi_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("spec");
    assert_eq!(spec["openapi"], "3.1.0");
    assert!(spec["components"]["schemas"]["PublicApiStatusResponse"].is_object());
    assert!(spec["components"]["schemas"]["TokenResponse"].is_object());
    assert!(spec["paths"]["/api/v1/auth/login"].is_object());
    assert!(spec["webhooks"]["customer.activated"].is_object());

    let key_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/api-keys")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "legal_entity_id": ent_a_id,
                        "name": "ERP Connector",
                        "scopes": ["customers:read", "invoices:read"]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(key_resp.status(), StatusCode::CREATED);
    let created_key: serde_json::Value =
        serde_json::from_slice(&key_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("key");
    let plaintext_key = created_key["plaintext_key"]
        .as_str()
        .expect("plaintext_key");
    let key_id = created_key["id"].as_str().expect("key_id");

    let status_ok = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/public/v1/status")
                .header("X-API-Key", plaintext_key)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(status_ok.status(), StatusCode::OK);

    let revoke_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/platform/api-keys/{key_id}/revoke"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(revoke_resp.status(), StatusCode::OK);

    let status_revoked = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/public/v1/status")
                .header("X-API-Key", plaintext_key)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(status_revoked.status(), StatusCode::UNAUTHORIZED);

    // 4. Outbound Webhooks: subscribe, dispatch, fail with retry backoff, succeed, inspect logs
    let sub_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/webhooks")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "legal_entity_id": ent_a_id,
                        "name": "ERP Webhook",
                        "target_url": "https://erp.example.com/webhooks/telcore",
                        "event_types": ["invoice.paid"],
                        "signing_secret": "whsec_http_e2e_secret_123",
                        "max_attempts": 3
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sub_resp.status(), StatusCode::CREATED);
    let sub: serde_json::Value =
        serde_json::from_slice(&sub_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("sub");
    let sub_id = sub["id"].as_str().expect("sub_id");

    let disp_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/platform/webhooks/dispatch-event")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "legal_entity_id": ent_a_id,
                        "event_type": "invoice.paid",
                        "payload": {"invoice_number": "INV-JKT-202612-000001"}
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(disp_resp.status(), StatusCode::CREATED);
    let deliveries: serde_json::Value =
        serde_json::from_slice(&disp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("deliveries");
    let del_id = deliveries[0]["id"].as_str().expect("del_id");

    let retry_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/platform/webhooks/deliveries/{del_id}/attempt"
                ))
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"http_status":503,"error_message":"service unavailable"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(retry_resp.status(), StatusCode::OK);
    let retried: serde_json::Value = serde_json::from_slice(
        &retry_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("retried");
    assert_eq!(retried["status"], "retrying");

    let logs_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/platform/webhooks/{sub_id}/deliveries"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(logs_resp.status(), StatusCode::OK);
    let logs: serde_json::Value =
        serde_json::from_slice(&logs_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("logs");
    assert_eq!(logs.as_array().expect("arr").len(), 1);
    assert_eq!(logs[0]["attempts"], 1);
}
