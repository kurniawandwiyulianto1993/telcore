use chrono::Utc;
use sqlx::PgPool;
use telcore_core::parse_zabbix_webhook;
use telcore_db::oss::monitoring_outage::*;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn pon_port_alert_impact_analysis_and_parent_child_mass_outage_cascade(pool: PgPool) {
    let now = Utc::now();
    let branch_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'MON1', 'Cabang Monitoring', true)",
    )
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("branch");

    // Topology: POP -> OLT -> PON Port 1/3 -> ODC -> ODP -> 2 active customer subscriptions
    let pop_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-MON1', 'POP Mon')",
    )
    .bind(pop_id)
    .bind(branch_id)
    .execute(&pool)
    .await
    .expect("pop");

    let olt_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-MON-01', 'ZTE Mon', 'olt', 'ZTE', '10.77.0.1'::inet)",
    )
    .bind(olt_id)
    .bind(pop_id)
    .execute(&pool)
    .await
    .expect("olt");

    let pon_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO olt_pon_ports (id, olt_device_id, slot_number, port_number, label) VALUES ($1, $2, 1, 3, 'GPON 1/3')",
    )
    .bind(pon_id)
    .bind(olt_id)
    .execute(&pool)
    .await
    .expect("pon");

    let odc_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO odc_cabinets (id, pop_id, olt_pon_port_id, code, name) VALUES ($1, $2, $3, 'ODC-MON-1', 'ODC Mon 1')",
    )
    .bind(odc_id)
    .bind(pop_id)
    .bind(pon_id)
    .execute(&pool)
    .await
    .expect("odc");

    let odp_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO odp_boxes (id, odc_id, code, name, port_capacity) VALUES ($1, $2, 'ODP-MON-1', 'ODP Mon 1', 8)",
    )
    .bind(odp_id)
    .bind(odc_id)
    .execute(&pool)
    .await
    .expect("odp");

    let pkg_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-MON', 'Fiber 50M', 50, 25, 'IDR', 100000, 250000, 'bronze', 'prof-50m')",
    )
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("pkg");

    let mut child_ticket_ids = Vec::new();
    for idx in 1..=2i32 {
        let cid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customers (id, customer_code, customer_type, full_name, phone, billing_address) VALUES ($1, $2, 'residential', $3, '0812000000', 'Jl. Uji')",
        )
        .bind(cid)
        .bind(format!("CUST-MON-{idx}"))
        .bind(format!("Pelanggan {idx}"))
        .execute(&pool)
        .await
        .expect("cust");

        let lid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Uji')",
        )
        .bind(lid)
        .bind(cid)
        .bind(branch_id)
        .execute(&pool)
        .await
        .expect("loc");

        let sid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, $2, $3, $4, $5, 'active', 'calendar_first', 'prepaid')",
        )
        .bind(sid)
        .bind(format!("SUB-MON-{idx}"))
        .bind(cid)
        .bind(lid)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, onu_serial, status) VALUES ($1, $2, $3, $4, 'active')",
        )
        .bind(sid)
        .bind(odp_id)
        .bind(idx)
        .bind(format!("ZTEGMON000{idx}"))
        .execute(&pool)
        .await
        .expect("odp assign");

        let child_tid: Uuid = sqlx::query_scalar(
            "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, status, impact, urgency, priority, branch_id, customer_id, subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes) VALUES ($1, 'incident', 'no_internet', 'Internet Mati', 'LOS merah', 'new', 'medium', 'high', 'p2', $2, $3, $4, '24x7', 30, 480) RETURNING id",
        )
        .bind(format!("INC-CHILD-{idx}"))
        .bind(branch_id)
        .bind(cid)
        .bind(sid)
        .fetch_one(&pool)
        .await
        .expect("child ticket");
        child_ticket_ids.push(child_tid);
    }

    // 1. Ingest Zabbix PON port down alert -> impact analysis discovers both customers automatically
    let raw = serde_json::json!({
        "event_id": "ZBX-PON-100",
        "status": "PROBLEM",
        "severity": "disaster",
        "trigger_name": "PON Port 1/3 Down",
        "olt_code": "OLT-MON-01",
        "pon_interface": "1/3",
        "message": "Optical line cut on PON 1/3"
    });
    let alert = parse_zabbix_webhook(&raw, now).expect("parse");
    let ingested = ingest_monitoring_alert(&pool, &alert, raw, "trace-mon-1", now)
        .await
        .expect("ingest");
    assert_eq!(ingested.impact.affected_count, 2);
    let parent_id = ingested.alert.incident_ticket_id.expect("parent ticket");

    // 2. Link both customer complaint tickets as children of the Parent Mass Outage Incident
    let linked = link_child_tickets_to_parent(&pool, parent_id, &child_ticket_ids)
        .await
        .expect("link");
    assert_eq!(linked, 2);

    // 3. Close Parent Incident -> atomically closes both Child Tickets, queues mass notifications & outbox event
    let cascade = close_parent_incident_and_cascade(
        &pool,
        parent_id,
        "Splicing fiber PON 1/3 selesai dan seluruh ONT kembali online",
        None,
        "trace-mon-close",
        now,
    )
    .await
    .expect("cascade");
    assert_eq!(cascade.cascaded_child_ticket_ids.len(), 2);
    assert_eq!(cascade.notifications_queued, 2);

    let closed_children: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tickets WHERE parent_ticket_id = $1 AND status = 'closed'",
    )
    .bind(parent_id)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(closed_children, 2);

    let notif_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mass_outage_notifications WHERE parent_ticket_id = $1",
    )
    .bind(parent_id)
    .fetch_one(&pool)
    .await
    .expect("notifs");
    assert_eq!(notif_count, 2);
}
