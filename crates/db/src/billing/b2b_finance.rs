use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    apply_time_bounded_promo, convert_multi_currency_invoice, match_bank_transactions_to_invoices,
    parse_bank_statement_csv, parse_bank_statement_mt940, split_bill_across_cost_centers,
    MultiCurrencyConversion, OpenInvoiceCandidate, PromoApplication, PromoRule,
    SplitAllocationResult, SplitAllocationSpec,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertFxRateInput {
    pub currency: String,
    pub effective_date: NaiveDate,
    pub transaction_rate: Decimal,
    pub tax_rate: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxRateRecord {
    pub id: Uuid,
    pub currency: String,
    pub effective_date: NaiveDate,
    pub transaction_rate: Decimal,
    pub tax_rate: Decimal,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBillingGroupInput {
    pub code: String,
    pub customer_id: Uuid,
    pub mode: String,
    pub name: String,
    pub members: Vec<BillingGroupMemberInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingGroupMemberInput {
    pub subscription_id: Option<Uuid>,
    pub cost_center_code: String,
    pub share_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingGroupRecord {
    pub id: Uuid,
    pub code: String,
    pub customer_id: Uuid,
    pub mode: String,
    pub name: String,
    pub members: Vec<BillingGroupMemberInput>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePromoCampaignInput {
    pub code: String,
    pub name: String,
    pub discount_percent: Option<Decimal>,
    pub discount_amount: Option<Decimal>,
    pub duration_months: i32,
    pub min_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromoCampaignRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub discount_percent: Option<Decimal>,
    pub discount_amount: Option<Decimal>,
    pub duration_months: i32,
    pub min_amount: Decimal,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionPromoCycleOutcome {
    pub subscription_promo_id: Uuid,
    pub promo_code: String,
    pub billing_month_index: i32,
    pub status: String,
    pub application: PromoApplication,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAutodebitMandateInput {
    pub customer_id: Uuid,
    pub provider: String,
    pub account_masked: String,
    pub max_debit_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutodebitMandateRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub provider: String,
    pub account_masked: String,
    pub max_debit_amount: Decimal,
    pub status: String,
    pub authorized_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BankStatementLineRecord {
    pub id: Uuid,
    pub import_id: Uuid,
    pub value_date: NaiveDate,
    pub amount: Decimal,
    pub is_credit: bool,
    pub reference: String,
    pub description: String,
    pub suggested_invoice_id: Option<Uuid>,
    pub match_confidence: Option<String>,
    pub match_reason: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BankStatementImportOutcome {
    pub import_id: Uuid,
    pub bank_name: String,
    pub format: String,
    pub total_lines: i32,
    pub matched_lines: i32,
    pub lines: Vec<BankStatementLineRecord>,
}

pub async fn upsert_fx_rate(
    pool: &PgPool,
    input: UpsertFxRateInput,
) -> Result<FxRateRecord, DbError> {
    let cur = input.currency.trim().to_uppercase();
    if cur.len() != 3 || input.transaction_rate <= Decimal::ZERO || input.tax_rate <= Decimal::ZERO
    {
        return Err(DbError::Validation("parameter kurs FX tidak valid".into()));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO fx_rates (currency, effective_date, transaction_rate, tax_rate)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (currency, effective_date)
        DO UPDATE SET transaction_rate = EXCLUDED.transaction_rate, tax_rate = EXCLUDED.tax_rate
        RETURNING id, currency, effective_date, transaction_rate, tax_rate, created_at
        "#,
    )
    .bind(&cur)
    .bind(input.effective_date)
    .bind(input.transaction_rate)
    .bind(input.tax_rate)
    .fetch_one(pool)
    .await?;

    Ok(FxRateRecord {
        id: row.get("id"),
        currency: row.get("currency"),
        effective_date: row.get("effective_date"),
        transaction_rate: row.get("transaction_rate"),
        tax_rate: row.get("tax_rate"),
        created_at: row.get("created_at"),
    })
}

pub async fn convert_amount_with_latest_fx(
    pool: &PgPool,
    currency: &str,
    foreign_amount: Decimal,
    ppn_rate: Decimal,
) -> Result<MultiCurrencyConversion, DbError> {
    let cur = currency.trim().to_uppercase();
    let row = sqlx::query(
        r#"
        SELECT transaction_rate, tax_rate
        FROM fx_rates
        WHERE currency = $1
        ORDER BY effective_date DESC
        LIMIT 1
        "#,
    )
    .bind(&cur)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation(format!("kurs FX untuk {cur} belum tersedia")))?;

    convert_multi_currency_invoice(
        &cur,
        foreign_amount,
        row.get("transaction_rate"),
        row.get("tax_rate"),
        ppn_rate,
    )
    .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn create_billing_group(
    pool: &PgPool,
    input: CreateBillingGroupInput,
) -> Result<BillingGroupRecord, DbError> {
    let code = input.code.trim().to_uppercase();
    let mode = input.mode.trim().to_ascii_lowercase();
    if code.is_empty()
        || input.name.trim().is_empty()
        || !matches!(mode.as_str(), "consolidated" | "split")
        || input.members.is_empty()
    {
        return Err(DbError::Validation(
            "parameter billing group tidak valid".into(),
        ));
    }
    if mode == "split" {
        let specs: Vec<SplitAllocationSpec> = input
            .members
            .iter()
            .map(|m| SplitAllocationSpec {
                cost_center_code: m.cost_center_code.clone(),
                share_percent: m.share_percent,
            })
            .collect();
        let _ = split_bill_across_cost_centers(Decimal::from(100), &specs)
            .map_err(|e| DbError::Validation(e.to_string()))?;
    }

    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        r#"
        INSERT INTO billing_groups (code, customer_id, mode, name)
        VALUES ($1, $2, $3, $4)
        RETURNING id, code, customer_id, mode, name, created_at
        "#,
    )
    .bind(&code)
    .bind(input.customer_id)
    .bind(&mode)
    .bind(input.name.trim())
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("kode billing group sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    let group_id: Uuid = row.get("id");
    for m in &input.members {
        sqlx::query(
            r#"
            INSERT INTO billing_group_members (billing_group_id, subscription_id, cost_center_code, share_percent)
            VALUES ($1, $2, $3, $4)
            "#,
        )
        .bind(group_id)
        .bind(m.subscription_id)
        .bind(m.cost_center_code.trim().to_uppercase())
        .bind(m.share_percent)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    Ok(BillingGroupRecord {
        id: group_id,
        code: row.get("code"),
        customer_id: row.get("customer_id"),
        mode: row.get("mode"),
        name: row.get("name"),
        members: input.members,
        created_at: row.get("created_at"),
    })
}

pub async fn calculate_billing_group_split(
    pool: &PgPool,
    billing_group_id: Uuid,
    total_amount: Decimal,
) -> Result<Vec<SplitAllocationResult>, DbError> {
    let rows = sqlx::query(
        "SELECT cost_center_code, share_percent FROM billing_group_members WHERE billing_group_id = $1 ORDER BY created_at ASC",
    )
    .bind(billing_group_id)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Err(DbError::Validation("billing group tidak ditemukan".into()));
    }
    let specs: Vec<SplitAllocationSpec> = rows
        .into_iter()
        .map(|r| SplitAllocationSpec {
            cost_center_code: r.get("cost_center_code"),
            share_percent: r.get("share_percent"),
        })
        .collect();
    split_bill_across_cost_centers(total_amount, &specs)
        .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn create_promo_campaign(
    pool: &PgPool,
    input: CreatePromoCampaignInput,
) -> Result<PromoCampaignRecord, DbError> {
    let code = input.code.trim().to_uppercase();
    if code.is_empty() || input.name.trim().is_empty() || input.duration_months <= 0 {
        return Err(DbError::Validation(
            "parameter promo campaign tidak valid".into(),
        ));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO promo_campaigns (code, name, discount_percent, discount_amount, duration_months, min_amount)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, code, name, discount_percent, discount_amount, duration_months, min_amount, is_active, created_at
        "#,
    )
    .bind(code)
    .bind(input.name.trim())
    .bind(input.discount_percent)
    .bind(input.discount_amount)
    .bind(input.duration_months)
    .bind(input.min_amount)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("kode promo sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(PromoCampaignRecord {
        id: row.get("id"),
        code: row.get("code"),
        name: row.get("name"),
        discount_percent: row.get("discount_percent"),
        discount_amount: row.get("discount_amount"),
        duration_months: row.get("duration_months"),
        min_amount: row.get("min_amount"),
        is_active: row.get("is_active"),
        created_at: row.get("created_at"),
    })
}

pub async fn assign_promo_to_subscription(
    pool: &PgPool,
    subscription_id: Uuid,
    promo_code: &str,
) -> Result<Uuid, DbError> {
    let promo_id: Uuid =
        sqlx::query_scalar("SELECT id FROM promo_campaigns WHERE code = $1 AND is_active = TRUE")
            .bind(promo_code.trim().to_uppercase())
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| DbError::Validation("promo aktif tidak ditemukan".into()))?;

    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO subscription_promos (subscription_id, promo_id, months_applied, status)
        VALUES ($1, $2, 0, 'active')
        RETURNING id
        "#,
    )
    .bind(subscription_id)
    .bind(promo_id)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("promo sudah terpasang pada langganan ini".into())
        }
        _ => DbError::Sqlx(e),
    })?;
    Ok(id)
}

pub async fn apply_subscription_promo_for_cycle(
    pool: &PgPool,
    subscription_promo_id: Uuid,
    base_amount: Decimal,
) -> Result<SubscriptionPromoCycleOutcome, DbError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        r#"
        SELECT sp.id, sp.months_applied, sp.status,
               p.code, p.discount_percent, p.discount_amount, p.duration_months, p.min_amount
        FROM subscription_promos sp
        JOIN promo_campaigns p ON p.id = sp.promo_id
        WHERE sp.id = $1
        FOR UPDATE
        "#,
    )
    .bind(subscription_promo_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("subscription promo tidak ditemukan".into()))?;

    let months_applied: i32 = row.get("months_applied");
    let next_month_index = months_applied + 1;
    let rule = PromoRule {
        code: row.get("code"),
        discount_percent: row.get("discount_percent"),
        discount_amount: row.get("discount_amount"),
        duration_months: row.get("duration_months"),
        min_amount: row.get("min_amount"),
    };

    let application = apply_time_bounded_promo(base_amount, &rule, next_month_index)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let new_status = if application.expired {
        sqlx::query(
            "UPDATE subscription_promos SET status = 'expired', expired_at = COALESCE(expired_at, NOW()) WHERE id = $1",
        )
        .bind(subscription_promo_id)
        .execute(&mut *tx)
        .await?;
        "expired".to_string()
    } else {
        sqlx::query("UPDATE subscription_promos SET months_applied = $2 WHERE id = $1")
            .bind(subscription_promo_id)
            .bind(next_month_index)
            .execute(&mut *tx)
            .await?;
        "active".to_string()
    };

    tx.commit().await?;

    Ok(SubscriptionPromoCycleOutcome {
        subscription_promo_id,
        promo_code: rule.code,
        billing_month_index: next_month_index,
        status: new_status,
        application,
    })
}

pub async fn create_autodebit_mandate(
    pool: &PgPool,
    input: CreateAutodebitMandateInput,
) -> Result<AutodebitMandateRecord, DbError> {
    if input.provider.trim().is_empty()
        || input.account_masked.trim().is_empty()
        || input.max_debit_amount <= Decimal::ZERO
    {
        return Err(DbError::Validation(
            "parameter mandat auto-debit tidak valid".into(),
        ));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO autodebit_mandates (customer_id, provider, account_masked, max_debit_amount, status)
        VALUES ($1, $2, $3, $4, 'active')
        RETURNING id, customer_id, provider, account_masked, max_debit_amount, status, authorized_at
        "#,
    )
    .bind(input.customer_id)
    .bind(input.provider.trim())
    .bind(input.account_masked.trim())
    .bind(input.max_debit_amount)
    .fetch_one(pool)
    .await?;

    Ok(AutodebitMandateRecord {
        id: row.get("id"),
        customer_id: row.get("customer_id"),
        provider: row.get("provider"),
        account_masked: row.get("account_masked"),
        max_debit_amount: row.get("max_debit_amount"),
        status: row.get("status"),
        authorized_at: row.get("authorized_at"),
    })
}

pub async fn import_bank_statement_and_match(
    pool: &PgPool,
    bank_name: &str,
    format: &str,
    filename: &str,
    raw_content: &str,
    imported_by: Option<Uuid>,
) -> Result<BankStatementImportOutcome, DbError> {
    let fmt = format.trim().to_ascii_lowercase();
    let parsed = match fmt.as_str() {
        "csv" => parse_bank_statement_csv(raw_content),
        "mt940" => parse_bank_statement_mt940(raw_content),
        _ => {
            return Err(DbError::Validation(
                "format mutasi bank harus 'csv' atau 'mt940'".into(),
            ))
        }
    }
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let inv_rows = sqlx::query(
        r#"
        SELECT i.id, i.invoice_number, (i.total_amount - i.paid_amount) AS outstanding_amount, c.full_name AS customer_name
        FROM invoices i
        JOIN customers c ON c.id = i.customer_id
        WHERE i.status IN ('issued', 'partially_paid', 'overdue')
        "#,
    )
    .fetch_all(pool)
    .await?;

    let candidates: Vec<OpenInvoiceCandidate> = inv_rows
        .into_iter()
        .map(|r| OpenInvoiceCandidate {
            invoice_id: r.get("id"),
            invoice_number: r.get("invoice_number"),
            outstanding_amount: r.get("outstanding_amount"),
            customer_name: r.get("customer_name"),
        })
        .collect();

    let suggestions = match_bank_transactions_to_invoices(&parsed, &candidates);

    let mut tx = pool.begin().await?;
    let import_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO bank_statement_imports (bank_name, format, filename, total_lines, matched_lines, imported_by)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(bank_name.trim())
    .bind(&fmt)
    .bind(filename.trim())
    .bind(parsed.len() as i32)
    .bind(suggestions.len() as i32)
    .bind(imported_by)
    .fetch_one(&mut *tx)
    .await?;

    let mut lines = Vec::with_capacity(parsed.len());
    for (idx, item) in parsed.iter().enumerate() {
        let matched = suggestions.iter().find(|s| s.transaction_index == idx);
        let status = if matched.is_some() {
            "suggested"
        } else {
            "unmatched"
        };
        let row = sqlx::query(
            r#"
            INSERT INTO bank_statement_lines (
                import_id, value_date, amount, is_credit, reference, description,
                suggested_invoice_id, match_confidence, match_reason, status
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            RETURNING id, import_id, value_date, amount, is_credit, reference, description,
                      suggested_invoice_id, match_confidence, match_reason, status
            "#,
        )
        .bind(import_id)
        .bind(item.value_date)
        .bind(item.amount)
        .bind(item.is_credit)
        .bind(&item.reference)
        .bind(&item.description)
        .bind(matched.map(|m| m.invoice_id))
        .bind(matched.map(|m| m.confidence.as_str()))
        .bind(matched.map(|m| m.matched_reason.as_str()))
        .bind(status)
        .fetch_one(&mut *tx)
        .await?;

        lines.push(BankStatementLineRecord {
            id: row.get("id"),
            import_id: row.get("import_id"),
            value_date: row.get("value_date"),
            amount: row.get("amount"),
            is_credit: row.get("is_credit"),
            reference: row.get("reference"),
            description: row.get("description"),
            suggested_invoice_id: row.get("suggested_invoice_id"),
            match_confidence: row.get("match_confidence"),
            match_reason: row.get("match_reason"),
            status: row.get("status"),
        });
    }

    tx.commit().await?;

    Ok(BankStatementImportOutcome {
        import_id,
        bank_name: bank_name.trim().to_string(),
        format: fmt,
        total_lines: parsed.len() as i32,
        matched_lines: suggestions.len() as i32,
        lines,
    })
}

pub async fn confirm_bank_statement_match(
    pool: &PgPool,
    line_id: Uuid,
    confirmed_by: Option<Uuid>,
) -> Result<BankStatementLineRecord, DbError> {
    let row = sqlx::query(
        r#"
        UPDATE bank_statement_lines
        SET status = 'confirmed', confirmed_by = $2, confirmed_at = NOW()
        WHERE id = $1 AND suggested_invoice_id IS NOT NULL
        RETURNING id, import_id, value_date, amount, is_credit, reference, description,
                  suggested_invoice_id, match_confidence, match_reason, status
        "#,
    )
    .bind(line_id)
    .bind(confirmed_by)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        DbError::Validation("baris mutasi bank dengan saran invoice tidak ditemukan".into())
    })?;

    Ok(BankStatementLineRecord {
        id: row.get("id"),
        import_id: row.get("import_id"),
        value_date: row.get("value_date"),
        amount: row.get("amount"),
        is_credit: row.get("is_credit"),
        reference: row.get("reference"),
        description: row.get("description"),
        suggested_invoice_id: row.get("suggested_invoice_id"),
        match_confidence: row.get("match_confidence"),
        match_reason: row.get("match_reason"),
        status: row.get("status"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crm::b2b_crm::*;
    use crate::test_fixtures::{
        seed_active_subscription, seed_branch, seed_customer_with_type, seed_package,
        seed_service_location,
    };
    use std::str::FromStr;
    use telcore_core::QuotationLineItem;

    #[sqlx::test(migrations = "./migrations")]
    async fn b2b_crm_multi_currency_promo_auto_expiry_and_bank_reconciliation_e2e(pool: PgPool) {
        let branch_id = seed_branch(&pool, "B2B-HQ", "Cabang B2B").await;
        let cust_id =
            seed_customer_with_type(&pool, "CUST-B2B-29", "PT Mega Logistik", "corporate").await;
        let loc_id = seed_service_location(&pool, cust_id, branch_id, "HQ").await;
        let pkg_id = seed_package(&pool, "PKG-B2B-29", "Dedicated 100", "5000000.0000").await;
        let sub_id = seed_active_subscription(&pool, "SUB-B2B-29", cust_id, loc_id, pkg_id).await;

        // 1. Versioned quotation -> PDF -> 1-click convert to contract
        let q1 = create_quotation_version(
            &pool,
            CreateQuotationInput {
                quote_number: "QT-202612-29".into(),
                customer_id: cust_id,
                currency: "USD".into(),
                valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
                items: vec![QuotationLineItem {
                    description: "Dedicated Fiber 100Mbps".into(),
                    quantity: 1,
                    unit_price: Decimal::from(1000),
                    discount_percent: Decimal::ZERO,
                }],
                created_by: None,
            },
        )
        .await
        .expect("q1");
        assert_eq!(q1.version, 1);

        let q2 = create_quotation_version(
            &pool,
            CreateQuotationInput {
                quote_number: "QT-202612-29".into(),
                customer_id: cust_id,
                currency: "USD".into(),
                valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
                items: vec![QuotationLineItem {
                    description: "Dedicated Fiber 100Mbps".into(),
                    quantity: 1,
                    unit_price: Decimal::from(1000),
                    discount_percent: Decimal::from(10),
                }],
                created_by: None,
            },
        )
        .await
        .expect("q2");
        assert_eq!(q2.version, 2);
        assert_eq!(q2.net_total, Decimal::from(900));

        let pdf = generate_quotation_pdf_bytes(&pool, q2.id)
            .await
            .expect("pdf");
        assert!(pdf.starts_with(b"%PDF-1.4"));

        let contract = convert_quotation_to_contract(
            &pool,
            q2.id,
            "CTR-202612-29",
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            NaiveDate::from_ymd_opt(2027, 11, 30).unwrap(),
        )
        .await
        .expect("contract");
        assert_eq!(contract.total_value, Decimal::from(900));

        // 2. Partner & automatic commission
        let partner = create_sales_partner(
            &pool,
            CreatePartnerInput {
                code: "MITRA-01".into(),
                name: "PT Mitra Nusantara".into(),
                partner_type: "reseller".into(),
                commission_percent: Decimal::from(5),
            },
        )
        .await
        .expect("partner");
        let comm = accrue_partner_commission(
            &pool,
            partner.id,
            Some(contract.id),
            None,
            Decimal::from(10_000_000),
        )
        .await
        .expect("comm");
        assert_eq!(comm.commission_amount, Decimal::from(500_000));

        // 3. Multi-currency FX & Split billing
        upsert_fx_rate(
            &pool,
            UpsertFxRateInput {
                currency: "USD".into(),
                effective_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
                transaction_rate: Decimal::from(16_000),
                tax_rate: Decimal::from(15_800),
            },
        )
        .await
        .expect("fx");
        let conv = convert_amount_with_latest_fx(
            &pool,
            "USD",
            Decimal::from(900),
            Decimal::from_str("0.11").unwrap(),
        )
        .await
        .expect("conv");
        assert_eq!(conv.idr_transaction_amount, Decimal::from(14_400_000));

        let bg = create_billing_group(
            &pool,
            CreateBillingGroupInput {
                code: "BG-CORP-29".into(),
                customer_id: cust_id,
                mode: "split".into(),
                name: "Split HQ & Branch".into(),
                members: vec![
                    BillingGroupMemberInput {
                        subscription_id: Some(sub_id),
                        cost_center_code: "CC-HQ".into(),
                        share_percent: Decimal::from(70),
                    },
                    BillingGroupMemberInput {
                        subscription_id: Some(sub_id),
                        cost_center_code: "CC-SUB".into(),
                        share_percent: Decimal::from(30),
                    },
                ],
            },
        )
        .await
        .expect("bg");
        let splits = calculate_billing_group_split(&pool, bg.id, Decimal::from(1_000_000))
            .await
            .expect("splits");
        assert_eq!(splits[0].allocated_amount, Decimal::from(700_000));
        assert_eq!(splits[1].allocated_amount, Decimal::from(300_000));

        // 4. Promo 50% for 3 months -> auto-expires at month 4 without manual intervention
        create_promo_campaign(
            &pool,
            CreatePromoCampaignInput {
                code: "PROMO50X3".into(),
                name: "Diskon 50% 3 Bulan".into(),
                discount_percent: Some(Decimal::from(50)),
                discount_amount: None,
                duration_months: 3,
                min_amount: Decimal::ZERO,
            },
        )
        .await
        .expect("promo");
        let sp_id = assign_promo_to_subscription(&pool, sub_id, "PROMO50X3")
            .await
            .expect("assign");
        for m in 1..=3 {
            let out = apply_subscription_promo_for_cycle(&pool, sp_id, Decimal::from(500_000))
                .await
                .expect("cycle");
            assert_eq!(out.billing_month_index, m);
            assert!(out.application.applied);
            assert_eq!(out.application.discount_amount, Decimal::from(250_000));
            assert_eq!(out.status, "active");
        }
        let m4 = apply_subscription_promo_for_cycle(&pool, sp_id, Decimal::from(500_000))
            .await
            .expect("m4");
        assert!(!m4.application.applied && m4.application.expired);
        assert_eq!(m4.application.discount_amount, Decimal::ZERO);
        assert_eq!(m4.status, "expired");

        // 5. Auto-debit mandate + Bank Statement MT940 match against open invoice + Finance confirm
        let mandate = create_autodebit_mandate(
            &pool,
            CreateAutodebitMandateInput {
                customer_id: cust_id,
                provider: "BCA_AUTODEBIT".into(),
                account_masked: "****8899".into(),
                max_debit_amount: Decimal::from(20_000_000),
            },
        )
        .await
        .expect("mandate");
        assert_eq!(mandate.status, "active");

        let inv_id: Uuid = sqlx::query_scalar(
            "INSERT INTO invoices (invoice_number, subscription_id, customer_id, idempotency_key,
             billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency,
             subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
             VALUES ('INV-B2B-202612-001', $1, $2, 'idem-b2b-29', 'postpaid', 'calendar_first',
             '2026-11-01', '2026-11-30', '2026-11-01', '2026-11-15', 'IDR', 500000, 0, 555000, 30, 30, 'overdue')
             RETURNING id",
        )
        .bind(sub_id)
        .bind(cust_id)
        .fetch_one(&pool)
        .await
        .expect("inv");

        let churn = compute_customer_churn_risk(&pool, cust_id)
            .await
            .expect("churn");
        assert!(churn.late_payments_count >= 1);

        let mt940 = ":20:STMT29\n:61:2612201220C555000,00NTRFINV-B2B-202612-001\n:86:TRSF PT MEGA LOGISTIK\n";
        let imported =
            import_bank_statement_and_match(&pool, "BCA", "mt940", "bca_dec.sta", mt940, None)
                .await
                .expect("import");
        assert_eq!(imported.matched_lines, 1);
        assert_eq!(imported.lines[0].suggested_invoice_id, Some(inv_id));

        let confirmed = confirm_bank_statement_match(&pool, imported.lines[0].id, None)
            .await
            .expect("confirm");
        assert_eq!(confirmed.status, "confirmed");
    }
}
