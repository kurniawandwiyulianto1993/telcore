use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AuditLogRecord {
    pub id: Uuid,
    pub actor_id: Option<Uuid>,
    pub actor_username: Option<String>,
    pub branch_id: Option<Uuid>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: String,
    pub ip_address: Option<String>,
    pub request_id: String,
    pub before_payload: Option<Value>,
    pub after_payload: Option<Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewAuditLog {
    pub actor_id: Option<Uuid>,
    pub actor_username: Option<String>,
    pub branch_id: Option<Uuid>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: String,
    pub ip_address: Option<String>,
    pub request_id: String,
    pub before_payload: Option<Value>,
    pub after_payload: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct AuditLogFilter {
    pub request_id: Option<String>,
    pub resource_type: Option<String>,
    pub branch_id: Option<Uuid>,
    pub limit: i64,
}

pub struct AuditRepo;

impl AuditRepo {
    pub async fn append_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        entry: NewAuditLog,
    ) -> Result<AuditLogRecord, DbError> {
        let row = sqlx::query_as!(
            AuditLogRecord,
            r#"
            INSERT INTO audit_logs (
                actor_id,
                actor_username,
                branch_id,
                action,
                resource_type,
                resource_id,
                ip_address,
                request_id,
                before_payload,
                after_payload
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            RETURNING
                id,
                actor_id,
                actor_username,
                branch_id,
                action,
                resource_type,
                resource_id,
                ip_address,
                request_id,
                before_payload,
                after_payload,
                created_at
            "#,
            entry.actor_id,
            entry.actor_username,
            entry.branch_id,
            entry.action,
            entry.resource_type,
            entry.resource_id,
            entry.ip_address,
            entry.request_id,
            entry.before_payload,
            entry.after_payload,
        )
        .fetch_one(&mut **tx)
        .await?;
        Ok(row)
    }

    pub async fn append(pool: &PgPool, entry: NewAuditLog) -> Result<AuditLogRecord, DbError> {
        let mut tx = pool.begin().await?;
        let row = Self::append_in_tx(&mut tx, entry).await?;
        tx.commit().await?;
        Ok(row)
    }

    pub async fn list(
        pool: &PgPool,
        filter: AuditLogFilter,
    ) -> Result<Vec<AuditLogRecord>, DbError> {
        let limit = filter.limit.clamp(1, 500);
        let rows = sqlx::query_as!(
            AuditLogRecord,
            r#"
            SELECT
                id,
                actor_id,
                actor_username,
                branch_id,
                action,
                resource_type,
                resource_id,
                ip_address,
                request_id,
                before_payload,
                after_payload,
                created_at
            FROM audit_logs
            WHERE ($1::text IS NULL OR request_id = $1)
              AND ($2::text IS NULL OR resource_type = $2)
              AND ($3::uuid IS NULL OR branch_id = $3)
            ORDER BY created_at DESC
            LIMIT $4
            "#,
            filter.request_id,
            filter.resource_type,
            filter.branch_id,
            limit,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }
}
