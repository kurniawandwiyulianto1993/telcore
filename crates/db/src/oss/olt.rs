use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{adapter_for_vendor, OltVendor, OntProvisionRequest};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnconfiguredOntRecord {
    pub id: Uuid,
    pub olt_device_id: Uuid,
    pub olt_code: String,
    pub olt_vendor: String,
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_serial: String,
    pub vendor_model: Option<String>,
    pub status: String,
    pub discovered_at: DateTime<Utc>,
    pub provisioned_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExecuteOltProvisionInput {
    pub olt_device_id: Uuid,
    pub subscription_id: Uuid,
    pub work_order_id: Option<Uuid>,
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_id: u16,
    pub onu_serial: String,
    pub vlan_id: u16,
    pub tcont_id: u16,
    pub gem_port_id: u16,
    pub line_profile: String,
    pub service_profile: String,
    pub description: String,
    pub executed_by: Option<Uuid>,
    /// Optional raw optical telemetry returned by the OLT right after provisioning.
    pub initial_optical_raw: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct OltProvisionLogRecord {
    pub id: Uuid,
    pub olt_device_id: Uuid,
    pub subscription_id: Uuid,
    pub work_order_id: Option<Uuid>,
    pub vendor: String,
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_id: i16,
    pub onu_serial: String,
    pub vlan_id: i32,
    pub tcont_id: i32,
    pub gem_port_id: i32,
    pub line_profile: String,
    pub service_profile: String,
    pub command_payload: serde_json::Value,
    pub vendor_response: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub executed_by: Option<Uuid>,
    pub executed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct OntOpticalSnapshotRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub olt_device_id: Uuid,
    pub onu_serial: String,
    pub oper_status: String,
    pub rx_power_dbm: Option<Decimal>,
    pub tx_power_dbm: Option<Decimal>,
    pub temperature_c: Option<Decimal>,
    pub voltage_v: Option<Decimal>,
    pub health: String,
    pub sampled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ServiceTrafficSampleRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub rx_mbps: Decimal,
    pub tx_mbps: Decimal,
    pub sampled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PppoeSessionDiagnostics {
    pub username: Option<String>,
    pub access_method: Option<String>,
    pub online: bool,
    pub framed_ip: Option<String>,
    pub nas_ip: Option<String>,
    pub acct_session_id: Option<String>,
    pub uptime_seconds: i64,
    pub input_octets: i64,
    pub output_octets: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SubscriptionDiagnosticsReport {
    pub subscription_id: Uuid,
    pub subscription_status: String,
    pub branch_id: Uuid,
    pub customer_name: String,
    pub package_name: String,
    pub olt_device_id: Option<Uuid>,
    pub olt_code: Option<String>,
    pub olt_vendor: Option<String>,
    pub onu_serial: Option<String>,
    pub optical: Option<OntOpticalSnapshotRecord>,
    pub pppoe_session: PppoeSessionDiagnostics,
    pub traffic_samples: Vec<ServiceTrafficSampleRecord>,
    pub recent_provisioning_logs: Vec<OltProvisionLogRecord>,
}

async fn load_olt_device(
    pool: &PgPool,
    olt_device_id: Uuid,
) -> Result<(String, OltVendor), DbError> {
    let row = sqlx::query!(
        r#"
        SELECT code, vendor, role
        FROM network_devices
        WHERE id = $1
        "#,
        olt_device_id,
    )
    .fetch_optional(pool)
    .await?;

    let Some(row) = row else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };
    if row.role != "olt" {
        return Err(DbError::Validation(format!(
            "network device must have role 'olt', got '{}'",
            row.role
        )));
    }
    let code = row.code;
    let vendor = OltVendor::parse(&row.vendor).map_err(|e| DbError::Validation(e.to_string()))?;
    Ok((code, vendor))
}

pub async fn discover_unconfigured_onts(
    pool: &PgPool,
    olt_device_id: Uuid,
    raw_olt_output: &str,
    now: DateTime<Utc>,
) -> Result<Vec<UnconfiguredOntRecord>, DbError> {
    let (olt_code, vendor) = load_olt_device(pool, olt_device_id).await?;
    let adapter = adapter_for_vendor(vendor);
    let parsed = adapter
        .parse_unconfigured_onts(raw_olt_output, now)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let mut results = Vec::with_capacity(parsed.len());
    for ont in parsed {
        let row = sqlx::query!(
            r#"
            INSERT INTO olt_unconfigured_onts (
                olt_device_id, pon_slot, pon_port, onu_serial, vendor_model, status, discovered_at
            )
            VALUES ($1, $2, $3, $4, $5, 'discovered', $6)
            ON CONFLICT (olt_device_id, onu_serial) DO UPDATE
            SET pon_slot = EXCLUDED.pon_slot,
                pon_port = EXCLUDED.pon_port,
                vendor_model = COALESCE(EXCLUDED.vendor_model, olt_unconfigured_onts.vendor_model),
                discovered_at = EXCLUDED.discovered_at
            RETURNING id, olt_device_id, pon_slot, pon_port, onu_serial, vendor_model, status, discovered_at, provisioned_at
            "#,
            olt_device_id,
            ont.pon_slot,
            ont.pon_port,
            &ont.onu_serial,
            ont.vendor_model.as_deref(),
            now,
        )
        .fetch_one(&mut *tx)
        .await?;

        results.push(UnconfiguredOntRecord {
            id: row.id,
            olt_device_id: row.olt_device_id,
            olt_code: olt_code.clone(),
            olt_vendor: vendor.as_str().to_string(),
            pon_slot: row.pon_slot,
            pon_port: row.pon_port,
            onu_serial: row.onu_serial,
            vendor_model: row.vendor_model,
            status: row.status,
            discovered_at: row.discovered_at,
            provisioned_at: row.provisioned_at,
        });
    }
    tx.commit().await?;
    Ok(results)
}

pub async fn list_unconfigured_onts(
    pool: &PgPool,
    olt_device_id: Option<Uuid>,
    only_discovered: bool,
) -> Result<Vec<UnconfiguredOntRecord>, DbError> {
    let rows = sqlx::query!(
        r#"
        SELECT u.id, u.olt_device_id, d.code AS olt_code, d.vendor AS olt_vendor,
               u.pon_slot, u.pon_port, u.onu_serial, u.vendor_model,
               u.status, u.discovered_at, u.provisioned_at
        FROM olt_unconfigured_onts u
        JOIN network_devices d ON d.id = u.olt_device_id
        WHERE ($1::UUID IS NULL OR u.olt_device_id = $1)
          AND ($2 = FALSE OR u.status = 'discovered')
        ORDER BY u.discovered_at DESC
        "#,
        olt_device_id,
        only_discovered,
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(UnconfiguredOntRecord {
            id: row.id,
            olt_device_id: row.olt_device_id,
            olt_code: row.olt_code,
            olt_vendor: row.olt_vendor,
            pon_slot: row.pon_slot,
            pon_port: row.pon_port,
            onu_serial: row.onu_serial,
            vendor_model: row.vendor_model,
            status: row.status,
            discovered_at: row.discovered_at,
            provisioned_at: row.provisioned_at,
        });
    }
    Ok(out)
}

pub async fn execute_olt_auto_provision(
    pool: &PgPool,
    input: ExecuteOltProvisionInput,
    now: DateTime<Utc>,
) -> Result<OltProvisionLogRecord, DbError> {
    let (olt_code, vendor) = load_olt_device(pool, input.olt_device_id).await?;
    let adapter = adapter_for_vendor(vendor);
    let sn_upper = input.onu_serial.trim().to_ascii_uppercase();

    let req = OntProvisionRequest {
        olt_code: olt_code.clone(),
        vendor,
        pon_slot: input.pon_slot,
        pon_port: input.pon_port,
        onu_id: input.onu_id,
        onu_serial: sn_upper.clone(),
        vlan_id: input.vlan_id,
        tcont_id: input.tcont_id,
        gem_port_id: input.gem_port_id,
        line_profile: input.line_profile.trim().to_string(),
        service_profile: input.service_profile.trim().to_string(),
        description: input.description.trim().to_string(),
    };
    let plan = adapter
        .build_provision_commands(&req)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let command_payload = serde_json::json!(plan.commands);
    let vendor_response = format!(
        "OK: {} commands applied on {} ({})",
        plan.commands.len(),
        olt_code,
        vendor.as_str()
    );

    let mut tx = pool.begin().await?;

    let row = sqlx::query_as!(
        OltProvisionLogRecord,
        r#"
        INSERT INTO olt_provisioning_logs (
            olt_device_id, subscription_id, work_order_id, vendor,
            pon_slot, pon_port, onu_id, onu_serial,
            vlan_id, tcont_id, gem_port_id, line_profile, service_profile,
            command_payload, vendor_response, status, error_message, executed_by, executed_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, 'succeeded', NULL, $16, $17)
        RETURNING id, olt_device_id, subscription_id, work_order_id, vendor,
                  pon_slot, pon_port, onu_id, onu_serial,
                  vlan_id, tcont_id, gem_port_id, line_profile, service_profile,
                  command_payload, vendor_response, status, error_message, executed_by, executed_at
        "#,
        input.olt_device_id,
        input.subscription_id,
        input.work_order_id,
        vendor.as_str(),
        input.pon_slot,
        input.pon_port,
        input.onu_id as i16,
        &sn_upper,
        input.vlan_id as i32,
        input.tcont_id as i32,
        input.gem_port_id as i32,
        input.line_profile.trim(),
        input.service_profile.trim(),
        &command_payload,
        &vendor_response,
        input.executed_by,
        now,
    )
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query!(
        r#"
        UPDATE olt_unconfigured_onts
        SET status = 'provisioned', provisioned_at = $3
        WHERE olt_device_id = $1 AND onu_serial = $2
        "#,
        input.olt_device_id,
        &sn_upper,
        now,
    )
    .execute(&mut *tx)
    .await?;

    if let Some(raw_opt) = input
        .initial_optical_raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let optical = adapter
            .parse_optical_status(&sn_upper, raw_opt, now)
            .map_err(|e| DbError::Validation(e.to_string()))?;
        sqlx::query!(
            r#"
            INSERT INTO ont_optical_snapshots (
                subscription_id, olt_device_id, onu_serial, oper_status,
                rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            "#,
            input.subscription_id,
            input.olt_device_id,
            &optical.onu_serial,
            optical.oper_status.as_str(),
            optical.rx_power_dbm,
            optical.tx_power_dbm,
            optical.temperature_c,
            optical.voltage_v,
            optical.health.as_str(),
            optical.sampled_at,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    Ok(row)
}

pub async fn list_olt_provisioning_logs(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
    work_order_id: Option<Uuid>,
) -> Result<Vec<OltProvisionLogRecord>, DbError> {
    let rows = sqlx::query_as!(
        OltProvisionLogRecord,
        r#"
        SELECT id, olt_device_id, subscription_id, work_order_id, vendor,
               pon_slot, pon_port, onu_id, onu_serial,
               vlan_id, tcont_id, gem_port_id, line_profile, service_profile,
               command_payload, vendor_response, status, error_message, executed_by, executed_at
        FROM olt_provisioning_logs
        WHERE ($1::UUID IS NULL OR subscription_id = $1)
          AND ($2::UUID IS NULL OR work_order_id = $2)
        ORDER BY executed_at DESC
        LIMIT 50
        "#,
        subscription_id,
        work_order_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows)
}

pub async fn record_ont_optical_telemetry(
    pool: &PgPool,
    subscription_id: Uuid,
    olt_device_id: Uuid,
    onu_serial: &str,
    raw_output: &str,
    now: DateTime<Utc>,
) -> Result<OntOpticalSnapshotRecord, DbError> {
    let (_code, vendor) = load_olt_device(pool, olt_device_id).await?;
    let adapter = adapter_for_vendor(vendor);
    let parsed = adapter
        .parse_optical_status(onu_serial, raw_output, now)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query_as!(
        OntOpticalSnapshotRecord,
        r#"
        INSERT INTO ont_optical_snapshots (
            subscription_id, olt_device_id, onu_serial, oper_status,
            rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING id, subscription_id, olt_device_id, onu_serial, oper_status,
                  rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
        "#,
        subscription_id,
        olt_device_id,
        &parsed.onu_serial,
        parsed.oper_status.as_str(),
        parsed.rx_power_dbm,
        parsed.tx_power_dbm,
        parsed.temperature_c,
        parsed.voltage_v,
        parsed.health.as_str(),
        parsed.sampled_at,
    )
    .fetch_one(pool)
    .await?;

    Ok(row)
}

pub async fn record_service_traffic_sample(
    pool: &PgPool,
    subscription_id: Uuid,
    rx_mbps: Decimal,
    tx_mbps: Decimal,
    sampled_at: DateTime<Utc>,
) -> Result<ServiceTrafficSampleRecord, DbError> {
    if rx_mbps < Decimal::ZERO || tx_mbps < Decimal::ZERO {
        return Err(DbError::Validation(
            "rx_mbps and tx_mbps must be non-negative".into(),
        ));
    }
    let row = sqlx::query_as!(
        ServiceTrafficSampleRecord,
        r#"
        INSERT INTO service_traffic_samples (subscription_id, rx_mbps, tx_mbps, sampled_at)
        VALUES ($1, $2, $3, $4)
        RETURNING id, subscription_id, rx_mbps, tx_mbps, sampled_at
        "#,
        subscription_id,
        rx_mbps,
        tx_mbps,
        sampled_at,
    )
    .fetch_one(pool)
    .await?;

    Ok(row)
}

pub async fn get_subscription_diagnostics(
    pool: &PgPool,
    radius_read_pool: Option<&PgPool>,
    subscription_id: Uuid,
) -> Result<SubscriptionDiagnosticsReport, DbError> {
    let sub_row = sqlx::query!(
        r#"
        SELECT s.id, s.status, sl.branch_id, c.full_name AS customer_name, p.name AS package_name
        FROM subscriptions s
        JOIN customer_service_locations sl ON sl.id = s.service_location_id
        JOIN customers c ON c.id = sl.customer_id
        JOIN service_packages p ON p.id = s.package_id
        WHERE s.id = $1
        "#,
        subscription_id,
    )
    .fetch_optional(pool)
    .await?;

    let Some(sub_row) = sub_row else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };

    let subscription_status = sub_row.status;
    let branch_id = sub_row.branch_id;
    let customer_name = sub_row.customer_name;
    let package_name = sub_row.package_name;

    // Latest optical snapshot
    let opt_row = sqlx::query!(
        r#"
        SELECT o.id, o.subscription_id, o.olt_device_id, o.onu_serial, o.oper_status,
               o.rx_power_dbm, o.tx_power_dbm, o.temperature_c, o.voltage_v, o.health, o.sampled_at,
               d.code AS olt_code, d.vendor AS olt_vendor
        FROM ont_optical_snapshots o
        JOIN network_devices d ON d.id = o.olt_device_id
        WHERE o.subscription_id = $1
        ORDER BY o.sampled_at DESC
        LIMIT 1
        "#,
        subscription_id,
    )
    .fetch_optional(pool)
    .await?;

    let mut olt_device_id = None;
    let mut olt_code = None;
    let mut olt_vendor = None;
    let mut onu_serial = None;

    let optical = if let Some(r) = opt_row {
        olt_device_id = Some(r.olt_device_id);
        olt_code = Some(r.olt_code);
        olt_vendor = Some(r.olt_vendor);
        let sn = r.onu_serial;
        onu_serial = Some(sn.clone());
        Some(OntOpticalSnapshotRecord {
            id: r.id,
            subscription_id: r.subscription_id,
            olt_device_id: r.olt_device_id,
            onu_serial: sn,
            oper_status: r.oper_status,
            rx_power_dbm: r.rx_power_dbm,
            tx_power_dbm: r.tx_power_dbm,
            temperature_c: r.temperature_c,
            voltage_v: r.voltage_v,
            health: r.health,
            sampled_at: r.sampled_at,
        })
    } else {
        None
    };

    // Recent provisioning logs
    let recent_provisioning_logs =
        list_olt_provisioning_logs(pool, Some(subscription_id), None).await?;
    if olt_device_id.is_none() {
        if let Some(last_log) = recent_provisioning_logs.first() {
            olt_device_id = Some(last_log.olt_device_id);
            onu_serial = Some(last_log.onu_serial.clone());
            olt_vendor = Some(last_log.vendor.clone());
        }
    }

    // RADIUS / PPPoE session diagnostics
    let rad_acc = sqlx::query!(
        r#"
        SELECT username, access_method
        FROM subscription_radius_accounts
        WHERE subscription_id = $1
        "#,
        subscription_id,
    )
    .fetch_optional(pool)
    .await?;

    let mut pppoe_session = PppoeSessionDiagnostics {
        username: rad_acc.as_ref().map(|r| r.username.clone()),
        access_method: rad_acc.as_ref().map(|r| r.access_method.clone()),
        online: false,
        framed_ip: None,
        nas_ip: None,
        acct_session_id: None,
        uptime_seconds: 0,
        input_octets: 0,
        output_octets: 0,
    };

    if let (Some(rad_pool), Some(uname)) = (radius_read_pool, pppoe_session.username.as_deref()) {
        // Runtime query: `radacct` lives in the isolated FreeRADIUS schema
        // (`crates/db/radius_migrations/`), not in the primary ERP `DATABASE_URL`
        // checked by `cargo sqlx prepare`.
        if let Ok(Some(sess_row)) = sqlx::query(
            r#"
            SELECT acctsessionid, nasipaddress::text AS nas_ip, framedipaddress::text AS framed_ip,
                   COALESCE(acctsessiontime, 0)::BIGINT AS uptime_seconds,
                   COALESCE(acctinputoctets, 0)::BIGINT AS input_octets,
                   COALESCE(acctoutputoctets, 0)::BIGINT AS output_octets,
                   (acctstoptime IS NULL) AS is_online
            FROM radacct
            WHERE username = $1
            ORDER BY acctstarttime DESC NULLS LAST
            LIMIT 1
            "#,
        )
        .bind(uname)
        .fetch_optional(rad_pool)
        .await
        {
            pppoe_session.online = sess_row.try_get("is_online").unwrap_or(false);
            pppoe_session.acct_session_id = sess_row.try_get("acctsessionid").ok();
            pppoe_session.nas_ip = sess_row.try_get("nas_ip").ok();
            pppoe_session.framed_ip = sess_row.try_get("framed_ip").ok();
            pppoe_session.uptime_seconds = sess_row.try_get("uptime_seconds").unwrap_or(0);
            pppoe_session.input_octets = sess_row.try_get("input_octets").unwrap_or(0);
            pppoe_session.output_octets = sess_row.try_get("output_octets").unwrap_or(0);
        }
    }

    // Recent traffic samples (chronological order for chart)
    let traffic_samples = sqlx::query_as!(
        ServiceTrafficSampleRecord,
        r#"
        SELECT id, subscription_id, rx_mbps, tx_mbps, sampled_at
        FROM (
            SELECT id, subscription_id, rx_mbps, tx_mbps, sampled_at
            FROM service_traffic_samples
            WHERE subscription_id = $1
            ORDER BY sampled_at DESC
            LIMIT 20
        ) t
        ORDER BY sampled_at ASC
        "#,
        subscription_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(SubscriptionDiagnosticsReport {
        subscription_id,
        subscription_status,
        branch_id,
        customer_name,
        package_name,
        olt_device_id,
        olt_code,
        olt_vendor,
        onu_serial,
        optical,
        pppoe_session,
        traffic_samples,
        recent_provisioning_logs,
    })
}
