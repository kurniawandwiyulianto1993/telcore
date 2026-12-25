use chrono::Utc;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_db::oss::olt::*;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn olt_discovery_autoprovisioning_logging_and_one_click_diagnostics(pool: PgPool) {
    let now = Utc::now();
    let branch_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'OLT1', 'Cabang OLT', true)",
    )
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("branch");

    let pop_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-OLT1', 'POP Utama')",
    )
    .bind(pop_id)
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("pop");

    let olt_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-ZTE-01', 'ZTE C320', 'olt', 'ZTE', '10.99.0.10'::inet)",
    )
    .bind(olt_id)
    .bind(pop_id)
    .execute(&pool)
    .await
    .expect("olt");

    // Customer + service location + package + subscription
    let cust_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO customers (id, customer_code, customer_type, full_name, nik, phone, email, billing_address) VALUES ($1, 'CUST-OLT-1', 'residential', 'Andi Fiber', '3201010101010001', '08123456789', 'andi@example.id', 'Jl. Merdeka 1')",
    )
    .bind(cust_id)
    .execute(&pool)
    .await
    .expect("customer");

    let loc_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Merdeka 1')",
    )
    .bind(loc_id)
    .bind(cust_id)
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("loc");

    let pkg_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-100', 'Fiber 100Mbps', 100, 50, 'IDR', 150000.0000, 350000.0000, 'silver', 'prof-100m')",
    )
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("pkg");

    let sub_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, 'SUB-OLT-1', $2, $3, $4, 'active', 'calendar_first', 'prepaid')",
    )
    .bind(sub_id)
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("sub");

    // 1. Discover unconfigured ONT on ZTE OLT
    let discovered = discover_unconfigured_onts(
        &pool,
        olt_id,
        "gpon-onu_1/1/3:1   ZTEGC8A99887   F670L",
        now,
    )
    .await
    .expect("discover");
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].onu_serial, "ZTEGC8A99887");
    assert_eq!(discovered[0].status, "discovered");

    // 2. Execute auto-provisioning with initial optical snapshot
    let log = execute_olt_auto_provision(
        &pool,
        ExecuteOltProvisionInput {
            olt_device_id: olt_id,
            subscription_id: sub_id,
            work_order_id: None,
            pon_slot: 1,
            pon_port: 3,
            onu_id: 12,
            onu_serial: "ZTEGC8A99887".into(),
            vlan_id: 210,
            tcont_id: 1,
            gem_port_id: 1,
            line_profile: "LP-100M".into(),
            service_profile: "SP-FTTH".into(),
            description: "Andi Fiber".into(),
            executed_by: None,
            initial_optical_raw: Some(
                "status=online rx_dbm=-18.40 tx_dbm=2.10 temp_c=41.0 volt_v=3.30".into(),
            ),
        },
        now,
    )
    .await
    .expect("provision");
    assert_eq!(log.vendor, "zte");
    assert_eq!(log.status, "succeeded");
    assert!(!log.command_payload.as_array().expect("cmds").is_empty());

    // Discovered ONT is now marked provisioned
    let remaining = list_unconfigured_onts(&pool, Some(olt_id), true)
        .await
        .expect("list");
    assert!(remaining.is_empty());

    // 3. Record traffic samples & fetch one-click diagnostics panel
    record_service_traffic_sample(
        &pool,
        sub_id,
        Decimal::new(4250, 2),
        Decimal::new(1120, 2),
        now,
    )
    .await
    .expect("traffic");
    let diag = get_subscription_diagnostics(&pool, None, sub_id)
        .await
        .expect("diag");
    assert_eq!(diag.customer_name, "Andi Fiber");
    assert_eq!(diag.olt_code.as_deref(), Some("OLT-ZTE-01"));
    let opt = diag.optical.expect("optical");
    assert_eq!(opt.health, "optimal");
    assert_eq!(opt.rx_power_dbm, Some(Decimal::new(-1840, 2)));
    assert_eq!(diag.traffic_samples.len(), 1);
    assert_eq!(diag.recent_provisioning_logs.len(), 1);
}
