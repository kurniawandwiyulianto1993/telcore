use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{rank_technicians_for_dispatch, DispatchRecommendation, TechnicianCandidate};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertTechnicianProfileInput {
    pub user_id: Uuid,
    pub latitude: f64,
    pub longitude: f64,
    pub skills: Vec<String>,
    pub is_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineWoSyncItemInput {
    pub client_sync_id: String,
    pub work_order_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub notes: String,
    pub photos: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineWoSyncOutcome {
    pub client_sync_id: String,
    pub work_order_id: Uuid,
    pub deduplicated: bool,
    pub photo_count: usize,
    pub synced_at: DateTime<Utc>,
}

pub async fn upsert_technician_profile(
    pool: &PgPool,
    input: UpsertTechnicianProfileInput,
) -> Result<(), DbError> {
    if !(-90.0..=90.0).contains(&input.latitude) || !(-180.0..=180.0).contains(&input.longitude) {
        return Err(DbError::Validation(
            "koordinat GPS teknisi tidak valid".into(),
        ));
    }
    sqlx::query(
        r#"
        INSERT INTO technician_profiles (user_id, latitude, longitude, skills, is_available, updated_at)
        VALUES ($1, $2, $3, $4, $5, NOW())
        ON CONFLICT (user_id)
        DO UPDATE SET latitude = EXCLUDED.latitude, longitude = EXCLUDED.longitude,
                      skills = EXCLUDED.skills, is_available = EXCLUDED.is_available, updated_at = NOW()
        "#,
    )
    .bind(input.user_id)
    .bind(input.latitude)
    .bind(input.longitude)
    .bind(&input.skills)
    .bind(input.is_available)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn recommend_auto_dispatch(
    pool: &PgPool,
    target_lat: f64,
    target_lon: f64,
    required_skill: &str,
) -> Result<Vec<DispatchRecommendation>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT tp.user_id, u.full_name, tp.latitude, tp.longitude, tp.skills,
               (SELECT COUNT(*)::int FROM field_work_orders wo
                WHERE wo.assigned_technician_id = tp.user_id
                  AND wo.status IN ('assigned', 'accepted', 'checked_in')) AS active_wo
        FROM technician_profiles tp
        JOIN users u ON u.id = tp.user_id
        WHERE tp.is_available = TRUE
        "#,
    )
    .fetch_all(pool)
    .await?;

    let candidates: Vec<TechnicianCandidate> = rows
        .into_iter()
        .map(|r| TechnicianCandidate {
            technician_id: r.get("user_id"),
            name: r.get("full_name"),
            latitude: r.get("latitude"),
            longitude: r.get("longitude"),
            skills: r.get("skills"),
            active_work_orders: r.get("active_wo"),
        })
        .collect();

    rank_technicians_for_dispatch(target_lat, target_lon, required_skill, &candidates)
        .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn sync_offline_work_order_submission(
    pool: &PgPool,
    input: OfflineWoSyncItemInput,
) -> Result<OfflineWoSyncOutcome, DbError> {
    let sync_id = input.client_sync_id.trim();
    if sync_id.is_empty() {
        return Err(DbError::Validation("client_sync_id wajib diisi".into()));
    }

    let photos_json =
        serde_json::to_value(&input.photos).map_err(|e| DbError::Validation(e.to_string()))?;

    let inserted = sqlx::query(
        r#"
        INSERT INTO offline_wo_sync_logs (client_sync_id, work_order_id, technician_id, notes, photos_json)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (client_sync_id) DO NOTHING
        RETURNING synced_at
        "#,
    )
    .bind(sync_id)
    .bind(input.work_order_id)
    .bind(input.technician_id)
    .bind(input.notes.trim())
    .bind(&photos_json)
    .fetch_optional(pool)
    .await?;

    if let Some(row) = inserted {
        return Ok(OfflineWoSyncOutcome {
            client_sync_id: sync_id.to_string(),
            work_order_id: input.work_order_id,
            deduplicated: false,
            photo_count: input.photos.len(),
            synced_at: row.get("synced_at"),
        });
    }

    let existing = sqlx::query(
        "SELECT work_order_id, photos_json, synced_at FROM offline_wo_sync_logs WHERE client_sync_id = $1",
    )
    .bind(sync_id)
    .fetch_one(pool)
    .await?;

    let existing_photos: Vec<serde_json::Value> =
        serde_json::from_value(existing.get("photos_json")).unwrap_or_default();

    Ok(OfflineWoSyncOutcome {
        client_sync_id: sync_id.to_string(),
        work_order_id: existing.get("work_order_id"),
        deduplicated: true,
        photo_count: existing_photos.len(),
        synced_at: existing.get("synced_at"),
    })
}
