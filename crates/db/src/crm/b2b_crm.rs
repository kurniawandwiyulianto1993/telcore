use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    calculate_partner_commission, calculate_quotation_totals, evaluate_churn_risk,
    render_quotation_pdf, ChurnRiskEvaluation, QuotationLineItem, QuotationPdfInput,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateQuotationInput {
    pub quote_number: String,
    pub customer_id: Uuid,
    pub currency: String,
    pub valid_until: NaiveDate,
    pub items: Vec<QuotationLineItem>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotationRecord {
    pub id: Uuid,
    pub quote_number: String,
    pub version: i32,
    pub customer_id: Uuid,
    pub currency: String,
    pub valid_until: NaiveDate,
    pub items: Vec<QuotationLineItem>,
    pub subtotal: Decimal,
    pub discount_total: Decimal,
    pub net_total: Decimal,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractRecord {
    pub id: Uuid,
    pub contract_number: String,
    pub quotation_id: Uuid,
    pub customer_id: Uuid,
    pub currency: String,
    pub total_value: Decimal,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePartnerInput {
    pub code: String,
    pub name: String,
    pub partner_type: String,
    pub commission_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartnerRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub partner_type: String,
    pub commission_percent: Decimal,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartnerCommissionRecord {
    pub id: Uuid,
    pub partner_id: Uuid,
    pub contract_id: Option<Uuid>,
    pub invoice_id: Option<Uuid>,
    pub deal_amount: Decimal,
    pub commission_percent: Decimal,
    pub commission_amount: Decimal,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

pub async fn create_quotation_version(
    pool: &PgPool,
    input: CreateQuotationInput,
) -> Result<QuotationRecord, DbError> {
    let qnum = input.quote_number.trim().to_uppercase();
    if qnum.is_empty() {
        return Err(DbError::Validation("quote_number wajib diisi".into()));
    }
    let currency = input.currency.trim().to_uppercase();
    if currency.len() != 3 {
        return Err(DbError::Validation("currency harus 3 huruf ISO".into()));
    }
    let totals =
        calculate_quotation_totals(&input.items).map_err(|e| DbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let next_ver: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM b2b_quotations WHERE quote_number = $1",
    )
    .bind(&qnum)
    .fetch_one(&mut *tx)
    .await?;

    let items_json =
        serde_json::to_value(&input.items).map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query(
        r#"
        INSERT INTO b2b_quotations (
            quote_number, version, customer_id, currency, valid_until,
            items_json, subtotal, discount_total, net_total, status, created_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'draft', $10)
        RETURNING id, quote_number, version, customer_id, currency, valid_until,
                  items_json, subtotal, discount_total, net_total, status, created_at
        "#,
    )
    .bind(&qnum)
    .bind(next_ver)
    .bind(input.customer_id)
    .bind(&currency)
    .bind(input.valid_until)
    .bind(items_json)
    .bind(totals.subtotal)
    .bind(totals.discount_total)
    .bind(totals.net_total)
    .bind(input.created_by)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;

    let items: Vec<QuotationLineItem> = serde_json::from_value(row.get("items_json"))
        .map_err(|e| DbError::Validation(e.to_string()))?;
    Ok(QuotationRecord {
        id: row.get("id"),
        quote_number: row.get("quote_number"),
        version: row.get("version"),
        customer_id: row.get("customer_id"),
        currency: row.get("currency"),
        valid_until: row.get("valid_until"),
        items,
        subtotal: row.get("subtotal"),
        discount_total: row.get("discount_total"),
        net_total: row.get("net_total"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
}

pub async fn generate_quotation_pdf_bytes(
    pool: &PgPool,
    quotation_id: Uuid,
) -> Result<Vec<u8>, DbError> {
    let row = sqlx::query(
        r#"
        SELECT q.quote_number, q.version, c.full_name AS customer_name,
               q.currency, q.valid_until, q.items_json
        FROM b2b_quotations q
        JOIN customers c ON c.id = q.customer_id
        WHERE q.id = $1
        "#,
    )
    .bind(quotation_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("quotation tidak ditemukan".into()))?;

    let items: Vec<QuotationLineItem> = serde_json::from_value(row.get("items_json"))
        .map_err(|e| DbError::Validation(e.to_string()))?;

    render_quotation_pdf(&QuotationPdfInput {
        quote_number: row.get("quote_number"),
        version: row.get("version"),
        customer_name: row.get("customer_name"),
        currency: row.get("currency"),
        valid_until: row.get("valid_until"),
        items,
    })
    .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn convert_quotation_to_contract(
    pool: &PgPool,
    quotation_id: Uuid,
    contract_number: &str,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> Result<ContractRecord, DbError> {
    let cnum = contract_number.trim().to_uppercase();
    if cnum.is_empty() || end_date < start_date {
        return Err(DbError::Validation(
            "contract_number atau rentang tanggal kontrak tidak valid".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let q = sqlx::query(
        "SELECT id, customer_id, currency, net_total, status FROM b2b_quotations WHERE id = $1 FOR UPDATE",
    )
    .bind(quotation_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("quotation tidak ditemukan".into()))?;

    let status: String = q.get("status");
    if status == "converted" {
        return Err(DbError::Conflict(
            "quotation sudah pernah dikonversi ke kontrak".into(),
        ));
    }

    sqlx::query("UPDATE b2b_quotations SET status = 'converted' WHERE id = $1")
        .bind(quotation_id)
        .execute(&mut *tx)
        .await?;

    let row = sqlx::query(
        r#"
        INSERT INTO b2b_contracts (contract_number, quotation_id, customer_id, currency, total_value, start_date, end_date, status)
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'active')
        RETURNING id, contract_number, quotation_id, customer_id, currency, total_value, start_date, end_date, status, created_at
        "#,
    )
    .bind(&cnum)
    .bind(quotation_id)
    .bind(q.get::<Uuid, _>("customer_id"))
    .bind(q.get::<String, _>("currency"))
    .bind(q.get::<Decimal, _>("net_total"))
    .bind(start_date)
    .bind(end_date)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("contract_number sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    tx.commit().await?;

    Ok(ContractRecord {
        id: row.get("id"),
        contract_number: row.get("contract_number"),
        quotation_id: row.get("quotation_id"),
        customer_id: row.get("customer_id"),
        currency: row.get("currency"),
        total_value: row.get("total_value"),
        start_date: row.get("start_date"),
        end_date: row.get("end_date"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
}

pub async fn create_sales_partner(
    pool: &PgPool,
    input: CreatePartnerInput,
) -> Result<PartnerRecord, DbError> {
    let code = input.code.trim().to_uppercase();
    let name = input.name.trim();
    let ptype = input.partner_type.trim().to_ascii_lowercase();
    if code.is_empty()
        || name.is_empty()
        || !matches!(ptype.as_str(), "reseller" | "sales_agent" | "affiliate")
    {
        return Err(DbError::Validation("data sales partner tidak valid".into()));
    }
    let _ = calculate_partner_commission(Decimal::from(100), input.commission_percent)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query(
        r#"
        INSERT INTO sales_partners (code, name, partner_type, commission_percent)
        VALUES ($1, $2, $3, $4)
        RETURNING id, code, name, partner_type, commission_percent, is_active, created_at
        "#,
    )
    .bind(code)
    .bind(name)
    .bind(ptype)
    .bind(input.commission_percent)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("kode partner sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(PartnerRecord {
        id: row.get("id"),
        code: row.get("code"),
        name: row.get("name"),
        partner_type: row.get("partner_type"),
        commission_percent: row.get("commission_percent"),
        is_active: row.get("is_active"),
        created_at: row.get("created_at"),
    })
}

pub async fn accrue_partner_commission(
    pool: &PgPool,
    partner_id: Uuid,
    contract_id: Option<Uuid>,
    invoice_id: Option<Uuid>,
    deal_amount: Decimal,
) -> Result<PartnerCommissionRecord, DbError> {
    let pct: Decimal = sqlx::query_scalar(
        "SELECT commission_percent FROM sales_partners WHERE id = $1 AND is_active = TRUE",
    )
    .bind(partner_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("partner aktif tidak ditemukan".into()))?;

    let comm = calculate_partner_commission(deal_amount, pct)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query(
        r#"
        INSERT INTO partner_commissions (partner_id, contract_id, invoice_id, deal_amount, commission_percent, commission_amount, status)
        VALUES ($1, $2, $3, $4, $5, $6, 'accrued')
        RETURNING id, partner_id, contract_id, invoice_id, deal_amount, commission_percent, commission_amount, status, created_at
        "#,
    )
    .bind(partner_id)
    .bind(contract_id)
    .bind(invoice_id)
    .bind(deal_amount)
    .bind(pct)
    .bind(comm)
    .fetch_one(pool)
    .await?;

    Ok(PartnerCommissionRecord {
        id: row.get("id"),
        partner_id: row.get("partner_id"),
        contract_id: row.get("contract_id"),
        invoice_id: row.get("invoice_id"),
        deal_amount: row.get("deal_amount"),
        commission_percent: row.get("commission_percent"),
        commission_amount: row.get("commission_amount"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
}

pub async fn compute_customer_churn_risk(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<ChurnRiskEvaluation, DbError> {
    let tickets_30d: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM tickets WHERE customer_id = $1 AND created_at >= NOW() - INTERVAL '30 days'",
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;

    let row = sqlx::query(
        r#"
        SELECT
            COUNT(*) FILTER (WHERE status IN ('overdue', 'issued', 'partially_paid') AND due_date < CURRENT_DATE)::bigint AS late_count,
            COALESCE(MAX(GREATEST((CURRENT_DATE - due_date)::int, 0)) FILTER (WHERE status IN ('overdue', 'issued', 'partially_paid') AND due_date < CURRENT_DATE), 0) AS max_overdue_days
        FROM invoices
        WHERE customer_id = $1
        "#,
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;

    let late_count: i64 = row.get("late_count");
    let max_overdue_days: i32 = row.get("max_overdue_days");

    evaluate_churn_risk(tickets_30d as i32, late_count as i32, max_overdue_days)
        .map_err(|e| DbError::Validation(e.to_string()))
}
