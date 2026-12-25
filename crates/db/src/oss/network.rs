use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::net::IpAddr;
use telcore_core::{
    validate_gps_coordinates, validate_network_code, validate_splitter_ratio, AllocationKind,
    CidrPrefix, DeviceRole, IpamPurpose,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkPop {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub code: String,
    pub name: String,
    pub address: Option<String>,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatePopInput {
    pub branch_id: Uuid,
    pub code: String,
    pub name: String,
    pub address: Option<String>,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDevice {
    pub id: Uuid,
    pub pop_id: Uuid,
    pub code: String,
    pub name: String,
    pub role: String,
    pub vendor: String,
    pub model: Option<String>,
    pub management_ip: String,
    pub credential_secret_id: Option<Uuid>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateDeviceInput {
    pub pop_id: Uuid,
    pub code: String,
    pub name: String,
    pub role: DeviceRole,
    pub vendor: String,
    pub model: Option<String>,
    pub management_ip: String,
    pub credential_secret_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OltPonPort {
    pub id: Uuid,
    pub olt_device_id: Uuid,
    pub slot_number: i16,
    pub port_number: i16,
    pub label: String,
    pub max_onts: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateOltPonPortInput {
    pub olt_device_id: Uuid,
    pub slot_number: i16,
    pub port_number: i16,
    pub label: String,
    pub max_onts: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OdcCabinet {
    pub id: Uuid,
    pub pop_id: Uuid,
    pub olt_pon_port_id: Option<Uuid>,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: i32,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub address: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateOdcInput {
    pub pop_id: Uuid,
    pub olt_pon_port_id: Option<Uuid>,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: Option<i32>,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OdpBox {
    pub id: Uuid,
    pub odc_id: Uuid,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: i32,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub address: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateOdpInput {
    pub odc_id: Uuid,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: Option<i32>,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionOdpAssignment {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub odp_id: Uuid,
    pub port_number: i32,
    pub onu_serial: Option<String>,
    pub status: String,
    pub assigned_at: DateTime<Utc>,
    pub released_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssignOdpPortInput {
    pub subscription_id: Uuid,
    pub odp_id: Uuid,
    pub port_number: i32,
    pub onu_serial: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpamPrefix {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub pop_id: Option<Uuid>,
    pub parent_prefix_id: Option<Uuid>,
    pub name: String,
    pub prefix: String,
    pub ip_version: i16,
    pub purpose: String,
    pub pool_name: Option<String>,
    pub gateway: Option<String>,
    pub vlan_id: Option<i32>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateIpamPrefixInput {
    pub branch_id: Uuid,
    pub pop_id: Option<Uuid>,
    pub parent_prefix_id: Option<Uuid>,
    pub name: String,
    pub prefix: String,
    pub purpose: IpamPurpose,
    pub pool_name: Option<String>,
    pub gateway: Option<String>,
    pub vlan_id: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpamAllocation {
    pub id: Uuid,
    pub prefix_id: Uuid,
    pub subscription_id: Uuid,
    pub allocated_cidr: String,
    pub allocation_kind: String,
    pub status: String,
    pub allocated_at: DateTime<Utc>,
    pub released_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AllocateIpamInput {
    pub prefix_id: Uuid,
    pub subscription_id: Uuid,
    pub allocated_cidr: String,
    pub allocation_kind: AllocationKind,
}

fn map_pg_network_err(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        if let Some(code) = db_err.code() {
            match code.as_ref() {
                "23P01" | "23505" => return DbError::Conflict(db_err.message().to_string()),
                "23514" | "23503" | "22P02" => {
                    return DbError::Validation(db_err.message().to_string())
                }
                _ => {}
            }
        }
    }
    DbError::Sqlx(err)
}

pub async fn create_pop(pool: &PgPool, input: CreatePopInput) -> Result<NetworkPop, DbError> {
    let code =
        validate_network_code(&input.code).map_err(|e| DbError::Validation(e.to_string()))?;
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation("POP name must not be empty".into()));
    }
    validate_gps_coordinates(input.latitude, input.longitude)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    sqlx::query_as!(
        NetworkPop,
        r#"
        INSERT INTO network_pops (branch_id, code, name, address, latitude, longitude)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, branch_id, code, name, address, latitude, longitude, is_active, created_at, updated_at
        "#,
        input.branch_id,
        code,
        name,
        input.address,
        input.latitude,
        input.longitude,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_pops(pool: &PgPool) -> Result<Vec<NetworkPop>, DbError> {
    let rows = sqlx::query_as!(
        NetworkPop,
        r#"
        SELECT id, branch_id, code, name, address, latitude, longitude, is_active, created_at, updated_at
        FROM network_pops
        ORDER BY code ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_device(
    pool: &PgPool,
    input: CreateDeviceInput,
) -> Result<NetworkDevice, DbError> {
    let code =
        validate_network_code(&input.code).map_err(|e| DbError::Validation(e.to_string()))?;
    let name = input.name.trim().to_string();
    let vendor = input.vendor.trim().to_string();
    if name.is_empty() || vendor.is_empty() {
        return Err(DbError::Validation(
            "device name and vendor must not be empty".into(),
        ));
    }
    let mgmt_ip: IpAddr = input.management_ip.trim().parse().map_err(|_| {
        DbError::Validation(format!("invalid management_ip: {}", input.management_ip))
    })?;
    let mgmt_ip_str = mgmt_ip.to_string();

    sqlx::query_as!(
        NetworkDevice,
        r#"
        INSERT INTO network_devices (
            pop_id, code, name, role, vendor, model, management_ip, credential_secret_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7::text::inet, $8)
        RETURNING
            id,
            pop_id,
            code,
            name,
            role,
            vendor,
            model,
            host(management_ip) AS "management_ip!",
            credential_secret_id,
            is_active,
            created_at,
            updated_at
        "#,
        input.pop_id,
        code,
        name,
        input.role.as_str(),
        vendor,
        input.model,
        mgmt_ip_str,
        input.credential_secret_id,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_devices(pool: &PgPool) -> Result<Vec<NetworkDevice>, DbError> {
    let rows = sqlx::query_as!(
        NetworkDevice,
        r#"
        SELECT
            id,
            pop_id,
            code,
            name,
            role,
            vendor,
            model,
            host(management_ip) AS "management_ip!",
            credential_secret_id,
            is_active,
            created_at,
            updated_at
        FROM network_devices
        ORDER BY code ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_olt_pon_port(
    pool: &PgPool,
    input: CreateOltPonPortInput,
) -> Result<OltPonPort, DbError> {
    if input.slot_number < 0 || input.port_number < 0 {
        return Err(DbError::Validation(
            "slot_number and port_number must be non-negative".into(),
        ));
    }
    let label = input.label.trim().to_string();
    if label.is_empty() {
        return Err(DbError::Validation(
            "PON port label must not be empty".into(),
        ));
    }
    let max_onts = input.max_onts.unwrap_or(128);
    if max_onts <= 0 {
        return Err(DbError::Validation("max_onts must be positive".into()));
    }

    sqlx::query_as!(
        OltPonPort,
        r#"
        INSERT INTO olt_pon_ports (olt_device_id, slot_number, port_number, label, max_onts)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, olt_device_id, slot_number, port_number, label, max_onts, is_active, created_at
        "#,
        input.olt_device_id,
        input.slot_number,
        input.port_number,
        label,
        max_onts,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_olt_pon_ports(pool: &PgPool) -> Result<Vec<OltPonPort>, DbError> {
    let rows = sqlx::query_as!(
        OltPonPort,
        r#"
        SELECT id, olt_device_id, slot_number, port_number, label, max_onts, is_active, created_at
        FROM olt_pon_ports
        ORDER BY olt_device_id, slot_number, port_number
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_odc(pool: &PgPool, input: CreateOdcInput) -> Result<OdcCabinet, DbError> {
    let code =
        validate_network_code(&input.code).map_err(|e| DbError::Validation(e.to_string()))?;
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation("ODC name must not be empty".into()));
    }
    let default_cap = validate_splitter_ratio(&input.splitter_ratio)
        .map_err(|e| DbError::Validation(e.to_string()))? as i32;
    let port_capacity = input.port_capacity.unwrap_or(default_cap);
    if port_capacity <= 0 {
        return Err(DbError::Validation("port_capacity must be positive".into()));
    }
    validate_gps_coordinates(input.latitude, input.longitude)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    sqlx::query_as!(
        OdcCabinet,
        r#"
        INSERT INTO odc_cabinets (
            pop_id, olt_pon_port_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
        RETURNING
            id, pop_id, olt_pon_port_id, code, name, splitter_ratio, port_capacity,
            latitude, longitude, address, created_at, updated_at
        "#,
        input.pop_id,
        input.olt_pon_port_id,
        code,
        name,
        input.splitter_ratio.trim(),
        port_capacity,
        input.latitude,
        input.longitude,
        input.address,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_odcs(pool: &PgPool) -> Result<Vec<OdcCabinet>, DbError> {
    let rows = sqlx::query_as!(
        OdcCabinet,
        r#"
        SELECT
            id, pop_id, olt_pon_port_id, code, name, splitter_ratio, port_capacity,
            latitude, longitude, address, created_at, updated_at
        FROM odc_cabinets
        ORDER BY code ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_odp(pool: &PgPool, input: CreateOdpInput) -> Result<OdpBox, DbError> {
    let code =
        validate_network_code(&input.code).map_err(|e| DbError::Validation(e.to_string()))?;
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation("ODP name must not be empty".into()));
    }
    let default_cap = validate_splitter_ratio(&input.splitter_ratio)
        .map_err(|e| DbError::Validation(e.to_string()))? as i32;
    let port_capacity = input.port_capacity.unwrap_or(default_cap);
    if port_capacity <= 0 {
        return Err(DbError::Validation("port_capacity must be positive".into()));
    }
    validate_gps_coordinates(input.latitude, input.longitude)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    sqlx::query_as!(
        OdpBox,
        r#"
        INSERT INTO odp_boxes (
            odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING
            id, odc_id, code, name, splitter_ratio, port_capacity,
            latitude, longitude, address, created_at, updated_at
        "#,
        input.odc_id,
        code,
        name,
        input.splitter_ratio.trim(),
        port_capacity,
        input.latitude,
        input.longitude,
        input.address,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_odps(pool: &PgPool) -> Result<Vec<OdpBox>, DbError> {
    let rows = sqlx::query_as!(
        OdpBox,
        r#"
        SELECT
            id, odc_id, code, name, splitter_ratio, port_capacity,
            latitude, longitude, address, created_at, updated_at
        FROM odp_boxes
        ORDER BY code ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn assign_odp_port(
    pool: &PgPool,
    input: AssignOdpPortInput,
) -> Result<SubscriptionOdpAssignment, DbError> {
    if input.port_number < 1 {
        return Err(DbError::Validation("port_number must be >= 1".into()));
    }
    sqlx::query_as!(
        SubscriptionOdpAssignment,
        r#"
        INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, onu_serial, status)
        VALUES ($1, $2, $3, $4, 'active')
        RETURNING id, subscription_id, odp_id, port_number, onu_serial, status, assigned_at, released_at
        "#,
        input.subscription_id,
        input.odp_id,
        input.port_number,
        input.onu_serial,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn release_odp_assignment(
    pool: &PgPool,
    assignment_id: Uuid,
) -> Result<SubscriptionOdpAssignment, DbError> {
    sqlx::query_as!(
        SubscriptionOdpAssignment,
        r#"
        UPDATE subscription_odp_assignments
        SET status = 'released', released_at = NOW()
        WHERE id = $1 AND status = 'active'
        RETURNING id, subscription_id, odp_id, port_number, onu_serial, status, assigned_at, released_at
        "#,
        assignment_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("active ODP assignment not found".into()))
}

pub async fn list_odp_assignments(
    pool: &PgPool,
) -> Result<Vec<SubscriptionOdpAssignment>, DbError> {
    let rows = sqlx::query_as!(
        SubscriptionOdpAssignment,
        r#"
        SELECT id, subscription_id, odp_id, port_number, onu_serial, status, assigned_at, released_at
        FROM subscription_odp_assignments
        ORDER BY assigned_at DESC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_ipam_prefix(
    pool: &PgPool,
    input: CreateIpamPrefixInput,
) -> Result<IpamPrefix, DbError> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation(
            "IPAM prefix name must not be empty".into(),
        ));
    }
    let parsed =
        CidrPrefix::parse(&input.prefix).map_err(|e| DbError::Validation(e.to_string()))?;
    let canonical = parsed.canonical_string();
    let ip_version = i16::from(parsed.ip_version());

    let gateway_str = match input.gateway {
        Some(ref raw) if !raw.trim().is_empty() => {
            let gw: IpAddr = raw
                .trim()
                .parse()
                .map_err(|_| DbError::Validation(format!("invalid gateway IP: {raw}")))?;
            if !parsed.contains_ip(gw) {
                return Err(DbError::Validation(format!(
                    "gateway {gw} is outside prefix {canonical}"
                )));
            }
            Some(gw.to_string())
        }
        _ => None,
    };

    if let Some(vlan) = input.vlan_id {
        if !(1..=4094).contains(&vlan) {
            return Err(DbError::Validation(
                "vlan_id must be between 1 and 4094".into(),
            ));
        }
    }

    sqlx::query_as!(
        IpamPrefix,
        r#"
        INSERT INTO ipam_prefixes (
            branch_id, pop_id, parent_prefix_id, name, prefix, ip_version, purpose, pool_name, gateway, vlan_id
        )
        VALUES ($1, $2, $3, $4, $5::text::cidr, $6, $7, $8, $9::text::inet, $10)
        RETURNING
            id,
            branch_id,
            pop_id,
            parent_prefix_id,
            name,
            prefix::text AS "prefix!",
            ip_version,
            purpose,
            pool_name,
            host(gateway) AS gateway,
            vlan_id,
            is_active,
            created_at,
            updated_at
        "#,
        input.branch_id,
        input.pop_id,
        input.parent_prefix_id,
        name,
        canonical,
        ip_version,
        input.purpose.as_str(),
        input.pool_name,
        gateway_str,
        input.vlan_id,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn list_ipam_prefixes(pool: &PgPool) -> Result<Vec<IpamPrefix>, DbError> {
    let rows = sqlx::query_as!(
        IpamPrefix,
        r#"
        SELECT
            id,
            branch_id,
            pop_id,
            parent_prefix_id,
            name,
            prefix::text AS "prefix!",
            ip_version,
            purpose,
            pool_name,
            host(gateway) AS gateway,
            vlan_id,
            is_active,
            created_at,
            updated_at
        FROM ipam_prefixes
        ORDER BY ip_version ASC, prefix ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn allocate_ipam(
    pool: &PgPool,
    input: AllocateIpamInput,
) -> Result<IpamAllocation, DbError> {
    let trimmed = input.allocated_cidr.trim();
    let normalized = if trimmed.contains('/') {
        CidrPrefix::parse(trimmed)
            .map_err(|e| DbError::Validation(e.to_string()))?
            .canonical_string()
    } else {
        let ip: IpAddr = trimmed
            .parse()
            .map_err(|_| DbError::Validation(format!("invalid IP/CIDR: {trimmed}")))?;
        match ip {
            IpAddr::V4(v4) => format!("{v4}/32"),
            IpAddr::V6(v6) => format!("{v6}/128"),
        }
    };

    sqlx::query_as!(
        IpamAllocation,
        r#"
        INSERT INTO ipam_allocations (prefix_id, subscription_id, allocated_cidr, allocation_kind, status)
        VALUES ($1, $2, $3::text::cidr, $4, 'active')
        RETURNING
            id,
            prefix_id,
            subscription_id,
            allocated_cidr::text AS "allocated_cidr!",
            allocation_kind,
            status,
            allocated_at,
            released_at
        "#,
        input.prefix_id,
        input.subscription_id,
        normalized,
        input.allocation_kind.as_str(),
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_network_err)
}

pub async fn release_ipam_allocation(
    pool: &PgPool,
    allocation_id: Uuid,
) -> Result<IpamAllocation, DbError> {
    sqlx::query_as!(
        IpamAllocation,
        r#"
        UPDATE ipam_allocations
        SET status = 'released', released_at = NOW()
        WHERE id = $1 AND status = 'active'
        RETURNING
            id,
            prefix_id,
            subscription_id,
            allocated_cidr::text AS "allocated_cidr!",
            allocation_kind,
            status,
            allocated_at,
            released_at
        "#,
        allocation_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("active IPAM allocation not found".into()))
}

pub async fn list_ipam_allocations(pool: &PgPool) -> Result<Vec<IpamAllocation>, DbError> {
    let rows = sqlx::query_as!(
        IpamAllocation,
        r#"
        SELECT
            id,
            prefix_id,
            subscription_id,
            allocated_cidr::text AS "allocated_cidr!",
            allocation_kind,
            status,
            allocated_at,
            released_at
        FROM ipam_allocations
        ORDER BY allocated_at DESC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}
