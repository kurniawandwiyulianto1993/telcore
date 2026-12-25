use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{validate_asn, validate_vlan_id};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCarrierServiceInput {
    pub subscription_id: Uuid,
    pub service_type: String,
    pub asn: Option<u32>,
    pub bgp_peer_ip: Option<String>,
    pub vlan_id: Option<i32>,
    pub svlan_id: Option<i32>,
    pub bandwidth_mbps: i32,
    pub circuit_id: String,
    pub dc_facility: Option<String>,
    pub patch_panel_ref: Option<String>,
    pub loa_reference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CarrierServiceRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub service_type: String,
    pub asn: Option<i64>,
    pub bgp_peer_ip: Option<String>,
    pub vlan_id: Option<i32>,
    pub svlan_id: Option<i32>,
    pub bandwidth_mbps: i32,
    pub circuit_id: String,
    pub dc_facility: Option<String>,
    pub patch_panel_ref: Option<String>,
    pub loa_reference: Option<String>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

pub async fn create_carrier_service(
    pool: &PgPool,
    input: CreateCarrierServiceInput,
) -> Result<CarrierServiceRecord, DbError> {
    let stype = input.service_type.trim().to_ascii_lowercase();
    if !matches!(
        stype.as_str(),
        "bgp_transit" | "metro_e" | "leased_line" | "cross_connect"
    ) {
        return Err(DbError::Validation(
            "service_type carrier tidak valid".into(),
        ));
    }
    if let Some(asn) = input.asn {
        validate_asn(asn).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    if let Some(vlan) = input.vlan_id {
        validate_vlan_id(vlan).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    if let Some(svlan) = input.svlan_id {
        validate_vlan_id(svlan).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    let circuit = input.circuit_id.trim().to_uppercase();
    if circuit.is_empty() || input.bandwidth_mbps <= 0 {
        return Err(DbError::Validation(
            "circuit_id dan bandwidth_mbps > 0 wajib diisi".into(),
        ));
    }

    let asn_i64 = input.asn.map(i64::from);
    let bgp_peer_ip = input.bgp_peer_ip.as_deref().map(str::trim);
    let dc_facility = input.dc_facility.as_deref().map(str::trim);
    let patch_panel_ref = input.patch_panel_ref.as_deref().map(str::trim);
    let loa_reference = input.loa_reference.as_deref().map(str::trim);

    let row = sqlx::query!(
        r#"
        INSERT INTO carrier_services (
            subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
            bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'active')
        RETURNING id, subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
                  bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status, created_at
        "#,
        input.subscription_id,
        stype,
        asn_i64,
        bgp_peer_ip,
        input.vlan_id,
        input.svlan_id,
        input.bandwidth_mbps,
        circuit,
        dc_facility,
        patch_panel_ref,
        loa_reference,
    )
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("circuit_id sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(CarrierServiceRecord {
        id: row.id,
        subscription_id: row.subscription_id,
        service_type: row.service_type,
        asn: row.asn,
        bgp_peer_ip: row.bgp_peer_ip,
        vlan_id: row.vlan_id,
        svlan_id: row.svlan_id,
        bandwidth_mbps: row.bandwidth_mbps,
        circuit_id: row.circuit_id,
        dc_facility: row.dc_facility,
        patch_panel_ref: row.patch_panel_ref,
        loa_reference: row.loa_reference,
        status: row.status,
        created_at: row.created_at,
    })
}
