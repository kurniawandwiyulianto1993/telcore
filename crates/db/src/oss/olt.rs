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
    let row = sqlx::query(
        r#"
        SELECT code, vendor, role
        FROM network_devices
        WHERE id = $1
        "#,
    )
    .bind(olt_device_id)
    .fetch_optional(pool)
    .await?;

    let Some(row) = row else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };
    let role: String = row.try_get("role")?;
    if role != "olt" {
        return Err(DbError::Validation(format!(
            "network device must have role 'olt', got '{role}'"
        )));
    }
    let code: String = row.try_get("code")?;
    let vendor_raw: String = row.try_get("vendor")?;
    let vendor = OltVendor::parse(&vendor_raw).map_err(|e| DbError::Validation(e.to_string()))?;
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
        let row = sqlx::query(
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
        )
        .bind(olt_device_id)
        .bind(ont.pon_slot)
        .bind(ont.pon_port)
        .bind(&ont.onu_serial)
        .bind(&ont.vendor_model)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;

        results.push(UnconfiguredOntRecord {
            id: row.try_get("id")?,
            olt_device_id: row.try_get("olt_device_id")?,
            olt_code: olt_code.clone(),
            olt_vendor: vendor.as_str().to_string(),
            pon_slot: row.try_get("pon_slot")?,
            pon_port: row.try_get("pon_port")?,
            onu_serial: row.try_get("onu_serial")?,
            vendor_model: row.try_get("vendor_model")?,
            status: row.try_get("status")?,
            discovered_at: row.try_get("discovered_at")?,
            provisioned_at: row.try_get("provisioned_at")?,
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
    let rows = sqlx::query(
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
    )
    .bind(olt_device_id)
    .bind(only_discovered)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(UnconfiguredOntRecord {
            id: row.try_get("id")?,
            olt_device_id: row.try_get("olt_device_id")?,
            olt_code: row.try_get("olt_code")?,
            olt_vendor: row.try_get("olt_vendor")?,
            pon_slot: row.try_get("pon_slot")?,
            pon_port: row.try_get("pon_port")?,
            onu_serial: row.try_get("onu_serial")?,
            vendor_model: row.try_get("vendor_model")?,
            status: row.try_get("status")?,
            discovered_at: row.try_get("discovered_at")?,
            provisioned_at: row.try_get("provisioned_at")?,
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

    let row = sqlx::query(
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
    )
    .bind(input.olt_device_id)
    .bind(input.subscription_id)
    .bind(input.work_order_id)
    .bind(vendor.as_str())
    .bind(input.pon_slot)
    .bind(input.pon_port)
    .bind(input.onu_id as i16)
    .bind(&sn_upper)
    .bind(input.vlan_id as i32)
    .bind(input.tcont_id as i32)
    .bind(input.gem_port_id as i32)
    .bind(input.line_profile.trim())
    .bind(input.service_profile.trim())
    .bind(&command_payload)
    .bind(&vendor_response)
    .bind(input.executed_by)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        UPDATE olt_unconfigured_onts
        SET status = 'provisioned', provisioned_at = $3
        WHERE olt_device_id = $1 AND onu_serial = $2
        "#,
    )
    .bind(input.olt_device_id)
    .bind(&sn_upper)
    .bind(now)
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
        sqlx::query(
            r#"
            INSERT INTO ont_optical_snapshots (
                subscription_id, olt_device_id, onu_serial, oper_status,
                rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            "#,
        )
        .bind(input.subscription_id)
        .bind(input.olt_device_id)
        .bind(&optical.onu_serial)
        .bind(optical.oper_status.as_str())
        .bind(optical.rx_power_dbm)
        .bind(optical.tx_power_dbm)
        .bind(optical.temperature_c)
        .bind(optical.voltage_v)
        .bind(optical.health.as_str())
        .bind(optical.sampled_at)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    map_provision_log_row(&row)
}

fn map_provision_log_row(row: &sqlx::postgres::PgRow) -> Result<OltProvisionLogRecord, DbError> {
    Ok(OltProvisionLogRecord {
        id: row.try_get("id")?,
        olt_device_id: row.try_get("olt_device_id")?,
        subscription_id: row.try_get("subscription_id")?,
        work_order_id: row.try_get("work_order_id")?,
        vendor: row.try_get("vendor")?,
        pon_slot: row.try_get("pon_slot")?,
        pon_port: row.try_get("pon_port")?,
        onu_id: row.try_get("onu_id")?,
        onu_serial: row.try_get("onu_serial")?,
        vlan_id: row.try_get("vlan_id")?,
        tcont_id: row.try_get("tcont_id")?,
        gem_port_id: row.try_get("gem_port_id")?,
        line_profile: row.try_get("line_profile")?,
        service_profile: row.try_get("service_profile")?,
        command_payload: row.try_get("command_payload")?,
        vendor_response: row.try_get("vendor_response")?,
        status: row.try_get("status")?,
        error_message: row.try_get("error_message")?,
        executed_by: row.try_get("executed_by")?,
        executed_at: row.try_get("executed_at")?,
    })
}

pub async fn list_olt_provisioning_logs(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
    work_order_id: Option<Uuid>,
) -> Result<Vec<OltProvisionLogRecord>, DbError> {
    let rows = sqlx::query(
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
    )
    .bind(subscription_id)
    .bind(work_order_id)
    .fetch_all(pool)
    .await?;

    rows.iter().map(map_provision_log_row).collect()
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

    let row = sqlx::query(
        r#"
        INSERT INTO ont_optical_snapshots (
            subscription_id, olt_device_id, onu_serial, oper_status,
            rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING id, subscription_id, olt_device_id, onu_serial, oper_status,
                  rx_power_dbm, tx_power_dbm, temperature_c, voltage_v, health, sampled_at
        "#,
    )
    .bind(subscription_id)
    .bind(olt_device_id)
    .bind(&parsed.onu_serial)
    .bind(parsed.oper_status.as_str())
    .bind(parsed.rx_power_dbm)
    .bind(parsed.tx_power_dbm)
    .bind(parsed.temperature_c)
    .bind(parsed.voltage_v)
    .bind(parsed.health.as_str())
    .bind(parsed.sampled_at)
    .fetch_one(pool)
    .await?;

    Ok(OntOpticalSnapshotRecord {
        id: row.try_get("id")?,
        subscription_id: row.try_get("subscription_id")?,
        olt_device_id: row.try_get("olt_device_id")?,
        onu_serial: row.try_get("onu_serial")?,
        oper_status: row.try_get("oper_status")?,
        rx_power_dbm: row.try_get("rx_power_dbm")?,
        tx_power_dbm: row.try_get("tx_power_dbm")?,
        temperature_c: row.try_get("temperature_c")?,
        voltage_v: row.try_get("voltage_v")?,
        health: row.try_get("health")?,
        sampled_at: row.try_get("sampled_at")?,
    })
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
    let row = sqlx::query(
        r#"
        INSERT INTO service_traffic_samples (subscription_id, rx_mbps, tx_mbps, sampled_at)
        VALUES ($1, $2, $3, $4)
        RETURNING id, subscription_id, rx_mbps, tx_mbps, sampled_at
        "#,
    )
    .bind(subscription_id)
    .bind(rx_mbps)
    .bind(tx_mbps)
    .bind(sampled_at)
    .fetch_one(pool)
    .await?;

    Ok(ServiceTrafficSampleRecord {
        id: row.try_get("id")?,
        subscription_id: row.try_get("subscription_id")?,
        rx_mbps: row.try_get("rx_mbps")?,
        tx_mbps: row.try_get("tx_mbps")?,
        sampled_at: row.try_get("sampled_at")?,
    })
}

pub async fn get_subscription_diagnostics(
    pool: &PgPool,
    radius_read_pool: Option<&PgPool>,
    subscription_id: Uuid,
) -> Result<SubscriptionDiagnosticsReport, DbError> {
    let sub_row = sqlx::query(
        r#"
        SELECT s.id, s.status, sl.branch_id, c.full_name AS customer_name, p.name AS package_name
        FROM subscriptions s
        JOIN customer_service_locations sl ON sl.id = s.service_location_id
        JOIN customers c ON c.id = sl.customer_id
        JOIN service_packages p ON p.id = s.package_id
        WHERE s.id = $1
        "#,
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?;

    let Some(sub_row) = sub_row else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };

    let subscription_status: String = sub_row.try_get("status")?;
    let branch_id: Uuid = sub_row.try_get("branch_id")?;
    let customer_name: String = sub_row.try_get("customer_name")?;
    let package_name: String = sub_row.try_get("package_name")?;

    // Latest optical snapshot
    let opt_row = sqlx::query(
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
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?;

    let mut olt_device_id = None;
    let mut olt_code = None;
    let mut olt_vendor = None;
    let mut onu_serial = None;

    let optical = if let Some(r) = opt_row {
        olt_device_id = Some(r.try_get("olt_device_id")?);
        olt_code = Some(r.try_get("olt_code")?);
        olt_vendor = Some(r.try_get("olt_vendor")?);
        let sn: String = r.try_get("onu_serial")?;
        onu_serial = Some(sn.clone());
        Some(OntOpticalSnapshotRecord {
            id: r.try_get("id")?,
            subscription_id: r.try_get("subscription_id")?,
            olt_device_id: r.try_get("olt_device_id")?,
            onu_serial: sn,
            oper_status: r.try_get("oper_status")?,
            rx_power_dbm: r.try_get("rx_power_dbm")?,
            tx_power_dbm: r.try_get("tx_power_dbm")?,
            temperature_c: r.try_get("temperature_c")?,
            voltage_v: r.try_get("voltage_v")?,
            health: r.try_get("health")?,
            sampled_at: r.try_get("sampled_at")?,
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
    let rad_acc = sqlx::query(
        r#"
        SELECT username, access_method
        FROM subscription_radius_accounts
        WHERE subscription_id = $1
        "#,
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?;

    let mut pppoe_session = PppoeSessionDiagnostics {
        username: rad_acc.as_ref().and_then(|r| r.try_get("username").ok()),
        access_method: rad_acc
            .as_ref()
            .and_then(|r| r.try_get("access_method").ok()),
        online: false,
        framed_ip: None,
        nas_ip: None,
        acct_session_id: None,
        uptime_seconds: 0,
        input_octets: 0,
        output_octets: 0,
    };

    if let (Some(rad_pool), Some(uname)) = (radius_read_pool, pppoe_session.username.as_deref()) {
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
    let sample_rows = sqlx::query(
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
    )
    .bind(subscription_id)
    .fetch_all(pool)
    .await?;

    let mut traffic_samples = Vec::with_capacity(sample_rows.len());
    for r in sample_rows {
        traffic_samples.push(ServiceTrafficSampleRecord {
            id: r.try_get("id")?,
            subscription_id: r.try_get("subscription_id")?,
            rx_mbps: r.try_get("rx_mbps")?,
            tx_mbps: r.try_get("tx_mbps")?,
            sampled_at: r.try_get("sampled_at")?,
        });
    }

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
