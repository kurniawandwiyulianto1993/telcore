use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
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

    let row = sqlx::query(
        r#"
        INSERT INTO carrier_services (
            subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
            bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'active')
        RETURNING id, subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
                  bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status, created_at
        "#,
    )
    .bind(input.subscription_id)
    .bind(&stype)
    .bind(input.asn.map(i64::from))
    .bind(input.bgp_peer_ip.as_deref().map(str::trim))
    .bind(input.vlan_id)
    .bind(input.svlan_id)
    .bind(input.bandwidth_mbps)
    .bind(&circuit)
    .bind(input.dc_facility.as_deref().map(str::trim))
    .bind(input.patch_panel_ref.as_deref().map(str::trim))
    .bind(input.loa_reference.as_deref().map(str::trim))
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("circuit_id sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(CarrierServiceRecord {
        id: row.get("id"),
        subscription_id: row.get("subscription_id"),
        service_type: row.get("service_type"),
        asn: row.get("asn"),
        bgp_peer_ip: row.get("bgp_peer_ip"),
        vlan_id: row.get("vlan_id"),
        svlan_id: row.get("svlan_id"),
        bandwidth_mbps: row.get("bandwidth_mbps"),
        circuit_id: row.get("circuit_id"),
        dc_facility: row.get("dc_facility"),
        patch_panel_ref: row.get("patch_panel_ref"),
        loa_reference: row.get("loa_reference"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
}
