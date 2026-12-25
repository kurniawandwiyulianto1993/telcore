use chrono::{Duration, Utc};
use network_worker::{
    enqueue_service_event, execute_provisioning_job, handle_radius_sync_event, RadiusSyncEvent,
    ServiceProvisioningEvent,
};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use telcore_core::{
    encode_rfc5176_response, AccessMethod, IdempotencyKey, NasStrategy, ProvisioningEventType,
    RadiusPacketCode, TraceId,
};
use telcore_db::{
    oss::provisioning::claim_due_provisioning_jobs,
    oss::radius::{
        run_radius_migrations, sync_subscription_to_radius, upsert_subscription_radius_account,
        verify_pppoe_auth_against_radius_db, UpsertRadiusAccountInput,
    },
};
use telcore_events::EventEnvelope;
use tokio::net::UdpSocket;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn network_worker_syncs_radius_event_to_isolated_database(erp_pool: PgPool) {
    let base_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
    let (prefix, _) = base_url.rsplit_once('/').expect("DATABASE_URL");
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&format!("{prefix}/postgres"))
        .await
        .expect("admin");
    let radius_db = format!("nw_rad_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {radius_db}"))
        .execute(&admin_pool)
        .await
        .expect("create radius db");

    let radius_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&format!("{prefix}/{radius_db}"))
        .await
        .expect("connect radius db");
    run_radius_migrations(&radius_pool)
        .await
        .expect("radius migrations");

    let branch_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('NW-JKT', 'Jakarta') RETURNING id"
    )
    .fetch_one(&erp_pool)
    .await
    .expect("branch");
    let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('NW-100', 'Fiber 100', 100, 100, 'IDR', 100000, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("pkg");
    let cust_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('NW-C1', 'residential', 'Worker Test', '08120000001', 'Jakarta') RETURNING id"
    )
    .fetch_one(&erp_pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cust_id,
            branch_id
        )
        .fetch_one(&erp_pool)
        .await
        .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('NW-S1', $1, $2, $3, 'active') RETURNING id",
            cust_id,
            loc_id,
            pkg_id
        )
        .fetch_one(&erp_pool)
        .await
        .expect("sub");

    upsert_subscription_radius_account(
        &erp_pool,
        UpsertRadiusAccountInput {
            subscription_id: sub_id,
            username: "worker.sync@telcore.id".into(),
            access_method: AccessMethod::Pppoe,
            password_secret_id: None,
            isolation_group: None,
        },
    )
    .await
    .expect("radius account");

    let env = EventEnvelope::new(
        "network.radius.sync",
        TraceId::parse("trace-radius-sync-001").expect("trace"),
        IdempotencyKey::parse("radius-sync-001").expect("idem"),
        RadiusSyncEvent {
            subscription_id: sub_id,
            password_plaintext: Some("WorkerPpp0e!".into()),
            reason: "package_activated".into(),
        },
    );

    let plan = handle_radius_sync_event(&erp_pool, &radius_pool, &env)
        .await
        .expect("sync event");
    assert_eq!(plan.username, "worker.sync@telcore.id");

    let auth =
        verify_pppoe_auth_against_radius_db(&radius_pool, "worker.sync@telcore.id", "WorkerPpp0e!")
            .await
            .expect("auth");
    assert!(auth.accepted);
    assert_eq!(auth.groups, vec!["prof-100m".to_string()]);

    radius_pool.close().await;
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {radius_db} WITH (FORCE)"))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn network_worker_executes_rfc5176_coa_with_backoff_and_disconnect_against_udp_nas(
    erp_pool: PgPool,
) {
    let secret = b"bras-shared-secret-2026".to_vec();
    let nas_socket = UdpSocket::bind("127.0.0.1:0").await.expect("bind mock NAS");
    let nas_port = i32::from(nas_socket.local_addr().expect("addr").port());

    let coa_hits = Arc::new(AtomicUsize::new(0));
    let coa_hits_bg = coa_hits.clone();
    let secret_bg = secret.clone();

    // Spawn real loopback UDP mock BRAS/NAS speaking RFC 5176
    let server_handle = tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        for _ in 0..3 {
            let (len, peer) = nas_socket.recv_from(&mut buf).await.expect("recv");
            assert!(len >= 20);
            let code = buf[0];
            let ident = buf[1];
            let mut req_auth = [0u8; 16];
            req_auth.copy_from_slice(&buf[4..20]);

            let resp = if code == 43 {
                // CoA-Request: first attempt returns CoA-NAK, second returns CoA-ACK
                let hit = coa_hits_bg.fetch_add(1, Ordering::SeqCst);
                if hit == 0 {
                    encode_rfc5176_response(
                        RadiusPacketCode::CoaNak,
                        ident,
                        &req_auth,
                        Some("Transient NAS busy"),
                        Some(506),
                        &secret_bg,
                    )
                    .expect("nak")
                } else {
                    encode_rfc5176_response(
                        RadiusPacketCode::CoaAck,
                        ident,
                        &req_auth,
                        Some("CoA applied"),
                        None,
                        &secret_bg,
                    )
                    .expect("ack")
                }
            } else {
                // Disconnect-Request (40) -> Disconnect-ACK (41)
                encode_rfc5176_response(
                    RadiusPacketCode::DisconnectAck,
                    ident,
                    &req_auth,
                    Some("Session disconnected"),
                    None,
                    &secret_bg,
                )
                .expect("disc ack")
            };
            nas_socket.send_to(&resp, peer).await.expect("send");
        }
    });

    // Seed subscription
    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('COA-JKT', 'JKT') RETURNING id"
    )
    .fetch_one(&erp_pool)
    .await
    .expect("branch");
    let pid: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('COA-100', 'F100', 100, 100, 'IDR', 0, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("pkg");
    let cid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('COA-C1', 'residential', 'CoA User', '0812888888', 'Jakarta') RETURNING id"
    )
    .fetch_one(&erp_pool)
    .await
    .expect("cust");
    let lid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&erp_pool)
        .await
        .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('COA-S1', $1, $2, $3, 'active') RETURNING id",
            cid,
            lid,
            pid
        )
        .fetch_one(&erp_pool)
        .await
        .expect("sub");

    // 1. Enqueue service.plan_changed (CoA)
    let coa_env = EventEnvelope::new(
        "service.plan_changed",
        TraceId::parse("trace-coa-001").expect("trace"),
        IdempotencyKey::parse("idem-coa-001").expect("idem"),
        ServiceProvisioningEvent {
            subscription_id: sub_id,
            event_type: ProvisioningEventType::ServicePlanChanged,
            username: "coa.user@telcore.id".into(),
            nas_ip: "127.0.0.1".into(),
            coa_port: Some(nas_port),
            strategy: Some(NasStrategy::Coa),
            acct_session_id: Some("sess-42".into()),
            framed_ip: Some("103.10.20.42".into()),
            filter_id: Some("prof-100m".into()),
            mikrotik_rate_limit: Some("100M/100M".into()),
            max_attempts: Some(3),
        },
    );
    let coa_job = enqueue_service_event(&erp_pool, &coa_env)
        .await
        .expect("enqueue coa");

    // Attempt 1 -> CoA-NAK -> retrying with NAS response logged
    let claimed1 = claim_due_provisioning_jobs(&erp_pool, Utc::now(), 5)
        .await
        .expect("claim 1");
    assert_eq!(claimed1.len(), 1);
    let res1 = execute_provisioning_job(&erp_pool, &claimed1[0], &secret, 2000, 1, 30)
        .await
        .expect("exec 1");
    assert_eq!(res1.status, "retrying");
    assert_eq!(res1.nas_response_code.as_deref(), Some("CoA-NAK"));
    assert_eq!(
        res1.nas_response_message.as_deref(),
        Some("Transient NAS busy")
    );

    // Attempt 2 (after backoff) -> CoA-ACK -> succeeded
    let claimed2 = claim_due_provisioning_jobs(&erp_pool, Utc::now() + Duration::seconds(5), 5)
        .await
        .expect("claim 2");
    assert_eq!(claimed2.len(), 1);
    let res2 = execute_provisioning_job(&erp_pool, &claimed2[0], &secret, 2000, 1, 30)
        .await
        .expect("exec 2");
    assert_eq!(res2.id, coa_job.id);
    assert_eq!(res2.status, "succeeded");
    assert_eq!(res2.nas_response_code.as_deref(), Some("CoA-ACK"));
    assert_eq!(res2.nas_response_message.as_deref(), Some("CoA applied"));

    // 2. Enqueue service.terminated -> Disconnect-Request -> Disconnect-ACK
    let disc_env = EventEnvelope::new(
        "service.terminated",
        TraceId::parse("trace-disc-001").expect("trace"),
        IdempotencyKey::parse("idem-disc-001").expect("idem"),
        ServiceProvisioningEvent {
            subscription_id: sub_id,
            event_type: ProvisioningEventType::ServiceTerminated,
            username: "coa.user@telcore.id".into(),
            nas_ip: "127.0.0.1".into(),
            coa_port: Some(nas_port),
            strategy: Some(NasStrategy::Coa),
            acct_session_id: Some("sess-42".into()),
            framed_ip: Some("103.10.20.42".into()),
            filter_id: None,
            mikrotik_rate_limit: None,
            max_attempts: Some(3),
        },
    );
    let disc_job = enqueue_service_event(&erp_pool, &disc_env)
        .await
        .expect("enqueue disc");
    assert_eq!(disc_job.packet_type, "disconnect_request");

    let claimed3 = claim_due_provisioning_jobs(&erp_pool, Utc::now(), 5)
        .await
        .expect("claim 3");
    let res3 = execute_provisioning_job(&erp_pool, &claimed3[0], &secret, 2000, 1, 30)
        .await
        .expect("exec 3");
    assert_eq!(res3.status, "succeeded");
    assert_eq!(res3.nas_response_code.as_deref(), Some("Disconnect-ACK"));
    assert_eq!(
        res3.nas_response_message.as_deref(),
        Some("Session disconnected")
    );

    server_handle.await.expect("mock NAS task");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn e2e_va_payment_settlement_unisolates_freeradius_and_coa_under_60s(erp_pool: PgPool) {
    use chrono::NaiveDate;
    use rust_decimal::Decimal;
    use std::str::FromStr;
    use std::time::Instant;
    use telcore_core::{NasVendorProfile, PaymentChannel};
    use telcore_db::{
        billing::dunning::{
            create_promise_to_pay, run_dunning_cycle, CreatePromiseToPayInput, RunDunningCycleInput,
        },
        billing::payments::{GatewayWebhookSettlementInput, PaymentRepo},
        oss::provisioning::{upsert_nas_coa_config, UpsertNasCoaConfigInput},
    };

    // 1. Setup isolated FreeRADIUS PostgreSQL database
    let base_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
    let (prefix, _) = base_url.rsplit_once('/').expect("DATABASE_URL");
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&format!("{prefix}/postgres"))
        .await
        .expect("admin");
    let radius_db = format!("nw_e2e_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {radius_db}"))
        .execute(&admin_pool)
        .await
        .expect("create radius db");
    let radius_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&format!("{prefix}/{radius_db}"))
        .await
        .expect("connect radius db");
    run_radius_migrations(&radius_pool)
        .await
        .expect("radius migrations");

    // 2. Spin up loopback UDP mock BRAS expecting 2 CoA packets (suspend + resume)
    let nas_socket = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind mock bras");
    let nas_port = i32::from(nas_socket.local_addr().expect("addr").port());
    let secret = b"telcore-e2e-bras-secret".to_vec();
    let secret_bg = secret.clone();
    let bras_handle = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        for _ in 0..2 {
            let (len, peer) = nas_socket.recv_from(&mut buf).await.expect("recv");
            let pkt = &buf[..len];
            let ident = pkt[1];
            let mut req_auth = [0u8; 16];
            req_auth.copy_from_slice(&pkt[4..20]);
            let resp = encode_rfc5176_response(
                RadiusPacketCode::CoaAck,
                ident,
                &req_auth,
                Some("BRAS CoA applied"),
                None,
                &secret_bg,
            )
            .expect("encode ack");
            nas_socket.send_to(&resp, peer).await.expect("send ack");
        }
    });

    // 3. Seed ERP subscription, RADIUS account, NAS config, and unpaid invoice
    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('E2E-JKT', 'Jakarta E2E') RETURNING id"
    )
    .fetch_one(&erp_pool)
    .await
    .expect("branch");
    let pid: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('E2E-100', 'Fiber 100', 100, 100, 'IDR', 0, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("pkg");
    let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('E2E-C1', 'residential', 'E2E AutoResume', '08129999000', 'Jakarta') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("cust");
    let lid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&erp_pool)
        .await
        .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('E2E-S1', $1, $2, $3, 'active') RETURNING id",
            cid,
            lid,
            pid
        )
        .fetch_one(&erp_pool)
        .await
        .expect("sub");

    upsert_subscription_radius_account(
        &erp_pool,
        UpsertRadiusAccountInput {
            subscription_id: sub_id,
            username: "e2e.auto@telcore.id".into(),
            access_method: AccessMethod::Pppoe,
            password_secret_id: None,
            isolation_group: Some("isolir-group".into()),
        },
    )
    .await
    .expect("radius account");

    upsert_nas_coa_config(
        &erp_pool,
        UpsertNasCoaConfigInput {
            device_id: None,
            nas_ip: "127.0.0.1".into(),
            coa_port: Some(nas_port),
            vendor_profile: NasVendorProfile::Mikrotik,
            strategy: NasStrategy::Coa,
            secret_id: None,
            timeout_ms: Some(2000),
        },
    )
    .await
    .expect("nas cfg");

    let inv_id: Uuid = sqlx::query_scalar!(
        r#"
            INSERT INTO invoices (
                invoice_number, subscription_id, customer_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end,
                issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                status, billable_days, cycle_days
            )
            VALUES (
                'INV-E2E-001', $1, $2, 'idem-e2e-inv-1',
                'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
                '2026-12-01', '2026-12-10', 350000, 0, 350000,
                'issued', 30, 30
            )
            RETURNING id
            "#,
        sub_id,
        cid,
    )
    .fetch_one(&erp_pool)
    .await
    .expect("inv");

    // Initial FreeRADIUS sync: active user gets prof-100m
    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("pw123"))
        .await
        .expect("initial radius sync");
    let auth_active =
        verify_pppoe_auth_against_radius_db(&radius_pool, "e2e.auto@telcore.id", "pw123")
            .await
            .expect("auth active");
    assert!(auth_active.accepted);
    assert_eq!(auth_active.groups, vec!["prof-100m".to_string()]);

    // 4. Acceptance Criterion #2: Active Promise-to-Pay skips dunning until promised date expires
    create_promise_to_pay(
        &erp_pool,
        CreatePromiseToPayInput {
            subscription_id: sub_id,
            invoice_id: Some(inv_id),
            promised_until: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            reason: "Customer promised to pay via VA on Dec 18".into(),
            granted_by: None,
            granted_by_username: Some("cs_team".into()),
            request_id: "req-e2e-ptp".into(),
        },
    )
    .await
    .expect("create ptp");

    let dunning_with_ptp = run_dunning_cycle(
        &erp_pool,
        RunDunningCycleInput {
            run_date: NaiveDate::from_ymd_opt(2026, 12, 16).unwrap(),
            policy_code: Some("default".into()),
            trace_id: "trace-e2e-ptp".into(),
        },
    )
    .await
    .expect("dunning with ptp");
    assert_eq!(dunning_with_ptp.skipped_by_ptp, 1);
    assert_eq!(dunning_with_ptp.suspended_count, 0);

    // 5. After PTP expires (Dec 19): Dunning suspends -> FreeRADIUS isolir-group + BRAS CoA
    let dunning_suspend = run_dunning_cycle(
        &erp_pool,
        RunDunningCycleInput {
            run_date: NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(),
            policy_code: Some("default".into()),
            trace_id: "trace-e2e-suspend".into(),
        },
    )
    .await
    .expect("dunning suspend");
    assert_eq!(dunning_suspend.suspended_count, 1);

    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("pw123"))
        .await
        .expect("isolir radius sync");
    let auth_isolir =
        verify_pppoe_auth_against_radius_db(&radius_pool, "e2e.auto@telcore.id", "pw123")
            .await
            .expect("auth isolir");
    assert!(auth_isolir.accepted);
    assert_eq!(auth_isolir.groups, vec!["isolir-group".to_string()]);

    let suspend_jobs = claim_due_provisioning_jobs(&erp_pool, Utc::now(), 5)
        .await
        .expect("claim suspend job");
    assert_eq!(suspend_jobs.len(), 1);
    assert_eq!(suspend_jobs[0].event_type, "service.suspended");
    let suspend_res = execute_provisioning_job(&erp_pool, &suspend_jobs[0], &secret, 2000, 1, 30)
        .await
        .expect("exec suspend coa");
    assert_eq!(suspend_res.status, "succeeded");
    assert_eq!(suspend_res.nas_response_code.as_deref(), Some("CoA-ACK"));

    // 6. Acceptance Criterion #1: VA payment settlement -> FreeRADIUS un-isolation + BRAS CoA in < 60s
    let started = Instant::now();
    let settlement = PaymentRepo::settle_gateway_payment(
        &erp_pool,
        GatewayWebhookSettlementInput {
            invoice_id: inv_id,
            channel: PaymentChannel::VaDynamic,
            amount: Decimal::from_str("350000.0000").unwrap(),
            currency: "IDR".into(),
            idempotency_key: "wh-e2e-va-001".into(),
            external_reference: Some("VA-E2E-999".into()),
            trace_id: "trace-e2e-va-resume".into(),
        },
    )
    .await
    .expect("settle VA payment");
    assert_eq!(settlement.invoice_status, "paid");

    // Subscription is immediately active and service.resumed job is queued
    let sub_status: String =
        sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
            .fetch_one(&erp_pool)
            .await
            .unwrap();
    assert_eq!(sub_status, "active");

    // Sync FreeRADIUS back to active profile & send CoA-Request to BRAS
    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("pw123"))
        .await
        .expect("resume radius sync");
    let resume_jobs = claim_due_provisioning_jobs(&erp_pool, Utc::now(), 5)
        .await
        .expect("claim resume job");
    assert_eq!(resume_jobs.len(), 1);
    assert_eq!(resume_jobs[0].event_type, "service.resumed");
    let resume_res = execute_provisioning_job(&erp_pool, &resume_jobs[0], &secret, 2000, 1, 30)
        .await
        .expect("exec resume coa");
    assert_eq!(resume_res.status, "succeeded");
    assert_eq!(resume_res.nas_response_code.as_deref(), Some("CoA-ACK"));

    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(60),
        "auto-resume must complete in < 60s, took {:?}",
        elapsed
    );

    let auth_resumed =
        verify_pppoe_auth_against_radius_db(&radius_pool, "e2e.auto@telcore.id", "pw123")
            .await
            .expect("auth resumed");
    assert!(auth_resumed.accepted);
    assert_eq!(auth_resumed.groups, vec!["prof-100m".to_string()]);

    bras_handle.await.expect("bras task");
    radius_pool.close().await;
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {radius_db} WITH (FORCE)"))
        .execute(&admin_pool)
        .await;
}
