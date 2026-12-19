use crate::outbox::{NewOutboxEvent, OutboxRepo};
use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use telcore_core::{
    build_coretax_export, calculate_tax_breakdown, determine_adjustment_initial_status,
    validate_coretax_xml, AdjustmentStatus, AdjustmentType, CoretaxExportSummary, DppMode, TaxMode,
    TaxRule, TaxSubledgerEntry,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaxConfigRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub tax_mode: String,
    pub dpp_mode: String,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpsertTaxConfigInput {
    pub code: String,
    pub name: String,
    pub tax_mode: TaxMode,
    pub dpp_mode: DppMode,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingAdjustmentRecord {
    pub id: Uuid,
    pub note_number: String,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub adjustment_type: String,
    pub status: String,
    pub currency: String,
    pub amount: Decimal,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub requires_manager_approval: bool,
    pub approval_threshold_snapshot: Decimal,
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub approval_notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateAdjustmentInput {
    pub invoice_id: Uuid,
    pub adjustment_type: AdjustmentType,
    pub amount: Decimal,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone)]
pub struct DecideAdjustmentInput {
    pub adjustment_id: Uuid,
    pub approve: bool,
    pub decided_by: Uuid,
    pub notes: Option<String>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceReceivableSummary {
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub currency: String,
    pub original_total: Decimal,
    pub approved_credit_total: Decimal,
    pub approved_debit_total: Decimal,
    pub pending_credit_total: Decimal,
    pub paid_amount: Decimal,
    pub net_receivable: Decimal,
}

fn scale4(mut d: Decimal) -> Decimal {
    d.rescale(4);
    d
}

pub struct TaxConfigRepo;

impl TaxConfigRepo {
    pub async fn get_active(pool: &PgPool) -> Result<TaxConfigRecord, DbError> {
        let row = sqlx::query_as!(
            TaxConfigRecord,
            r#"
            SELECT
                id,
                code,
                name,
                tax_mode,
                dpp_mode,
                vat_rate,
                dpp_numerator,
                dpp_denominator,
                credit_note_approval_threshold,
                seller_npwp,
                seller_name,
                effective_from,
                effective_to,
                is_active,
                created_at,
                updated_at
            FROM tax_configurations
            WHERE is_active = TRUE
            ORDER BY effective_from DESC, created_at DESC
            LIMIT 1
            "#,
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Sqlx(sqlx::Error::RowNotFound))?;

        Ok(row)
    }

    pub async fn get_by_code(pool: &PgPool, code: &str) -> Result<TaxConfigRecord, DbError> {
        let row = sqlx::query_as!(
            TaxConfigRecord,
            r#"
            SELECT
                id,
                code,
                name,
                tax_mode,
                dpp_mode,
                vat_rate,
                dpp_numerator,
                dpp_denominator,
                credit_note_approval_threshold,
                seller_npwp,
                seller_name,
                effective_from,
                effective_to,
                is_active,
                created_at,
                updated_at
            FROM tax_configurations
            WHERE code = $1
            "#,
            code.trim(),
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Sqlx(sqlx::Error::RowNotFound))?;

        Ok(row)
    }

    pub async fn upsert_config(
        pool: &PgPool,
        input: UpsertTaxConfigInput,
    ) -> Result<TaxConfigRecord, DbError> {
        if input.code.trim().is_empty() || input.name.trim().is_empty() {
            return Err(DbError::Validation(
                "tax configuration code and name are required".to_string(),
            ));
        }
        if input.vat_rate < Decimal::ZERO || input.vat_rate > Decimal::ONE {
            return Err(DbError::Validation(
                "vat_rate must be between 0 and 1".to_string(),
            ));
        }
        if input.dpp_numerator <= 0 || input.dpp_denominator <= 0 {
            return Err(DbError::Validation(
                "dpp_numerator and dpp_denominator must be > 0".to_string(),
            ));
        }
        if input.credit_note_approval_threshold < Decimal::ZERO {
            return Err(DbError::Validation(
                "credit_note_approval_threshold must be >= 0".to_string(),
            ));
        }

        let mut tx = pool.begin().await?;

        if input.is_active {
            sqlx::query!(
                r#"
                UPDATE tax_configurations
                SET is_active = FALSE, updated_at = NOW()
                WHERE is_active = TRUE AND code <> $1
                "#,
                input.code.trim(),
            )
            .execute(&mut *tx)
            .await?;
        }

        let row = sqlx::query_as!(
            TaxConfigRecord,
            r#"
            INSERT INTO tax_configurations (
                code,
                name,
                tax_mode,
                dpp_mode,
                vat_rate,
                dpp_numerator,
                dpp_denominator,
                credit_note_approval_threshold,
                seller_npwp,
                seller_name,
                effective_from,
                effective_to,
                is_active
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
            ON CONFLICT (code) DO UPDATE SET
                name = EXCLUDED.name,
                tax_mode = EXCLUDED.tax_mode,
                dpp_mode = EXCLUDED.dpp_mode,
                vat_rate = EXCLUDED.vat_rate,
                dpp_numerator = EXCLUDED.dpp_numerator,
                dpp_denominator = EXCLUDED.dpp_denominator,
                credit_note_approval_threshold = EXCLUDED.credit_note_approval_threshold,
                seller_npwp = EXCLUDED.seller_npwp,
                seller_name = EXCLUDED.seller_name,
                effective_from = EXCLUDED.effective_from,
                effective_to = EXCLUDED.effective_to,
                is_active = EXCLUDED.is_active,
                updated_at = NOW()
            RETURNING
                id,
                code,
                name,
                tax_mode,
                dpp_mode,
                vat_rate,
                dpp_numerator,
                dpp_denominator,
                credit_note_approval_threshold,
                seller_npwp,
                seller_name,
                effective_from,
                effective_to,
                is_active,
                created_at,
                updated_at
            "#,
            input.code.trim(),
            input.name.trim(),
            input.tax_mode.as_str(),
            input.dpp_mode.as_str(),
            input.vat_rate,
            input.dpp_numerator,
            input.dpp_denominator,
            input.credit_note_approval_threshold,
            input.seller_npwp.trim(),
            input.seller_name.trim(),
            input.effective_from,
            input.effective_to,
            input.is_active,
        )
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(row)
    }
}

pub struct AdjustmentRepo;

impl AdjustmentRepo {
    pub async fn create_adjustment(
        pool: &PgPool,
        input: CreateAdjustmentInput,
    ) -> Result<BillingAdjustmentRecord, DbError> {
        if input.amount <= Decimal::ZERO {
            return Err(DbError::Validation(
                "adjustment amount must be greater than zero".to_string(),
            ));
        }
        if input.reason.trim().is_empty() {
            return Err(DbError::Validation(
                "adjustment reason is required".to_string(),
            ));
        }
        if input.idempotency_key.trim().is_empty() {
            return Err(DbError::Validation(
                "idempotency_key is required".to_string(),
            ));
        }

        let mut tx = pool.begin().await?;

        // Idempotent replay check
        if let Some(existing) = sqlx::query_as!(
            BillingAdjustmentRecord,
            r#"
            SELECT
                id,
                note_number,
                invoice_id,
                customer_id,
                adjustment_type,
                status,
                currency,
                amount,
                reason,
                sla_target_percent,
                sla_downtime_minutes,
                sla_period_minutes,
                requires_manager_approval,
                approval_threshold_snapshot,
                idempotency_key,
                created_by,
                approved_by,
                approved_at,
                approval_notes,
                created_at,
                updated_at
            FROM billing_adjustments
            WHERE idempotency_key = $1
            "#,
            input.idempotency_key.trim(),
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(existing);
        }

        let invoice = sqlx::query!(
            r#"
            SELECT id, invoice_number, customer_id, currency, issue_date
            FROM invoices
            WHERE id = $1
            "#,
            input.invoice_id,
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::Sqlx(sqlx::Error::RowNotFound))?;

        let threshold: Decimal = sqlx::query_scalar!(
            r#"
            SELECT credit_note_approval_threshold
            FROM tax_configurations
            WHERE is_active = TRUE
            ORDER BY effective_from DESC, created_at DESC
            LIMIT 1
            "#,
        )
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| Decimal::new(5_000_000_000, 4));

        let (initial_status, requires_approval) =
            determine_adjustment_initial_status(input.adjustment_type, input.amount, threshold);

        let id = Uuid::new_v4();
        let short_suffix = &id.simple().to_string()[..8].to_ascii_uppercase();
        let note_number = format!(
            "{}/{}/{}",
            input.adjustment_type.prefix(),
            invoice.issue_date.format("%Y%m"),
            short_suffix
        );

        let approved_at = if initial_status == AdjustmentStatus::Approved {
            Some(Utc::now())
        } else {
            None
        };

        let record = sqlx::query_as!(
            BillingAdjustmentRecord,
            r#"
            INSERT INTO billing_adjustments (
                id,
                note_number,
                invoice_id,
                customer_id,
                adjustment_type,
                status,
                currency,
                amount,
                reason,
                sla_target_percent,
                sla_downtime_minutes,
                sla_period_minutes,
                requires_manager_approval,
                approval_threshold_snapshot,
                idempotency_key,
                created_by,
                approved_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
            RETURNING
                id,
                note_number,
                invoice_id,
                customer_id,
                adjustment_type,
                status,
                currency,
                amount,
                reason,
                sla_target_percent,
                sla_downtime_minutes,
                sla_period_minutes,
                requires_manager_approval,
                approval_threshold_snapshot,
                idempotency_key,
                created_by,
                approved_by,
                approved_at,
                approval_notes,
                created_at,
                updated_at
            "#,
            id,
            note_number,
            invoice.id,
            invoice.customer_id,
            input.adjustment_type.as_str(),
            initial_status.as_str(),
            invoice.currency,
            input.amount,
            input.reason.trim(),
            input.sla_target_percent,
            input.sla_downtime_minutes,
            input.sla_period_minutes,
            requires_approval,
            threshold,
            input.idempotency_key.trim(),
            input.created_by,
            approved_at,
        )
        .fetch_one(&mut *tx)
        .await?;

        let event_type = if initial_status == AdjustmentStatus::PendingApproval {
            "billing.adjustment.pending_approval"
        } else {
            "billing.adjustment.approved"
        };
        OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "billing_adjustment".to_string(),
                aggregate_id: record.id.to_string(),
                event_type: event_type.to_string(),
                subject: format!("telcore.{event_type}"),
                trace_id: input.trace_id,
                payload: json!({
                    "adjustment_id": record.id,
                    "note_number": record.note_number,
                    "invoice_id": record.invoice_id,
                    "invoice_number": invoice.invoice_number,
                    "customer_id": record.customer_id,
                    "adjustment_type": record.adjustment_type,
                    "status": record.status,
                    "amount": record.amount.to_string(),
                    "currency": record.currency,
                }),
                max_attempts: 5,
            },
        )
        .await?;

        tx.commit().await?;
        Ok(record)
    }

    pub async fn decide_adjustment(
        pool: &PgPool,
        input: DecideAdjustmentInput,
    ) -> Result<BillingAdjustmentRecord, DbError> {
        let mut tx = pool.begin().await?;

        let current = sqlx::query!(
            r#"
            SELECT id, status, invoice_id, customer_id, note_number, adjustment_type, amount, currency
            FROM billing_adjustments
            WHERE id = $1
            FOR UPDATE
            "#,
            input.adjustment_id,
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            DbError::Sqlx(sqlx::Error::RowNotFound)
        })?;

        if current.status != AdjustmentStatus::PendingApproval.as_str() {
            return Err(DbError::Conflict(format!(
                "billing adjustment {} is already {}",
                input.adjustment_id, current.status
            )));
        }

        let target_status = if input.approve {
            AdjustmentStatus::Approved.as_str()
        } else {
            AdjustmentStatus::Rejected.as_str()
        };

        let updated = sqlx::query_as!(
            BillingAdjustmentRecord,
            r#"
            UPDATE billing_adjustments
            SET status = $2,
                approved_by = $3,
                approved_at = NOW(),
                approval_notes = $4,
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                note_number,
                invoice_id,
                customer_id,
                adjustment_type,
                status,
                currency,
                amount,
                reason,
                sla_target_percent,
                sla_downtime_minutes,
                sla_period_minutes,
                requires_manager_approval,
                approval_threshold_snapshot,
                idempotency_key,
                created_by,
                approved_by,
                approved_at,
                approval_notes,
                created_at,
                updated_at
            "#,
            input.adjustment_id,
            target_status,
            input.decided_by,
            input.notes,
        )
        .fetch_one(&mut *tx)
        .await?;

        let event_type = if input.approve {
            "billing.adjustment.approved"
        } else {
            "billing.adjustment.rejected"
        };
        OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "billing_adjustment".to_string(),
                aggregate_id: updated.id.to_string(),
                event_type: event_type.to_string(),
                subject: format!("telcore.{event_type}"),
                trace_id: input.trace_id,
                payload: json!({
                    "adjustment_id": updated.id,
                    "note_number": updated.note_number,
                    "invoice_id": updated.invoice_id,
                    "customer_id": updated.customer_id,
                    "adjustment_type": updated.adjustment_type,
                    "status": updated.status,
                    "amount": updated.amount.to_string(),
                    "currency": updated.currency,
                    "decided_by": input.decided_by,
                }),
                max_attempts: 5,
            },
        )
        .await?;

        tx.commit().await?;
        Ok(updated)
    }

    pub async fn get_invoice_receivable_summary(
        pool: &PgPool,
        invoice_id: Uuid,
    ) -> Result<InvoiceReceivableSummary, DbError> {
        let inv = sqlx::query!(
            r#"
            SELECT id, invoice_number, currency, total_amount, paid_amount
            FROM invoices
            WHERE id = $1
            "#,
            invoice_id,
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Sqlx(sqlx::Error::RowNotFound))?;

        let agg = sqlx::query!(
            r#"
            SELECT
                COALESCE(SUM(CASE WHEN status = 'approved' AND adjustment_type IN ('credit_note', 'sla_restitution') THEN amount ELSE 0 END), 0) AS "approved_credit!",
                COALESCE(SUM(CASE WHEN status = 'approved' AND adjustment_type = 'debit_note' THEN amount ELSE 0 END), 0) AS "approved_debit!",
                COALESCE(SUM(CASE WHEN status = 'pending_approval' AND adjustment_type IN ('credit_note', 'sla_restitution') THEN amount ELSE 0 END), 0) AS "pending_credit!"
            FROM billing_adjustments
            WHERE invoice_id = $1
            "#,
            invoice_id,
        )
        .fetch_one(pool)
        .await?;

        let original_total = scale4(inv.total_amount);
        let approved_credit_total = scale4(agg.approved_credit);
        let approved_debit_total = scale4(agg.approved_debit);
        let pending_credit_total = scale4(agg.pending_credit);
        let paid_amount = scale4(inv.paid_amount);
        let net = (original_total + approved_debit_total - approved_credit_total - paid_amount)
            .max(Decimal::ZERO);

        Ok(InvoiceReceivableSummary {
            invoice_id: inv.id,
            invoice_number: inv.invoice_number,
            currency: inv.currency,
            original_total,
            approved_credit_total,
            approved_debit_total,
            pending_credit_total,
            paid_amount,
            net_receivable: scale4(net),
        })
    }

    pub async fn generate_coretax_export(
        pool: &PgPool,
        tax_period_ym: &str,
        tax_config_code: Option<&str>,
    ) -> Result<CoretaxExportSummary, DbError> {
        let cfg = match tax_config_code {
            Some(code) if !code.trim().is_empty() => TaxConfigRepo::get_by_code(pool, code).await?,
            _ => TaxConfigRepo::get_active(pool).await?,
        };

        let tax_mode =
            TaxMode::parse(&cfg.tax_mode).map_err(|e| DbError::Validation(e.to_string()))?;
        let dpp_mode =
            DppMode::parse(&cfg.dpp_mode).map_err(|e| DbError::Validation(e.to_string()))?;

        let rule = TaxRule {
            tax_mode,
            dpp_mode,
            vat_rate: cfg.vat_rate,
            dpp_numerator: cfg.dpp_numerator,
            dpp_denominator: cfg.dpp_denominator,
        };

        let rows = sqlx::query!(
            r#"
            SELECT
                i.id AS invoice_id,
                i.invoice_number,
                i.issue_date,
                i.total_amount,
                i.currency,
                c.full_name AS customer_name,
                c.npwp AS customer_npwp,
                COALESCE(SUM(CASE WHEN a.status = 'approved' AND a.adjustment_type = 'debit_note' THEN a.amount ELSE 0 END), 0) AS "approved_debit!",
                COALESCE(SUM(CASE WHEN a.status = 'approved' AND a.adjustment_type IN ('credit_note', 'sla_restitution') THEN a.amount ELSE 0 END), 0) AS "approved_credit!"
            FROM invoices i
            INNER JOIN customers c ON c.id = i.customer_id
            LEFT JOIN billing_adjustments a ON a.invoice_id = i.id
            WHERE TO_CHAR(i.issue_date, 'YYYY-MM') = $1
            GROUP BY i.id, i.invoice_number, i.issue_date, i.total_amount, i.currency, c.full_name, c.npwp
            ORDER BY i.issue_date ASC, i.invoice_number ASC
            "#,
            tax_period_ym.trim(),
        )
        .fetch_all(pool)
        .await?;

        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            let net_base =
                (row.total_amount + row.approved_debit - row.approved_credit).max(Decimal::ZERO);
            let tax = calculate_tax_breakdown(net_base, &rule)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            entries.push(TaxSubledgerEntry {
                invoice_id: row.invoice_id,
                invoice_number: row.invoice_number,
                issue_date: row.issue_date,
                customer_name: row.customer_name,
                customer_npwp: row.customer_npwp,
                net_base_amount: tax.gross_base,
                dpp_amount: tax.dpp,
                vat_amount: tax.vat_amount,
                total_amount: tax.total_with_vat,
                currency: row.currency,
            });
        }

        let export =
            build_coretax_export(tax_period_ym, &cfg.seller_npwp, &cfg.seller_name, &entries)
                .map_err(|e| DbError::Validation(e.to_string()))?;

        validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            export.grand_vat_total,
        )
        .map_err(|e| DbError::Validation(e.to_string()))?;

        Ok(export)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing::BillingRepo;
    use std::str::FromStr;
    use telcore_core::{
        calculate_invoice_draft, resolve_billing_period, validate_coretax_xml, BillingCycleType,
        BillingModel,
    };

    #[sqlx::test(migrations = "./migrations")]
    async fn adjustments_approval_immutability_and_coretax_export_match_subledger(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('TAX1', 'Jakarta Tax') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let corp_cust_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address)
            VALUES ('CUST-TAX-NPWP', 'corporate', 'PT Pelanggan NPWP', '0123456789012345', 'corp@example.com', '081200001111', 'Jl. Sudirman 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("corp");

        let retail_cust_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-TAX-RET', 'residential', 'Siti Retail', '3174011203900099', 'siti@example.com', '081200002222', 'Jl. Melati 2')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("retail");

        let loc_corp: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'HQ', 'Jl. Sudirman 1') RETURNING id",
        )
        .bind(corp_cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc1");

        let loc_ret: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'Home', 'Jl. Melati 2') RETURNING id",
        )
        .bind(retail_cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc2");

        let pkg_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PKG-TAX-1G', 'Dedicated 1Gbps', 1000, 1000, 'IDR', 0.0000, 1200000.0000, 'platinum', 'prof-1g')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub_corp: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day)
            VALUES ('SUB-TAX-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(corp_cust_id)
        .bind(loc_corp)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub1");

        let sub_ret: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day)
            VALUES ('SUB-TAX-2', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(retail_cust_id)
        .bind(loc_ret)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub2");

        let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let drafts: Vec<_> = chunk
            .iter()
            .map(|item| {
                let period = resolve_billing_period(
                    BillingModel::Prepaid,
                    BillingCycleType::CalendarFirst,
                    item.activation_date,
                    run_date,
                )
                .expect("res")
                .expect("per");
                calculate_invoice_draft(item, period, run_date, 14).expect("draft")
            })
            .collect();
        let run = BillingRepo::create_billing_run(&pool, run_date, "trace-tax-seed")
            .await
            .expect("run");
        BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-tax-seed", false)
            .await
            .expect("insert");

        let inv_corp = &BillingRepo::list_invoices_for_subscription(&pool, sub_corp)
            .await
            .expect("inv1")[0];
        let inv_ret = &BillingRepo::list_invoices_for_subscription(&pool, sub_ret)
            .await
            .expect("inv2")[0];

        // 1. High-value Credit Note (600,000 > 500,000 threshold) MUST be pending_approval
        let high_cn = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv_corp.id,
                adjustment_type: AdjustmentType::CreditNote,
                amount: Decimal::from_str("600000.0000").expect("600k"),
                reason: "Koreksi tarif kontrak korporat".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "cn-high-001".to_string(),
                created_by: None,
                trace_id: "trace-cn-1".to_string(),
            },
        )
        .await
        .expect("high cn");
        assert_eq!(high_cn.status, "pending_approval");
        assert!(high_cn.requires_manager_approval);

        let rec_before = AdjustmentRepo::get_invoice_receivable_summary(&pool, inv_corp.id)
            .await
            .expect("rec before");
        assert_eq!(rec_before.original_total.to_string(), "1200000.0000");
        assert_eq!(rec_before.approved_credit_total.to_string(), "0.0000");
        assert_eq!(rec_before.pending_credit_total.to_string(), "600000.0000");
        assert_eq!(rec_before.net_receivable.to_string(), "1200000.0000");

        // 2. Manager approves high-value Credit Note -> now net_receivable drops to 600,000.0000
        let manager_id = Uuid::new_v4();
        let approved_cn = AdjustmentRepo::decide_adjustment(
            &pool,
            DecideAdjustmentInput {
                adjustment_id: high_cn.id,
                approve: true,
                decided_by: manager_id,
                notes: Some("Disetujui Finance Manager".to_string()),
                trace_id: "trace-cn-approve".to_string(),
            },
        )
        .await
        .expect("approve cn");
        assert_eq!(approved_cn.status, "approved");

        let rec_after = AdjustmentRepo::get_invoice_receivable_summary(&pool, inv_corp.id)
            .await
            .expect("rec after");
        assert_eq!(rec_after.original_total.to_string(), "1200000.0000");
        assert_eq!(rec_after.approved_credit_total.to_string(), "600000.0000");
        assert_eq!(rec_after.net_receivable.to_string(), "600000.0000");

        // Direct DELETE on billing_adjustments is forbidden by trigger
        assert!(sqlx::query("DELETE FROM billing_adjustments WHERE id = $1")
            .bind(high_cn.id)
            .execute(&pool)
            .await
            .is_err());

        // 3. Debit Note on retail invoice (+120,000 -> net 1,320,000)
        let dn = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv_ret.id,
                adjustment_type: AdjustmentType::DebitNote,
                amount: Decimal::from_str("120000.0000").expect("120k"),
                reason: "Tambahan biaya kabel penarikan".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "dn-ret-001".to_string(),
                created_by: None,
                trace_id: "trace-dn-1".to_string(),
            },
        )
        .await
        .expect("dn");
        assert_eq!(dn.status, "approved");

        // 4. Generate Coretax export for 2026-03 using default PPN_12_NILAI_LAIN (11/12 * 12%)
        let export = AdjustmentRepo::generate_coretax_export(&pool, "2026-03", None)
            .await
            .expect("coretax export");
        assert_eq!(export.npwp_entry_count, 1);
        assert_eq!(export.non_npwp_entry_count, 1);
        assert_eq!(export.npwp_dpp_total.to_string(), "550000.0000");
        assert_eq!(export.npwp_vat_total.to_string(), "66000.0000");
        assert_eq!(export.non_npwp_dpp_total.to_string(), "1210000.0000");
        assert_eq!(export.non_npwp_vat_total.to_string(), "145200.0000");
        assert_eq!(export.grand_dpp_total.to_string(), "1760000.0000");
        assert_eq!(export.grand_vat_total.to_string(), "211200.0000");
        validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            export.grand_vat_total,
        )
        .expect("xml matches subledger 100%");
    }
}
