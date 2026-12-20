use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::{LeadChannel, LeadStatus, ServiceChangeEffectiveMode, ServiceChangeType};
use telcore_db::crm::crm_pipeline::*;
use uuid::Uuid;

use std::str::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal")
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
}

#[sqlx::test(migrations = "./migrations")]
async fn odp_gps_coverage_returns_nearest_odps_with_accurate_available_ports(pool: PgPool) {
    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('CRM-MDN', 'Medan') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pop_id: Uuid = sqlx::query_scalar("INSERT INTO network_pops (branch_id, code, name) VALUES ($1, 'POP-MDN-1', 'POP Medan') RETURNING id").bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("pop");

    let dev_id: Uuid = sqlx::query_scalar(
        "INSERT INTO network_devices (pop_id, code, name, role, vendor, management_ip)
         VALUES ($1, 'OLT-MDN-1', 'OLT 1', 'olt', 'Huawei', '10.10.0.1'::inet) RETURNING id",
    )
    .bind(pop_id)
    .fetch_one(&pool)
    .await
    .expect("dev");

    let pon_id: Uuid = sqlx::query_scalar(
        "INSERT INTO olt_pon_ports (olt_device_id, slot_number, port_number, label)
         VALUES ($1, 1, 1, 'gpon-1/1') RETURNING id",
    )
    .bind(dev_id)
    .fetch_one(&pool)
    .await
    .expect("pon");

    let odc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO odc_cabinets (pop_id, olt_pon_port_id, code, name, splitter_ratio)
         VALUES ($1, $2, 'ODC-MDN-1', 'ODC 1', '1:4') RETURNING id",
    )
    .bind(pop_id)
    .bind(pon_id)
    .fetch_one(&pool)
    .await
    .expect("odc");

    // ODP-NEAR (~111m away, capacity 8, 1 active port -> 7 available)
    let odp_near: Uuid = sqlx::query_scalar("INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address)
         VALUES ($1, 'ODP-NEAR', 'ODP Dekat', '1:8', 8, 3.596200, 98.672200, 'Jl. Dekat') RETURNING id").bind(odc_id)
    .fetch_one(&pool)
    .await
    .expect("odp near");

    // ODP-FAR (~444m away, capacity 8, 0 used -> 8 available)
    let _odp_far: Uuid = sqlx::query_scalar("INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address)
         VALUES ($1, 'ODP-FAR', 'ODP Jauh', '1:8', 8, 3.599200, 98.672200, 'Jl. Jauh') RETURNING id").bind(odc_id)
    .fetch_one(&pool)
    .await
    .expect("odp far");

    // Assign 1 active subscription to ODP-NEAR port 1
    let pkg_id: Uuid = sqlx::query_scalar("INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('CRM-P1', 'Fiber 50', 50, 50, 0, 250000, 'silver', 'prof-50') RETURNING id")
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let cust_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CRM-C1', 'residential', 'Existing User', '0812000111', 'Medan') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar("INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Medan') RETURNING id").bind(cust_id).bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar("INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('CRM-S1', $1, $2, $3, 'active') RETURNING id").bind(cust_id).bind(loc_id).bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");
    sqlx::query(
        "INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, status)
         VALUES ($1, $2, 1, 'active')",
    )
    .bind(sub_id)
    .bind(odp_near)
    .execute(&pool)
    .await
    .expect("assign odp");

    // Check coverage from (3.595200, 98.672200) within 1000m
    let results = check_odp_coverage(&pool, 3.595200, 98.672200, 1000.0, 5)
        .await
        .expect("check coverage");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].code, "ODP-NEAR");
    assert_eq!(results[0].used_ports, 1);
    assert_eq!(results[0].available_ports, 7);
    assert!(results[0].straight_line_meters < results[1].straight_line_meters);
    assert_eq!(results[1].code, "ODP-FAR");
    assert_eq!(results[1].available_ports, 8);
}

#[sqlx::test(migrations = "./migrations")]
async fn lead_conversion_creates_pending_install_subscription_and_supports_changes_and_baa(
    pool: PgPool,
) {
    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('CRM-B2', 'Medan Barat') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pkg50: Uuid = sqlx::query_scalar("INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('CRM-50', 'Fiber 50', 50, 50, 0, 300000, 'silver', 'prof-50') RETURNING id")
    .fetch_one(&pool)
    .await
    .expect("pkg50");

    let pkg100: Uuid = sqlx::query_scalar("INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('CRM-100', 'Fiber 100', 100, 100, 0, 450000, 'gold', 'prof-100') RETURNING id")
    .fetch_one(&pool)
    .await
    .expect("pkg100");

    let lead = create_lead(
        &pool,
        CreateLeadInput {
            lead_code: Some("LD-TEST-01".into()),
            full_name: "Rina Kusuma".into(),
            company_name: None,
            customer_type: Some("residential".into()),
            phone: "081377778888".into(),
            email: Some("rina@example.com".into()),
            installation_address: "Jl. Iskandar Muda No. 5, Medan".into(),
            latitude: Some(dec("3.589000")),
            longitude: Some(dec("98.660000")),
            branch_id,
            desired_package_id: Some(pkg50),
            channel: LeadChannel::Whatsapp,
            assigned_sales_id: None,
            notes: Some("Tertarik paket 50Mbps".into()),
        },
    )
    .await
    .expect("create lead");
    assert_eq!(lead.status, "new");

    // Transition New -> Survey -> Qualified
    let lead = transition_lead(
        &pool,
        lead.id,
        TransitionLeadInput {
            to_status: LeadStatus::Survey,
            lost_reason: None,
            assigned_sales_id: None,
            notes: None,
        },
    )
    .await
    .expect("to survey");
    assert_eq!(lead.status, "survey");

    let lead = transition_lead(
        &pool,
        lead.id,
        TransitionLeadInput {
            to_status: LeadStatus::Qualified,
            lost_reason: None,
            assigned_sales_id: None,
            notes: None,
        },
    )
    .await
    .expect("to qualified");
    assert_eq!(lead.status, "qualified");

    // Convert Qualified -> Converted => automatically creates Pending Install subscription!
    let conv = convert_lead_to_subscription(
        &pool,
        lead.id,
        ConvertLeadInput {
            package_id: None,
            lock_in_months: Some(12),
            contract_start_date: Some(d(2026, 12, 1)),
            early_termination_penalty_percent: Some(dec("100")),
            actor_id: None,
            actor_username: Some("sales_1".into()),
            request_id: "req-conv-1".into(),
        },
    )
    .await
    .expect("convert lead");
    assert_eq!(conv.lead.status, "converted");
    assert_eq!(conv.subscription_status, "pending_install");

    let db_sub_status: String =
        sqlx::query_scalar("SELECT status FROM subscriptions WHERE id = $1")
            .bind(conv.subscription_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_sub_status, "pending_install");

    // Activate subscription, then test immediate prorata upgrade, relocation WO, and BAA PDF
    sqlx::query("UPDATE subscriptions SET status = 'active' WHERE id = $1")
        .bind(conv.subscription_id)
        .execute(&pool)
        .await
        .unwrap();

    let upgrade = submit_service_change(
        &pool,
        SubmitServiceChangeInput {
            subscription_id: conv.subscription_id,
            change_type: ServiceChangeType::Upgrade,
            effective_mode: Some(ServiceChangeEffectiveMode::ImmediateProrata),
            target_package_id: Some(pkg100),
            effective_date: Some(d(2026, 12, 16)),
            new_address: None,
            new_latitude: None,
            new_longitude: None,
            suspend_start_date: None,
            suspend_end_date: None,
            reason: Some("Butuh bandwidth lebih besar".into()),
            requested_by: None,
            request_id: "req-chg-1".into(),
        },
    )
    .await
    .expect("upgrade");
    assert_eq!(upgrade.status, "applied");
    assert!(upgrade.prorata_delta_amount > Decimal::ZERO);

    let reloc = submit_service_change(
        &pool,
        SubmitServiceChangeInput {
            subscription_id: conv.subscription_id,
            change_type: ServiceChangeType::Relocation,
            effective_mode: None,
            target_package_id: None,
            effective_date: None,
            new_address: Some("Jl. Sisingamangaraja No. 99, Medan".into()),
            new_latitude: Some(dec("3.570000")),
            new_longitude: Some(dec("98.690000")),
            suspend_start_date: None,
            suspend_end_date: None,
            reason: Some("Pindah rumah".into()),
            requested_by: None,
            request_id: "req-reloc-1".into(),
        },
    )
    .await
    .expect("relocation");
    assert_eq!(reloc.status, "work_order_triggered");

    // Early termination penalty (6 months remaining on 450,000 MRC after upgrade)
    let penalty =
        calculate_subscription_early_termination(&pool, conv.subscription_id, d(2027, 6, 1))
            .await
            .expect("penalty");
    assert_eq!(penalty.remaining_months, 6);
    assert_eq!(penalty.penalty_amount, dec("2700000.0000"));

    // Generate digital BAA PDF
    let (baa, pdf) = generate_baa_certificate(
        &pool,
        GenerateBaaInput {
            subscription_id: conv.subscription_id,
            activation_date: d(2026, 12, 20),
            technician_name: "Teknisi Andi".into(),
            customer_signer_name: "Rina Kusuma".into(),
            lock_in_months: Some(12),
            created_by: None,
            actor_username: Some("tech_1".into()),
            request_id: "req-baa-1".into(),
        },
    )
    .await
    .expect("baa");
    assert!(baa.baa_number.starts_with("BAA/2026/12/"));
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    assert_eq!(baa.pdf_size_bytes as usize, pdf.len());
}
