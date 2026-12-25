use sqlx::{postgres::PgPoolOptions, PgPool};
use telcore_core::AccessMethod;
use telcore_core::{AllocationKind, IpamPurpose};
use telcore_db::oss::network::{
    allocate_ipam, create_ipam_prefix, AllocateIpamInput, CreateIpamPrefixInput,
};
use telcore_db::oss::radius::*;
use uuid::Uuid;

async fn create_isolated_radius_db() -> (String, PgPool) {
    let base_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .expect("DATABASE_URL must contain /dbname");
    let admin_url = format!("{prefix}/postgres");
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&admin_url)
        .await
        .expect("connect postgres admin db");

    let db_name = format!("radius_iso_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {db_name}"))
        .execute(&admin_pool)
        .await
        .expect("create isolated radius test database");
    admin_pool.close().await;

    let radius_url = format!("{prefix}/{db_name}");
    let radius_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&radius_url)
        .await
        .expect("connect isolated radius db");
    run_radius_migrations(&radius_pool)
        .await
        .expect("run radius migrations");
    (db_name, radius_pool)
}

async fn drop_isolated_radius_db(db_name: &str, radius_pool: PgPool) {
    radius_pool.close().await;
    let base_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .expect("DATABASE_URL must contain /dbname");
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&format!("{prefix}/postgres"))
        .await
        .expect("connect postgres admin db");
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {db_name} WITH (FORCE)"))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;
}

async fn seed_subscription(erp_pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
    let suffix = &Uuid::new_v4().to_string()[..6];
    let branch_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO branches (code, name) VALUES ($1, 'Cabang Radius') RETURNING id"#,
        format!("RBR-{suffix}")
    )
    .fetch_one(erp_pool)
    .await
    .expect("branch");

    let pkg_50_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
               VALUES ($1, 'Fiber 50M', 50, 25, 'IDR', 100000, 250000, 'gold', 'prof-50m') RETURNING id"#,
        format!("RPKG50-{suffix}")
    )
    .fetch_one(erp_pool)
    .await
    .expect("pkg50");

    let pkg_100_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
               VALUES ($1, 'Fiber 100M', 100, 50, 'IDR', 100000, 400000, 'gold', 'prof-100m') RETURNING id"#,
        format!("RPKG100-{suffix}")
    )
    .fetch_one(erp_pool)
    .await
    .expect("pkg100");

    let cust_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
               VALUES ($1, 'residential', 'Budi AAA', '08123456789', 'Jakarta') RETURNING id"#,
        format!("RCUST-{suffix}")
    )
    .fetch_one(erp_pool)
    .await
    .expect("cust");

    let loc_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
               VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id"#,
        cust_id,
        branch_id
    )
    .fetch_one(erp_pool)
    .await
    .expect("loc");

    let sub_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
               VALUES ($1, $2, $3, $4, 'active') RETURNING id"#,
        format!("RSUB-{suffix}"),
        cust_id,
        loc_id,
        pkg_50_id
    )
    .fetch_one(erp_pool)
    .await
    .expect("sub");

    (branch_id, sub_id, pkg_50_id, pkg_100_id)
}

#[sqlx::test(migrations = "./migrations")]
async fn freeradius_auth_and_active_sessions_survive_erp_db_shutdown(erp_pool: PgPool) {
    let (radius_db_name, radius_pool) = create_isolated_radius_db().await;
    let (branch_id, sub_id, _, _) = seed_subscription(&erp_pool).await;

    let pfx = create_ipam_prefix(
        &erp_pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: None,
            name: "Radius Static v4".into(),
            prefix: "103.55.10.0/24".into(),
            purpose: IpamPurpose::StaticIpv4,
            pool_name: Some("POOL-STATIC".into()),
            gateway: Some("103.55.10.1".into()),
            vlan_id: Some(100),
        },
    )
    .await
    .expect("prefix");

    allocate_ipam(
        &erp_pool,
        AllocateIpamInput {
            prefix_id: pfx.id,
            subscription_id: sub_id,
            allocated_cidr: "103.55.10.42/32".into(),
            allocation_kind: AllocationKind::StaticIpv4,
        },
    )
    .await
    .expect("alloc");

    upsert_subscription_radius_account(
        &erp_pool,
        UpsertRadiusAccountInput {
            subscription_id: sub_id,
            username: "budi.aaa@telcore.id".into(),
            access_method: AccessMethod::Pppoe,
            password_secret_id: None,
            isolation_group: Some("isolir-group".into()),
        },
    )
    .await
    .expect("radius account");

    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("Ppp0e!Pass"))
        .await
        .expect("sync");

    // Record an active PPPoE session in isolated radacct
    record_radacct_session(
        &radius_pool,
        RecordRadacctInput {
            acctsessionid: "sess-001".into(),
            acctuniqueid: "uniq-001".into(),
            username: "budi.aaa@telcore.id".into(),
            nasipaddress: "10.0.0.1".into(),
            nasportid: Some("ether1-vlan100".into()),
            acctsessiontime: 1800,
            acctinputoctets: 500_000,
            acctoutputoctets: 2_500_000,
            framedipaddress: Some("103.55.10.42".into()),
            framedipv6prefix: None,
            callingstationid: Some("AA:BB:CC:11:22:33".into()),
            is_stopped: false,
        },
    )
    .await
    .expect("radacct");

    // Simulate complete ERP / api-server / billing-worker outage by closing ERP pool
    erp_pool.close().await;
    assert!(erp_pool.is_closed());

    // New PPPoE authentication MUST still succeed against the isolated FreeRADIUS DB
    let auth =
        verify_pppoe_auth_against_radius_db(&radius_pool, "budi.aaa@telcore.id", "Ppp0e!Pass")
            .await
            .expect("auth must succeed while ERP is down");
    assert!(auth.accepted);
    assert_eq!(auth.groups, vec!["prof-50m".to_string()]);
    assert!(auth
        .replies
        .iter()
        .any(|r| r.attribute == "Framed-IP-Address" && r.value == "103.55.10.42"));

    // Active radacct sessions & quota usage remain fully operational
    let active = list_active_radacct_sessions(&radius_pool, Some("budi.aaa@telcore.id"))
        .await
        .expect("active sessions");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].framedipaddress.as_deref(), Some("103.55.10.42"));

    let usage = get_username_quota_usage(&radius_pool, "budi.aaa@telcore.id")
        .await
        .expect("quota usage");
    assert_eq!(usage.total_bytes, 3_000_000);
    assert_eq!(usage.active_sessions, 1);

    drop_isolated_radius_db(&radius_db_name, radius_pool).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn package_upgrade_static_ip_change_isolation_and_termination_sync_consistently(
    erp_pool: PgPool,
) {
    let (radius_db_name, radius_pool) = create_isolated_radius_db().await;
    let (branch_id, sub_id, _, pkg_100_id) = seed_subscription(&erp_pool).await;

    upsert_subscription_radius_account(
        &erp_pool,
        UpsertRadiusAccountInput {
            subscription_id: sub_id,
            username: "sync.user@telcore.id".into(),
            access_method: AccessMethod::Pppoe,
            password_secret_id: None,
            isolation_group: Some("isolir-group".into()),
        },
    )
    .await
    .expect("account");

    // 1. Initial 50M active sync
    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
        .await
        .expect("sync 1");
    let auth1 =
        verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
            .await
            .expect("auth 1");
    assert!(auth1.accepted);
    assert!(auth1
        .replies
        .iter()
        .any(|r| r.attribute == "Mikrotik-Rate-Limit" && r.value == "25M/50M"));

    // 2. Upgrade package to 100M + allocate static IPv4 & IPv6 PD
    sqlx::query!(
        "UPDATE subscriptions SET package_id = $1 WHERE id = $2",
        pkg_100_id,
        sub_id
    )
    .execute(&erp_pool)
    .await
    .expect("upgrade pkg");

    let v4_pfx = create_ipam_prefix(
        &erp_pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: None,
            name: "V4 Pool".into(),
            prefix: "103.66.10.0/24".into(),
            purpose: IpamPurpose::StaticIpv4,
            pool_name: None,
            gateway: None,
            vlan_id: None,
        },
    )
    .await
    .expect("v4 pfx");
    allocate_ipam(
        &erp_pool,
        AllocateIpamInput {
            prefix_id: v4_pfx.id,
            subscription_id: sub_id,
            allocated_cidr: "103.66.10.77/32".into(),
            allocation_kind: AllocationKind::StaticIpv4,
        },
    )
    .await
    .expect("v4 alloc");

    let v6_pfx = create_ipam_prefix(
        &erp_pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: None,
            name: "V6 PD Pool".into(),
            prefix: "2001:db8:cafe::/48".into(),
            purpose: IpamPurpose::Ipv6Pd,
            pool_name: None,
            gateway: None,
            vlan_id: None,
        },
    )
    .await
    .expect("v6 pfx");
    allocate_ipam(
        &erp_pool,
        AllocateIpamInput {
            prefix_id: v6_pfx.id,
            subscription_id: sub_id,
            allocated_cidr: "2001:db8:cafe:0200::/56".into(),
            allocation_kind: AllocationKind::Ipv6Pd,
        },
    )
    .await
    .expect("v6 alloc");

    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
        .await
        .expect("sync 2");
    let auth2 =
        verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
            .await
            .expect("auth 2");
    assert!(auth2.accepted);
    assert_eq!(auth2.groups, vec!["prof-100m".to_string()]);
    assert!(auth2
        .replies
        .iter()
        .any(|r| r.attribute == "Mikrotik-Rate-Limit" && r.value == "50M/100M"));
    assert!(auth2
        .replies
        .iter()
        .any(|r| r.attribute == "Framed-IP-Address" && r.value == "103.66.10.77"));
    assert!(auth2
        .replies
        .iter()
        .any(|r| r.attribute == "Delegated-IPv6-Prefix" && r.value == "2001:db8:cafe:200::/56"));

    // 3. Suspend subscription -> Isolated (isolir-group, pool-isolir, no static IP)
    sqlx::query!(
        "UPDATE subscriptions SET status = 'suspended' WHERE id = $1",
        sub_id
    )
    .execute(&erp_pool)
    .await
    .expect("suspend");
    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
        .await
        .expect("sync 3");
    let auth3 =
        verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
            .await
            .expect("auth 3");
    assert!(auth3.accepted);
    assert_eq!(auth3.groups, vec!["isolir-group".to_string()]);
    assert!(auth3
        .replies
        .iter()
        .any(|r| r.attribute == "Framed-Pool" && r.value == "pool-isolir"));
    assert!(!auth3
        .replies
        .iter()
        .any(|r| r.attribute == "Framed-IP-Address"));

    // 4. Terminate subscription -> Auth-Type := Reject
    sqlx::query!(
        "UPDATE subscriptions SET status = 'terminated' WHERE id = $1",
        sub_id
    )
    .execute(&erp_pool)
    .await
    .expect("terminate");
    sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
        .await
        .expect("sync 4");
    let auth4 =
        verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
            .await
            .expect("auth 4");
    assert!(!auth4.accepted);

    drop_isolated_radius_db(&radius_db_name, radius_pool).await;
}
