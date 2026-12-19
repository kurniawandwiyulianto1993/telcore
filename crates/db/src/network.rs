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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::EncryptedSecretStore;
    use std::str::FromStr;
    use telcore_core::{MasterKey, SecretKind, SecretString};

    async fn seed_branch_and_two_subscriptions(pool: &PgPool) -> (Uuid, Uuid, Uuid) {
        let suffix = &Uuid::new_v4().to_string()[..6];
        let branch_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO branches (code, name, region)
            VALUES ($1, 'Cabang Jakarta', 'DKI Jakarta')
            RETURNING id
            "#,
            format!("BR-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("branch");

        let pkg_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO service_packages (
                code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile
            )
            VALUES ($1, 'Fiber 100Mbps', 100, 100, 'IDR', 250000.0000, 350000.0000, 'gold', '100m-sym')
            RETURNING id
            "#,
            format!("PKG-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("package");

        let mut subs = Vec::new();
        for idx in 1..=2 {
            let cust_id: Uuid = sqlx::query_scalar!(
                r#"
                INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
                VALUES ($1, 'residential', $2, $3, 'Jl. Sudirman')
                RETURNING id
                "#,
                format!("CUST-{suffix}-{idx}"),
                format!("Customer {idx}"),
                format!("0812000000{idx}")
            )
            .fetch_one(pool)
            .await
            .expect("customer");

            let loc_id: Uuid = sqlx::query_scalar!(
                r#"
                INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
                VALUES ($1, $2, $3, 'Jl. Sudirman')
                RETURNING id
                "#,
                cust_id,
                branch_id,
                format!("Rumah {idx}")
            )
            .fetch_one(pool)
            .await
            .expect("location");

            let sub_id: Uuid = sqlx::query_scalar!(
                r#"
                INSERT INTO subscriptions (
                    subscription_code, customer_id, service_location_id, package_id, status
                )
                VALUES ($1, $2, $3, $4, 'active')
                RETURNING id
                "#,
                format!("SUB-{suffix}-{idx}"),
                cust_id,
                loc_id,
                pkg_id
            )
            .fetch_one(pool)
            .await
            .expect("subscription");

            subs.push(sub_id);
        }

        (branch_id, subs[0], subs[1])
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn topology_hierarchy_and_odp_port_anti_race_and_release(pool: PgPool) {
        let (branch_id, sub1, sub2) = seed_branch_and_two_subscriptions(&pool).await;

        // Store OLT credential in encrypted_secrets
        let store = EncryptedSecretStore::new(pool.clone(), MasterKey::from_bytes([7u8; 32]));
        let secret = store
            .put_secret(
                Some(branch_id),
                "olt-jkt-01-ssh",
                SecretKind::OltCredential,
                &SecretString::new("s3cr3t-olt-pass").expect("secret"),
            )
            .await
            .expect("secret");

        let pop = create_pop(
            &pool,
            CreatePopInput {
                branch_id,
                code: "pop-jkt-01".into(),
                name: "POP Cyber 1".into(),
                address: Some("Gedung Cyber 1".into()),
                latitude: Some(Decimal::from_str("-6.241586").expect("lat")),
                longitude: Some(Decimal::from_str("106.826450").expect("lon")),
            },
        )
        .await
        .expect("pop");

        let olt = create_device(
            &pool,
            CreateDeviceInput {
                pop_id: pop.id,
                code: "olt-jkt-01".into(),
                name: "OLT ZTE C320 #1".into(),
                role: DeviceRole::Olt,
                vendor: "ZTE".into(),
                model: Some("C320".into()),
                management_ip: "10.20.0.10".into(),
                credential_secret_id: Some(secret.id),
            },
        )
        .await
        .expect("olt");
        assert_eq!(olt.credential_secret_id, Some(secret.id));

        let pon = create_olt_pon_port(
            &pool,
            CreateOltPonPortInput {
                olt_device_id: olt.id,
                slot_number: 1,
                port_number: 2,
                label: "gpon-olt_1/1/2".into(),
                max_onts: Some(128),
            },
        )
        .await
        .expect("pon");

        let odc = create_odc(
            &pool,
            CreateOdcInput {
                pop_id: pop.id,
                olt_pon_port_id: Some(pon.id),
                code: "odc-jkt-01".into(),
                name: "ODC Kuningan 01".into(),
                splitter_ratio: "1:4".into(),
                port_capacity: Some(4),
                latitude: Some(Decimal::from_str("-6.230000").expect("lat")),
                longitude: Some(Decimal::from_str("106.830000").expect("lon")),
                address: Some("Jl. Rasuna Said".into()),
            },
        )
        .await
        .expect("odc");

        let odp = create_odp(
            &pool,
            CreateOdpInput {
                odc_id: odc.id,
                code: "odp-jkt-01-01".into(),
                name: "ODP Gang Melati 01".into(),
                splitter_ratio: "1:8".into(),
                port_capacity: Some(8),
                latitude: Some(Decimal::from_str("-6.231200").expect("lat")),
                longitude: Some(Decimal::from_str("106.831500").expect("lon")),
                address: Some("Tiang #14".into()),
            },
        )
        .await
        .expect("odp");

        // Concurrent race condition test on ODP port 1
        let (r1, r2) = tokio::join!(
            assign_odp_port(
                &pool,
                AssignOdpPortInput {
                    subscription_id: sub1,
                    odp_id: odp.id,
                    port_number: 1,
                    onu_serial: Some("ZTEG11111111".into()),
                }
            ),
            assign_odp_port(
                &pool,
                AssignOdpPortInput {
                    subscription_id: sub2,
                    odp_id: odp.id,
                    port_number: 1,
                    onu_serial: Some("ZTEG22222222".into()),
                }
            )
        );

        let (winner, loser) = match (r1, r2) {
            (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e),
            other => panic!("expected exactly 1 winner and 1 conflict error, got {other:?}"),
        };
        assert!(
            matches!(loser, DbError::Conflict(_)),
            "expected Conflict error on concurrent ODP port assignment, got {loser:?}"
        );

        // Port exceeding ODP capacity (9 > 8) must fail with Validation
        let over_cap = assign_odp_port(
            &pool,
            AssignOdpPortInput {
                subscription_id: if winner.subscription_id == sub1 {
                    sub2
                } else {
                    sub1
                },
                odp_id: odp.id,
                port_number: 9,
                onu_serial: None,
            },
        )
        .await;
        assert!(matches!(over_cap, Err(DbError::Validation(_))));

        // Release winner and re-assign port 1 to the other subscription
        let released = release_odp_assignment(&pool, winner.id)
            .await
            .expect("release");
        assert_eq!(released.status, "released");

        let other_sub = if winner.subscription_id == sub1 {
            sub2
        } else {
            sub1
        };
        let reassigned = assign_odp_port(
            &pool,
            AssignOdpPortInput {
                subscription_id: other_sub,
                odp_id: odp.id,
                port_number: 1,
                onu_serial: Some("ZTEG33333333".into()),
            },
        )
        .await
        .expect("re-assign after release");
        assert_eq!(reassigned.status, "active");
        assert_eq!(reassigned.port_number, 1);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn ipam_ipv4_static_and_ipv6_pd_anti_overlap_and_release(pool: PgPool) {
        let (branch_id, sub1, sub2) = seed_branch_and_two_subscriptions(&pool).await;

        let v4_parent = create_ipam_prefix(
            &pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: None,
                name: "JKT IPv4 Block".into(),
                prefix: "103.10.20.0/24".into(),
                purpose: IpamPurpose::Container,
                pool_name: None,
                gateway: Some("103.10.20.1".into()),
                vlan_id: Some(100),
            },
        )
        .await
        .expect("v4 parent");

        let v4_static_pool = create_ipam_prefix(
            &pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: Some(v4_parent.id),
                name: "JKT Static IPv4 Pool".into(),
                prefix: "103.10.20.0/26".into(),
                purpose: IpamPurpose::StaticIpv4,
                pool_name: Some("POOL-JKT-STATIC".into()),
                gateway: Some("103.10.20.1".into()),
                vlan_id: Some(100),
            },
        )
        .await
        .expect("v4 static pool");

        // Concurrent race on exact same static IPv4
        let (a1, a2) = tokio::join!(
            allocate_ipam(
                &pool,
                AllocateIpamInput {
                    prefix_id: v4_static_pool.id,
                    subscription_id: sub1,
                    allocated_cidr: "103.10.20.10/32".into(),
                    allocation_kind: AllocationKind::StaticIpv4,
                }
            ),
            allocate_ipam(
                &pool,
                AllocateIpamInput {
                    prefix_id: v4_static_pool.id,
                    subscription_id: sub2,
                    allocated_cidr: "103.10.20.10/32".into(),
                    allocation_kind: AllocationKind::StaticIpv4,
                }
            )
        );
        let (winner_v4, loser_v4) = match (a1, a2) {
            (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e),
            other => panic!("expected 1 winner + 1 conflict on static IPv4 race, got {other:?}"),
        };
        assert!(
            matches!(loser_v4, DbError::Conflict(_)),
            "expected Conflict on duplicate static IPv4, got {loser_v4:?}"
        );

        // Allocation outside parent prefix must fail validation
        let outside = allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v4_static_pool.id,
                subscription_id: sub2,
                allocated_cidr: "103.10.20.200/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            },
        )
        .await;
        assert!(matches!(outside, Err(DbError::Validation(_))));

        // Release and reallocate static IPv4
        let rel = release_ipam_allocation(&pool, winner_v4.id)
            .await
            .expect("release v4");
        assert_eq!(rel.status, "released");
        let realloc = allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v4_static_pool.id,
                subscription_id: sub2,
                allocated_cidr: "103.10.20.10/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            },
        )
        .await
        .expect("reallocate after release");
        assert_eq!(realloc.status, "active");

        // IPv6 PD overlapping prefix exclusion test
        let v6_pd_pool = create_ipam_prefix(
            &pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: None,
                name: "JKT IPv6 PD Pool".into(),
                prefix: "2001:db8:abcd::/48".into(),
                purpose: IpamPurpose::Ipv6Pd,
                pool_name: Some("POOL-JKT-V6PD".into()),
                gateway: None,
                vlan_id: Some(106),
            },
        )
        .await
        .expect("v6 pd pool");

        let pd1 = allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v6_pd_pool.id,
                subscription_id: sub1,
                allocated_cidr: "2001:db8:abcd:0100::/56".into(),
                allocation_kind: AllocationKind::Ipv6Pd,
            },
        )
        .await
        .expect("pd1");
        assert_eq!(pd1.allocated_cidr, "2001:db8:abcd:100::/56");

        // Overlapping /64 inside already-allocated /56 MUST be rejected by GiST exclusion constraint
        let overlap_pd = allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v6_pd_pool.id,
                subscription_id: sub2,
                allocated_cidr: "2001:db8:abcd:0101::/64".into(),
                allocation_kind: AllocationKind::Ipv6Pd,
            },
        )
        .await;
        assert!(
            matches!(overlap_pd, Err(DbError::Conflict(_))),
            "expected Conflict on overlapping IPv6 PD, got {overlap_pd:?}"
        );
    }
}
