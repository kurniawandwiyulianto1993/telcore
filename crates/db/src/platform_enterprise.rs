use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    advance_approval_step, compute_webhook_retry_backoff, evaluate_approval_workflow,
    format_entity_invoice_number, generate_public_api_key, hash_public_api_key,
    normalize_entity_code, normalize_entity_npwp, sign_outbound_webhook, ApprovalResourceType,
    ApprovalRuleStep, EntityKind, MasterKey, SecretString,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateLegalEntityInput {
    pub code: String,
    pub name: String,
    pub entity_kind: String,
    pub parent_entity_id: Option<Uuid>,
    pub npwp: String,
    pub tax_address: String,
    pub invoice_prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LegalEntityRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub entity_kind: String,
    pub parent_entity_id: Option<Uuid>,
    pub npwp: String,
    pub tax_address: String,
    pub invoice_prefix: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityTaxReportSummary {
    pub legal_entity_id: Uuid,
    pub entity_code: String,
    pub entity_name: String,
    pub npwp: String,
    pub invoice_count: i64,
    pub subtotal_amount: Decimal,
    pub tax_amount: Decimal,
    pub total_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateApprovalWorkflowInput {
    pub legal_entity_id: Option<Uuid>,
    pub name: String,
    pub resource_type: String,
    pub steps: Vec<ApprovalRuleStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalWorkflowRecord {
    pub id: Uuid,
    pub legal_entity_id: Option<Uuid>,
    pub name: String,
    pub resource_type: String,
    pub is_active: bool,
    pub steps: Vec<ApprovalRuleStep>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitApprovalRequestInput {
    pub legal_entity_id: Option<Uuid>,
    pub workflow_id: Uuid,
    pub resource_id: Uuid,
    pub metric_value: Decimal,
    pub requested_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequestRecord {
    pub id: Uuid,
    pub legal_entity_id: Option<Uuid>,
    pub workflow_id: Uuid,
    pub resource_type: String,
    pub resource_id: Uuid,
    pub metric_value: Decimal,
    pub current_step: i32,
    pub total_steps: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideApprovalInput {
    pub approve: bool,
    pub actor_id: Option<Uuid>,
    pub actor_role: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePublicApiKeyInput {
    pub legal_entity_id: Uuid,
    pub name: String,
    pub scopes: Vec<String>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatedPublicApiKeyRecord {
    pub id: Uuid,
    pub legal_entity_id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub plaintext_key: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedPublicApiKey {
    pub id: Uuid,
    pub legal_entity_id: Uuid,
    pub entity_code: String,
    pub name: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateWebhookSubscriptionInput {
    pub legal_entity_id: Uuid,
    pub name: String,
    pub target_url: String,
    pub event_types: Vec<String>,
    pub signing_secret: String,
    pub max_attempts: Option<i32>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookSubscriptionRecord {
    pub id: Uuid,
    pub legal_entity_id: Uuid,
    pub name: String,
    pub target_url: String,
    pub event_types: Vec<String>,
    pub is_active: bool,
    pub max_attempts: i32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDeliveryRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub event_type: String,
    pub event_id: Uuid,
    pub timestamp_unix: i64,
    pub payload: serde_json::Value,
    pub signature: String,
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub last_http_status: Option<i32>,
    pub last_error: Option<String>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

pub async fn create_legal_entity(
    pool: &PgPool,
    input: CreateLegalEntityInput,
) -> Result<LegalEntityRecord, DbError> {
    let code =
        normalize_entity_code(&input.code).map_err(|e| DbError::Validation(e.to_string()))?;
    let kind =
        EntityKind::parse(&input.entity_kind).map_err(|e| DbError::Validation(e.to_string()))?;
    let npwp =
        normalize_entity_npwp(&input.npwp).map_err(|e| DbError::Validation(e.to_string()))?;
    let prefix = normalize_entity_code(&input.invoice_prefix)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DbError::Validation("nama entitas legal wajib diisi".into()));
    }

    let row = sqlx::query(
        r#"
        INSERT INTO legal_entities (code, name, entity_kind, parent_entity_id, npwp, tax_address, invoice_prefix)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING id, code, name, entity_kind, parent_entity_id, npwp, tax_address, invoice_prefix, is_active, created_at
        "#,
    )
    .bind(code)
    .bind(name)
    .bind(kind.as_str())
    .bind(input.parent_entity_id)
    .bind(npwp)
    .bind(input.tax_address.trim())
    .bind(prefix)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("kode, NPWP, atau invoice_prefix entitas sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(LegalEntityRecord {
        id: row.get("id"),
        code: row.get("code"),
        name: row.get("name"),
        entity_kind: row.get("entity_kind"),
        parent_entity_id: row.get("parent_entity_id"),
        npwp: row.get("npwp"),
        tax_address: row.get("tax_address"),
        invoice_prefix: row.get("invoice_prefix"),
        is_active: row.get("is_active"),
        created_at: row.get("created_at"),
    })
}

pub async fn list_legal_entities(pool: &PgPool) -> Result<Vec<LegalEntityRecord>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT id, code, name, entity_kind, parent_entity_id, npwp, tax_address, invoice_prefix, is_active, created_at
        FROM legal_entities
        ORDER BY created_at ASC
        "#,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| LegalEntityRecord {
            id: row.get("id"),
            code: row.get("code"),
            name: row.get("name"),
            entity_kind: row.get("entity_kind"),
            parent_entity_id: row.get("parent_entity_id"),
            npwp: row.get("npwp"),
            tax_address: row.get("tax_address"),
            invoice_prefix: row.get("invoice_prefix"),
            is_active: row.get("is_active"),
            created_at: row.get("created_at"),
        })
        .collect())
}

pub async fn assign_branch_to_entity(
    pool: &PgPool,
    legal_entity_id: Uuid,
    branch_id: Uuid,
) -> Result<(), DbError> {
    let res =
        sqlx::query("UPDATE branches SET legal_entity_id = $1, updated_at = NOW() WHERE id = $2")
            .bind(legal_entity_id)
            .bind(branch_id)
            .execute(pool)
            .await?;
    if res.rows_affected() == 0 {
        return Err(DbError::Validation("cabang tidak ditemukan".into()));
    }
    Ok(())
}

pub async fn allocate_entity_invoice_number(
    pool: &PgPool,
    legal_entity_id: Uuid,
    period_ym: &str,
) -> Result<String, DbError> {
    let mut tx = pool.begin().await?;
    let entity = sqlx::query("SELECT invoice_prefix FROM legal_entities WHERE id = $1")
        .bind(legal_entity_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::Validation("entitas legal tidak ditemukan".into()))?;
    let prefix: String = entity.get("invoice_prefix");

    let seq: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO entity_invoice_sequences (legal_entity_id, period_ym, last_seq)
        VALUES ($1, $2, 1)
        ON CONFLICT (legal_entity_id, period_ym)
        DO UPDATE SET last_seq = entity_invoice_sequences.last_seq + 1, updated_at = NOW()
        RETURNING last_seq
        "#,
    )
    .bind(legal_entity_id)
    .bind(period_ym.trim())
    .fetch_one(&mut *tx)
    .await?;

    let formatted = format_entity_invoice_number(&prefix, period_ym, seq)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    tx.commit().await?;
    Ok(formatted)
}

pub async fn entity_tax_report_summary(
    pool: &PgPool,
    legal_entity_id: Uuid,
) -> Result<EntityTaxReportSummary, DbError> {
    let row = sqlx::query(
        r#"
        SELECT
            e.id AS legal_entity_id,
            e.code AS entity_code,
            e.name AS entity_name,
            e.npwp,
            COUNT(i.id)::bigint AS invoice_count,
            COALESCE(SUM(i.subtotal_amount), 0) AS subtotal_amount,
            COALESCE(SUM(GREATEST(i.total_amount - i.subtotal_amount + i.discount_amount, 0)), 0) AS tax_amount,
            COALESCE(SUM(i.total_amount), 0) AS total_amount
        FROM legal_entities e
        LEFT JOIN invoices i ON i.legal_entity_id = e.id AND i.status <> 'void'
        WHERE e.id = $1
        GROUP BY e.id, e.code, e.name, e.npwp
        "#,
    )
    .bind(legal_entity_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("entitas legal tidak ditemukan".into()))?;

    Ok(EntityTaxReportSummary {
        legal_entity_id: row.get("legal_entity_id"),
        entity_code: row.get("entity_code"),
        entity_name: row.get("entity_name"),
        npwp: row.get("npwp"),
        invoice_count: row.get("invoice_count"),
        subtotal_amount: row.get("subtotal_amount"),
        tax_amount: row.get("tax_amount"),
        total_amount: row.get("total_amount"),
    })
}

pub async fn create_approval_workflow(
    pool: &PgPool,
    input: CreateApprovalWorkflowInput,
) -> Result<ApprovalWorkflowRecord, DbError> {
    let res_type = ApprovalResourceType::parse(&input.resource_type)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    if input.name.trim().is_empty() || input.steps.is_empty() {
        return Err(DbError::Validation(
            "nama workflow dan minimal 1 step approval wajib diisi".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let wf_row = sqlx::query(
        r#"
        INSERT INTO approval_workflows (legal_entity_id, name, resource_type)
        VALUES ($1, $2, $3)
        RETURNING id, legal_entity_id, name, resource_type, is_active, created_at
        "#,
    )
    .bind(input.legal_entity_id)
    .bind(input.name.trim())
    .bind(res_type.as_str())
    .fetch_one(&mut *tx)
    .await?;

    let wf_id: Uuid = wf_row.get("id");
    let mut sorted_steps = input.steps;
    sorted_steps.sort_by_key(|s| s.step_order);

    for step in &sorted_steps {
        sqlx::query(
            r#"
            INSERT INTO approval_workflow_steps (workflow_id, step_order, approver_role, min_threshold, max_threshold)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(wf_id)
        .bind(step.step_order)
        .bind(step.approver_role.trim())
        .bind(step.min_threshold)
        .bind(step.max_threshold)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(ApprovalWorkflowRecord {
        id: wf_id,
        legal_entity_id: wf_row.get("legal_entity_id"),
        name: wf_row.get("name"),
        resource_type: wf_row.get("resource_type"),
        is_active: wf_row.get("is_active"),
        steps: sorted_steps,
        created_at: wf_row.get("created_at"),
    })
}

pub async fn list_approval_workflows(
    pool: &PgPool,
) -> Result<Vec<ApprovalWorkflowRecord>, DbError> {
    let wfs = sqlx::query(
        "SELECT id, legal_entity_id, name, resource_type, is_active, created_at FROM approval_workflows ORDER BY created_at DESC",
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(wfs.len());
    for wf in wfs {
        let wf_id: Uuid = wf.get("id");
        let step_rows = sqlx::query(
            "SELECT step_order, approver_role, min_threshold, max_threshold FROM approval_workflow_steps WHERE workflow_id = $1 ORDER BY step_order ASC",
        )
        .bind(wf_id)
        .fetch_all(pool)
        .await?;
        let steps = step_rows
            .into_iter()
            .map(|r| ApprovalRuleStep {
                step_order: r.get("step_order"),
                approver_role: r.get("approver_role"),
                min_threshold: r.get("min_threshold"),
                max_threshold: r.get("max_threshold"),
            })
            .collect();
        out.push(ApprovalWorkflowRecord {
            id: wf_id,
            legal_entity_id: wf.get("legal_entity_id"),
            name: wf.get("name"),
            resource_type: wf.get("resource_type"),
            is_active: wf.get("is_active"),
            steps,
            created_at: wf.get("created_at"),
        });
    }
    Ok(out)
}

pub async fn submit_approval_request(
    pool: &PgPool,
    input: SubmitApprovalRequestInput,
) -> Result<ApprovalRequestRecord, DbError> {
    let wf = sqlx::query(
        "SELECT id, resource_type FROM approval_workflows WHERE id = $1 AND is_active = TRUE",
    )
    .bind(input.workflow_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("approval workflow aktif tidak ditemukan".into()))?;
    let resource_type: String = wf.get("resource_type");

    let step_rows = sqlx::query(
        "SELECT step_order, approver_role, min_threshold, max_threshold FROM approval_workflow_steps WHERE workflow_id = $1 ORDER BY step_order ASC",
    )
    .bind(input.workflow_id)
    .fetch_all(pool)
    .await?;
    let steps: Vec<ApprovalRuleStep> = step_rows
        .into_iter()
        .map(|r| ApprovalRuleStep {
            step_order: r.get("step_order"),
            approver_role: r.get("approver_role"),
            min_threshold: r.get("min_threshold"),
            max_threshold: r.get("max_threshold"),
        })
        .collect();

    let eval = evaluate_approval_workflow(input.metric_value, &steps)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let (total_steps, status) = if eval.requires_approval {
        (eval.matched_steps.len() as i32, "pending")
    } else {
        (1, "approved")
    };

    let row = sqlx::query(
        r#"
        INSERT INTO approval_requests (
            legal_entity_id, workflow_id, resource_type, resource_id,
            metric_value, current_step, total_steps, status, requested_by
        )
        VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8)
        RETURNING id, legal_entity_id, workflow_id, resource_type, resource_id,
                  metric_value, current_step, total_steps, status, created_at
        "#,
    )
    .bind(input.legal_entity_id)
    .bind(input.workflow_id)
    .bind(resource_type)
    .bind(input.resource_id)
    .bind(input.metric_value)
    .bind(total_steps)
    .bind(status)
    .bind(input.requested_by)
    .fetch_one(pool)
    .await?;

    Ok(ApprovalRequestRecord {
        id: row.get("id"),
        legal_entity_id: row.get("legal_entity_id"),
        workflow_id: row.get("workflow_id"),
        resource_type: row.get("resource_type"),
        resource_id: row.get("resource_id"),
        metric_value: row.get("metric_value"),
        current_step: row.get("current_step"),
        total_steps: row.get("total_steps"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
}

pub async fn decide_approval_request(
    pool: &PgPool,
    request_id: Uuid,
    input: DecideApprovalInput,
) -> Result<ApprovalRequestRecord, DbError> {
    let mut tx = pool.begin().await?;
    let req = sqlx::query(
        r#"
        SELECT id, current_step, total_steps, status
        FROM approval_requests
        WHERE id = $1
        FOR UPDATE
        "#,
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("approval request tidak ditemukan".into()))?;

    let status: String = req.get("status");
    if status != "pending" {
        return Err(DbError::Conflict(format!(
            "approval request sudah berstatus '{status}'"
        )));
    }
    let current_step: i32 = req.get("current_step");
    let total_steps: i32 = req.get("total_steps");

    let (next_step, next_status) = advance_approval_step(current_step, total_steps, input.approve)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    sqlx::query(
        r#"
        INSERT INTO approval_decisions (request_id, step_order, decision, actor_id, actor_role, notes)
        VALUES ($1, $2, $3, $4, $5, $6)
        "#,
    )
    .bind(request_id)
    .bind(current_step)
    .bind(if input.approve { "approved" } else { "rejected" })
    .bind(input.actor_id)
    .bind(input.actor_role.trim())
    .bind(input.notes.as_deref())
    .execute(&mut *tx)
    .await?;

    let updated = sqlx::query(
        r#"
        UPDATE approval_requests
        SET current_step = $2, status = $3, updated_at = NOW()
        WHERE id = $1
        RETURNING id, legal_entity_id, workflow_id, resource_type, resource_id,
                  metric_value, current_step, total_steps, status, created_at
        "#,
    )
    .bind(request_id)
    .bind(next_step)
    .bind(next_status.as_str())
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApprovalRequestRecord {
        id: updated.get("id"),
        legal_entity_id: updated.get("legal_entity_id"),
        workflow_id: updated.get("workflow_id"),
        resource_type: updated.get("resource_type"),
        resource_id: updated.get("resource_id"),
        metric_value: updated.get("metric_value"),
        current_step: updated.get("current_step"),
        total_steps: updated.get("total_steps"),
        status: updated.get("status"),
        created_at: updated.get("created_at"),
    })
}

pub async fn create_public_api_key(
    pool: &PgPool,
    input: CreatePublicApiKeyInput,
) -> Result<CreatedPublicApiKeyRecord, DbError> {
    if input.name.trim().is_empty() {
        return Err(DbError::Validation("nama API key wajib diisi".into()));
    }
    let generated =
        generate_public_api_key("tk_live").map_err(|e| DbError::Validation(e.to_string()))?;
    let scopes = if input.scopes.is_empty() {
        vec!["read".to_string()]
    } else {
        input.scopes
    };

    let row = sqlx::query(
        r#"
        INSERT INTO public_api_keys (legal_entity_id, name, key_prefix, key_hash, scopes, created_by)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, legal_entity_id, name, key_prefix, scopes, created_at
        "#,
    )
    .bind(input.legal_entity_id)
    .bind(input.name.trim())
    .bind(&generated.key_prefix)
    .bind(&generated.key_hash)
    .bind(&scopes)
    .bind(input.created_by)
    .fetch_one(pool)
    .await?;

    Ok(CreatedPublicApiKeyRecord {
        id: row.get("id"),
        legal_entity_id: row.get("legal_entity_id"),
        name: row.get("name"),
        key_prefix: row.get("key_prefix"),
        plaintext_key: generated.plaintext,
        scopes: row.get("scopes"),
        created_at: row.get("created_at"),
    })
}

pub async fn verify_public_api_key(
    pool: &PgPool,
    plaintext_key: &str,
) -> Result<Option<VerifiedPublicApiKey>, DbError> {
    let key_hash = hash_public_api_key(plaintext_key);
    let row = sqlx::query(
        r#"
        SELECT k.id, k.legal_entity_id, e.code AS entity_code, k.name, k.scopes
        FROM public_api_keys k
        JOIN legal_entities e ON e.id = k.legal_entity_id
        WHERE k.key_hash = $1 AND k.is_active = TRUE AND k.revoked_at IS NULL
        "#,
    )
    .bind(key_hash)
    .fetch_optional(pool)
    .await?;

    if let Some(r) = row {
        let id: Uuid = r.get("id");
        let _ = sqlx::query("UPDATE public_api_keys SET last_used_at = NOW() WHERE id = $1")
            .bind(id)
            .execute(pool)
            .await;
        Ok(Some(VerifiedPublicApiKey {
            id,
            legal_entity_id: r.get("legal_entity_id"),
            entity_code: r.get("entity_code"),
            name: r.get("name"),
            scopes: r.get("scopes"),
        }))
    } else {
        Ok(None)
    }
}

pub async fn revoke_public_api_key(pool: &PgPool, key_id: Uuid) -> Result<(), DbError> {
    let res = sqlx::query(
        "UPDATE public_api_keys SET is_active = FALSE, revoked_at = NOW() WHERE id = $1",
    )
    .bind(key_id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(DbError::Validation("API key tidak ditemukan".into()));
    }
    Ok(())
}

pub async fn create_webhook_subscription(
    pool: &PgPool,
    master_key: &MasterKey,
    input: CreateWebhookSubscriptionInput,
) -> Result<WebhookSubscriptionRecord, DbError> {
    if input.name.trim().is_empty()
        || !input.target_url.trim().starts_with("http")
        || input.event_types.is_empty()
        || input.signing_secret.trim().len() < 8
    {
        return Err(DbError::Validation(
            "nama, target_url (http/https), event_types, dan signing_secret (>=8 karakter) wajib valid".into(),
        ));
    }

    let secret = SecretString::new(input.signing_secret.trim().to_string())
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let enc = telcore_core::SecretCipher::new(master_key.clone())
        .encrypt_random(&secret, b"telcore:webhook-secret")
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let max_attempts = input.max_attempts.unwrap_or(5).clamp(1, 20);

    let row = sqlx::query(
        r#"
        INSERT INTO webhook_subscriptions (
            legal_entity_id, name, target_url, event_types,
            signing_secret_ciphertext, signing_secret_nonce, max_attempts, created_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, legal_entity_id, name, target_url, event_types, is_active, max_attempts, created_at
        "#,
    )
    .bind(input.legal_entity_id)
    .bind(input.name.trim())
    .bind(input.target_url.trim())
    .bind(&input.event_types)
    .bind(&enc.ciphertext)
    .bind(enc.nonce.as_slice())
    .bind(max_attempts)
    .bind(input.created_by)
    .fetch_one(pool)
    .await?;

    Ok(WebhookSubscriptionRecord {
        id: row.get("id"),
        legal_entity_id: row.get("legal_entity_id"),
        name: row.get("name"),
        target_url: row.get("target_url"),
        event_types: row.get("event_types"),
        is_active: row.get("is_active"),
        max_attempts: row.get("max_attempts"),
        created_at: row.get("created_at"),
    })
}

pub async fn list_webhook_subscriptions(
    pool: &PgPool,
) -> Result<Vec<WebhookSubscriptionRecord>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT id, legal_entity_id, name, target_url, event_types, is_active, max_attempts, created_at
        FROM webhook_subscriptions
        ORDER BY created_at DESC
        "#,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| WebhookSubscriptionRecord {
            id: row.get("id"),
            legal_entity_id: row.get("legal_entity_id"),
            name: row.get("name"),
            target_url: row.get("target_url"),
            event_types: row.get("event_types"),
            is_active: row.get("is_active"),
            max_attempts: row.get("max_attempts"),
            created_at: row.get("created_at"),
        })
        .collect())
}

pub async fn enqueue_webhook_event(
    pool: &PgPool,
    master_key: &MasterKey,
    legal_entity_id: Uuid,
    event_type: &str,
    payload: serde_json::Value,
) -> Result<Vec<WebhookDeliveryRecord>, DbError> {
    let subs = sqlx::query(
        r#"
        SELECT id, signing_secret_ciphertext, signing_secret_nonce, max_attempts
        FROM webhook_subscriptions
        WHERE legal_entity_id = $1
          AND is_active = TRUE
          AND $2 = ANY(event_types)
        "#,
    )
    .bind(legal_entity_id)
    .bind(event_type.trim())
    .fetch_all(pool)
    .await?;

    let payload_bytes =
        serde_json::to_vec(&payload).map_err(|e| DbError::Validation(e.to_string()))?;
    let event_id = Uuid::new_v4();
    let ts = Utc::now().timestamp();
    let mut created = Vec::with_capacity(subs.len());

    for sub in subs {
        let sub_id: Uuid = sub.get("id");
        let ct: Vec<u8> = sub.get("signing_secret_ciphertext");
        let nonce_vec: Vec<u8> = sub.get("signing_secret_nonce");
        let max_attempts: i32 = sub.get("max_attempts");
        let nonce: [u8; 12] = nonce_vec
            .as_slice()
            .try_into()
            .map_err(|_| DbError::Validation("nonce secret webhook tidak valid".into()))?;
        let secret = telcore_core::SecretCipher::new(master_key.clone())
            .decrypt(
                &telcore_core::EncryptedPayload {
                    ciphertext: ct,
                    nonce,
                },
                b"telcore:webhook-secret",
            )
            .map_err(|e| DbError::Validation(e.to_string()))?;
        let signature = sign_outbound_webhook(secret.expose_secret(), ts, &payload_bytes);

        let row = sqlx::query(
            r#"
            INSERT INTO webhook_deliveries (
                subscription_id, event_type, event_id, timestamp_unix,
                payload, signature, status, max_attempts
            )
            VALUES ($1, $2, $3, $4, $5, $6, 'pending', $7)
            RETURNING id, subscription_id, event_type, event_id, timestamp_unix,
                      payload, signature, status, attempts, max_attempts,
                      next_attempt_at, last_http_status, last_error, delivered_at, created_at
            "#,
        )
        .bind(sub_id)
        .bind(event_type.trim())
        .bind(event_id)
        .bind(ts)
        .bind(&payload)
        .bind(&signature)
        .bind(max_attempts)
        .fetch_one(pool)
        .await?;

        created.push(map_delivery_row(&row));
    }

    Ok(created)
}

pub async fn record_webhook_delivery_attempt(
    pool: &PgPool,
    delivery_id: Uuid,
    http_status: Option<i32>,
    error_message: Option<&str>,
) -> Result<WebhookDeliveryRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query(
        "SELECT attempts, max_attempts FROM webhook_deliveries WHERE id = $1 FOR UPDATE",
    )
    .bind(delivery_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("webhook delivery tidak ditemukan".into()))?;

    let next_attempt = cur.get::<i32, _>("attempts") + 1;
    let max_attempts: i32 = cur.get("max_attempts");
    let succeeded = http_status
        .map(|s| (200..300).contains(&s))
        .unwrap_or(false);

    let (status, next_attempt_at, delivered_at) = if succeeded {
        ("delivered", Utc::now(), Some(Utc::now()))
    } else if let Some(backoff_secs) =
        compute_webhook_retry_backoff(next_attempt, max_attempts, 30, 3600)
    {
        (
            "retrying",
            Utc::now() + Duration::seconds(backoff_secs),
            None,
        )
    } else {
        ("failed", Utc::now(), None)
    };

    let row = sqlx::query(
        r#"
        UPDATE webhook_deliveries
        SET attempts = $2,
            status = $3,
            next_attempt_at = $4,
            last_http_status = $5,
            last_error = $6,
            delivered_at = $7,
            updated_at = NOW()
        WHERE id = $1
        RETURNING id, subscription_id, event_type, event_id, timestamp_unix,
                  payload, signature, status, attempts, max_attempts,
                  next_attempt_at, last_http_status, last_error, delivered_at, created_at
        "#,
    )
    .bind(delivery_id)
    .bind(next_attempt)
    .bind(status)
    .bind(next_attempt_at)
    .bind(http_status)
    .bind(error_message)
    .bind(delivered_at)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(map_delivery_row(&row))
}

pub async fn list_webhook_deliveries(
    pool: &PgPool,
    subscription_id: Uuid,
) -> Result<Vec<WebhookDeliveryRecord>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT id, subscription_id, event_type, event_id, timestamp_unix,
               payload, signature, status, attempts, max_attempts,
               next_attempt_at, last_http_status, last_error, delivered_at, created_at
        FROM webhook_deliveries
        WHERE subscription_id = $1
        ORDER BY created_at DESC
        "#,
    )
    .bind(subscription_id)
    .fetch_all(pool)
    .await?;

    Ok(rows.iter().map(map_delivery_row).collect())
}

fn map_delivery_row(row: &sqlx::postgres::PgRow) -> WebhookDeliveryRecord {
    WebhookDeliveryRecord {
        id: row.get("id"),
        subscription_id: row.get("subscription_id"),
        event_type: row.get("event_type"),
        event_id: row.get("event_id"),
        timestamp_unix: row.get("timestamp_unix"),
        payload: row.get("payload"),
        signature: row.get("signature"),
        status: row.get("status"),
        attempts: row.get("attempts"),
        max_attempts: row.get("max_attempts"),
        next_attempt_at: row.get("next_attempt_at"),
        last_http_status: row.get("last_http_status"),
        last_error: row.get("last_error"),
        delivered_at: row.get("delivered_at"),
        created_at: row.get("created_at"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use telcore_core::verify_outbound_webhook_signature;

    #[sqlx::test(migrations = "./migrations")]
    async fn multi_entity_isolation_approval_builder_api_key_and_webhook_retries_e2e(pool: PgPool) {
        let master_key = MasterKey::from_bytes([0x55; 32]);

        // 1. Multi-Entity isolation (NPWP, invoice numbers, tax report)
        let ent_a = create_legal_entity(
            &pool,
            CreateLegalEntityInput {
                code: "PT-ALPHA".into(),
                name: "PT Alpha Net".into(),
                entity_kind: "subsidiary".into(),
                parent_entity_id: None,
                npwp: "01.111.111.1-111.000".into(),
                tax_address: "Medan".into(),
                invoice_prefix: "ALPHA".into(),
            },
        )
        .await
        .expect("ent_a");
        let ent_b = create_legal_entity(
            &pool,
            CreateLegalEntityInput {
                code: "PT-BETA".into(),
                name: "PT Beta Reseller".into(),
                entity_kind: "reseller".into(),
                parent_entity_id: Some(ent_a.id),
                npwp: "02.222.222.2-222.000".into(),
                tax_address: "Jakarta".into(),
                invoice_prefix: "BETA".into(),
            },
        )
        .await
        .expect("ent_b");

        let inv_a1 = allocate_entity_invoice_number(&pool, ent_a.id, "202612")
            .await
            .expect("a1");
        let inv_b1 = allocate_entity_invoice_number(&pool, ent_b.id, "202612")
            .await
            .expect("b1");
        assert_eq!(inv_a1, "INV-ALPHA-202612-000001");
        assert_eq!(inv_b1, "INV-BETA-202612-000001");

        // Seed minimal customer/subscription/invoices for each entity to verify isolated tax report
        let br_a: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name, legal_entity_id) VALUES ('BR-EA', 'Cabang A', $1) RETURNING id",
        )
        .bind(ent_a.id)
        .fetch_one(&pool)
        .await
        .expect("br_a");
        let cust_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-E28', 'residential', 'Budi Multi', '081200028', 'Medan') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
        )
        .bind(cust_id)
        .bind(br_a)
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-E28', 'Fiber 50', 50, 50, 0, 100000, 'silver', 'prof-50') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-E28', $1, $2, $3, 'active') RETURNING id",
        )
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO invoices (invoice_number, subscription_id, customer_id, legal_entity_id, idempotency_key,
             billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency, subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
             VALUES ($1, $2, $3, $4, 'idem-ea-1', 'postpaid', 'calendar_first', '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 100000, 0, 111000, 31, 31, 'issued')",
        )
        .bind(&inv_a1)
        .bind(sub_id)
        .bind(cust_id)
        .bind(ent_a.id)
        .execute(&pool)
        .await
        .expect("inv a");

        sqlx::query(
            "INSERT INTO invoices (invoice_number, subscription_id, customer_id, legal_entity_id, idempotency_key,
             billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency, subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
             VALUES ($1, $2, $3, $4, 'idem-eb-1', 'postpaid', 'calendar_first', '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 500000, 0, 555000, 31, 31, 'issued')",
        )
        .bind(&inv_b1)
        .bind(sub_id)
        .bind(cust_id)
        .bind(ent_b.id)
        .execute(&pool)
        .await
        .expect("inv b");

        let tax_a = entity_tax_report_summary(&pool, ent_a.id)
            .await
            .expect("tax a");
        let tax_b = entity_tax_report_summary(&pool, ent_b.id)
            .await
            .expect("tax b");
        assert_eq!(tax_a.npwp, "011111111111000");
        assert_eq!(tax_a.tax_amount, Decimal::from(11000));
        assert_eq!(tax_b.npwp, "022222222222000");
        assert_eq!(tax_b.tax_amount, Decimal::from(55000));

        // 2. Custom Approval Workflow Builder (2-step dynamic threshold)
        let wf = create_approval_workflow(
            &pool,
            CreateApprovalWorkflowInput {
                legal_entity_id: Some(ent_a.id),
                name: "Diskon Enterprise".into(),
                resource_type: "discount".into(),
                steps: vec![
                    ApprovalRuleStep {
                        step_order: 1,
                        approver_role: "branch_manager".into(),
                        min_threshold: Decimal::from(10),
                        max_threshold: None,
                    },
                    ApprovalRuleStep {
                        step_order: 2,
                        approver_role: "finance_director".into(),
                        min_threshold: Decimal::from(25),
                        max_threshold: None,
                    },
                ],
            },
        )
        .await
        .expect("wf");

        let req = submit_approval_request(
            &pool,
            SubmitApprovalRequestInput {
                legal_entity_id: Some(ent_a.id),
                workflow_id: wf.id,
                resource_id: Uuid::new_v4(),
                metric_value: Decimal::from(30),
                requested_by: None,
            },
        )
        .await
        .expect("req");
        assert_eq!(req.status, "pending");
        assert_eq!(req.total_steps, 2);

        let step1 = decide_approval_request(
            &pool,
            req.id,
            DecideApprovalInput {
                approve: true,
                actor_id: None,
                actor_role: "branch_manager".into(),
                notes: Some("OK L1".into()),
            },
        )
        .await
        .expect("step1");
        assert_eq!(step1.status, "pending");
        assert_eq!(step1.current_step, 2);

        let step2 = decide_approval_request(
            &pool,
            req.id,
            DecideApprovalInput {
                approve: true,
                actor_id: None,
                actor_role: "finance_director".into(),
                notes: Some("OK L2".into()),
            },
        )
        .await
        .expect("step2");
        assert_eq!(step2.status, "approved");

        // 3. Public API Key create -> verify -> revoke
        let key = create_public_api_key(
            &pool,
            CreatePublicApiKeyInput {
                legal_entity_id: ent_a.id,
                name: "ERP Integrator".into(),
                scopes: vec!["read".into(), "webhooks".into()],
                created_by: None,
            },
        )
        .await
        .expect("key");
        let verified = verify_public_api_key(&pool, &key.plaintext_key)
            .await
            .expect("verify")
            .expect("some");
        assert_eq!(verified.entity_code, "PT-ALPHA");

        revoke_public_api_key(&pool, key.id).await.expect("revoke");
        assert!(verify_public_api_key(&pool, &key.plaintext_key)
            .await
            .expect("verify2")
            .is_none());

        // 4. Outbound Webhook subscription + HMAC + retry backoff + delivery logs
        let sub = create_webhook_subscription(
            &pool,
            &master_key,
            CreateWebhookSubscriptionInput {
                legal_entity_id: ent_a.id,
                name: "Billing Listener".into(),
                target_url: "https://partner.example.com/webhooks/telcore".into(),
                event_types: vec!["invoice.paid".into(), "customer.activated".into()],
                signing_secret: "whsec_partner_secret_123".into(),
                max_attempts: Some(3),
                created_by: None,
            },
        )
        .await
        .expect("sub");

        let payload = serde_json::json!({ "invoice_number": inv_a1, "amount": "111000" });
        let deliveries = enqueue_webhook_event(
            &pool,
            &master_key,
            ent_a.id,
            "invoice.paid",
            payload.clone(),
        )
        .await
        .expect("enqueue");
        assert_eq!(deliveries.len(), 1);
        let d = &deliveries[0];
        let payload_bytes = serde_json::to_vec(&payload).unwrap();
        assert!(verify_outbound_webhook_signature(
            "whsec_partner_secret_123",
            d.timestamp_unix,
            &payload_bytes,
            &d.signature
        ));

        // Attempt 1 fails with 503 -> retrying with backoff
        let r1 = record_webhook_delivery_attempt(&pool, d.id, Some(503), Some("upstream timeout"))
            .await
            .expect("r1");
        assert_eq!(r1.status, "retrying");
        assert_eq!(r1.attempts, 1);
        assert!(r1.next_attempt_at > r1.created_at);

        // Attempt 2 succeeds with 200 -> delivered
        let r2 = record_webhook_delivery_attempt(&pool, d.id, Some(200), None)
            .await
            .expect("r2");
        assert_eq!(r2.status, "delivered");
        assert_eq!(r2.attempts, 2);
        assert!(r2.delivered_at.is_some());

        let logs = list_webhook_deliveries(&pool, sub.id).await.expect("logs");
        assert_eq!(logs.len(), 1);
    }
}
