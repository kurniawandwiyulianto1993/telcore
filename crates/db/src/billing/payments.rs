use crate::platform::outbox::{NewOutboxEvent, OutboxRepo};
use crate::DbError;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{
    calculate_payment_settlement, generate_dynamic_va_number, generate_qris_payload,
    generate_static_va_number, validate_storage_key, Currency, Money, PaymentChannel,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoicePaymentChannelRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub channel: String,
    pub provider: String,
    pub bank_code: Option<String>,
    pub account_or_payload: String,
    pub expected_amount: Option<Decimal>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PaymentRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub channel: String,
    pub amount: Decimal,
    pub applied_amount: Decimal,
    pub overpayment_amount: Decimal,
    pub currency: String,
    pub status: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
    pub bank_name: Option<String>,
    pub proof_storage_key: Option<String>,
    pub verified_by: Option<Uuid>,
    pub verified_at: Option<DateTime<Utc>>,
    pub verification_notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDepositLedgerRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub entry_type: String,
    pub amount: Decimal,
    pub balance_after: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PaymentReconciliationResult {
    pub payment: PaymentRecord,
    pub invoice_status: String,
    pub invoice_paid_amount: Decimal,
    pub deposit_balance_after: Decimal,
    pub duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct CreatePaymentChannelInput {
    pub invoice_id: Uuid,
    pub channel: PaymentChannel,
    pub bank_code: Option<String>,
    pub provider: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct GatewayWebhookSettlementInput {
    pub invoice_id: Uuid,
    pub channel: PaymentChannel,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
    pub trace_id: String,
}

#[derive(Debug, Clone)]
pub struct CreateManualPaymentInput {
    pub invoice_id: Uuid,
    pub amount: Decimal,
    pub currency: String,
    pub bank_name: String,
    pub external_reference: Option<String>,
    pub proof_storage_key: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone)]
pub struct VerifyManualPaymentInput {
    pub payment_id: Uuid,
    pub approve: bool,
    pub verified_by: Uuid,
    pub notes: Option<String>,
    pub trace_id: String,
}

fn parse_currency(raw: &str) -> Result<Currency, DbError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "IDR" => Ok(Currency::IDR),
        "USD" => Ok(Currency::USD),
        other => Err(DbError::Validation(format!(
            "unsupported currency: {other}"
        ))),
    }
}

async fn current_deposit_balance_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    customer_id: Uuid,
) -> Result<Decimal, DbError> {
    let bal: Option<Decimal> = sqlx::query_scalar!(
        r#"
        SELECT balance_after
        FROM customer_deposit_ledger
        WHERE customer_id = $1
        ORDER BY created_at DESC, id DESC
        LIMIT 1
        "#,
        customer_id,
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(bal.unwrap_or_else(|| Decimal::new(0, 4)))
}

async fn apply_settlement_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    payment_id: Uuid,
    invoice_id: Uuid,
    amount: Decimal,
    currency_raw: &str,
    trace_id: &str,
) -> Result<(PaymentRecord, String, Decimal, Decimal), DbError> {
    let inv = sqlx::query!(
        r#"
        SELECT
            id,
            invoice_number,
            subscription_id,
            customer_id,
            currency,
            total_amount,
            paid_amount,
            status
        FROM invoices
        WHERE id = $1
        FOR UPDATE
        "#,
        invoice_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("invoice not found: {invoice_id}")))?;

    let inv_currency = parse_currency(&inv.currency)?;
    let pay_currency = parse_currency(currency_raw)?;
    let invoice_total = Money::new(inv.total_amount, inv_currency)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let already_paid = Money::new(inv.paid_amount, inv_currency)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let payment_money =
        Money::new(amount, pay_currency).map_err(|e| DbError::Validation(e.to_string()))?;

    let settlement = calculate_payment_settlement(invoice_total, already_paid, payment_money)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let applied = settlement.applied_to_invoice.amount();
    let overpayment = settlement.overpayment_to_deposit.amount();
    let new_paid = settlement.new_paid_total.amount();
    let new_status = settlement.new_invoice_status.as_str().to_string();

    let updated_payment = sqlx::query_as!(
        PaymentRecord,
        r#"
        UPDATE payments
        SET status = 'settled',
            applied_amount = $2,
            overpayment_amount = $3,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id,
            invoice_id,
            customer_id,
            channel,
            amount,
            applied_amount,
            overpayment_amount,
            currency,
            status,
            idempotency_key,
            external_reference,
            bank_name,
            proof_storage_key,
            verified_by,
            verified_at,
            verification_notes,
            created_at,
            updated_at
        "#,
        payment_id,
        applied,
        overpayment,
    )
    .fetch_one(&mut **tx)
    .await?;

    sqlx::query!(
        r#"
        UPDATE invoices
        SET paid_amount = $2,
            status = $3,
            updated_at = NOW()
        WHERE id = $1
        "#,
        invoice_id,
        new_paid,
        new_status,
    )
    .execute(&mut **tx)
    .await?;

    // Lock customer row to serialize deposit ledger reads/writes
    let _locked: Uuid = sqlx::query_scalar!(
        r#"SELECT id FROM customers WHERE id = $1 FOR UPDATE"#,
        inv.customer_id
    )
    .fetch_one(&mut **tx)
    .await?;

    let mut deposit_balance = current_deposit_balance_in_tx(tx, inv.customer_id).await?;
    if overpayment > Decimal::ZERO {
        deposit_balance += overpayment;
        let ledger_idem = format!("dep-credit:{payment_id}");
        sqlx::query!(
            r#"
            INSERT INTO customer_deposit_ledger (
                customer_id,
                invoice_id,
                payment_id,
                entry_type,
                amount,
                balance_after,
                currency,
                idempotency_key,
                notes
            )
            VALUES ($1, $2, $3, 'credit_overpayment', $4, $5, $6, $7, $8)
            "#,
            inv.customer_id,
            invoice_id,
            payment_id,
            overpayment,
            deposit_balance,
            inv.currency,
            ledger_idem,
            format!("Overpayment credit from invoice {}", inv.invoice_number),
        )
        .execute(&mut **tx)
        .await?;
    }

    // Emit `invoice.paid` event atomically into outbox when transitioning to `paid`
    if inv.status != "paid" && new_status == "paid" {
        OutboxRepo::enqueue_in_tx(
            tx,
            NewOutboxEvent {
                aggregate_type: "invoice".to_string(),
                aggregate_id: invoice_id.to_string(),
                event_type: "invoice.paid".to_string(),
                subject: "telcore.billing.invoice.paid".to_string(),
                trace_id: trace_id.to_string(),
                payload: json!({
                    "invoice_id": invoice_id,
                    "invoice_number": inv.invoice_number,
                    "customer_id": inv.customer_id,
                    "payment_id": payment_id,
                    "paid_amount": new_paid.to_string(),
                    "currency": inv.currency,
                }),
                max_attempts: 5,
            },
        )
        .await?;

        crate::billing::dunning::auto_resume_subscription_in_tx(
            tx,
            inv.subscription_id,
            trace_id,
            &format!(
                "Auto-resume after payment settled for invoice {}",
                inv.invoice_number
            ),
        )
        .await?;
    }

    Ok((updated_payment, new_status, new_paid, deposit_balance))
}

pub struct PaymentRepo;

impl PaymentRepo {
    pub async fn upsert_payment_channel(
        pool: &PgPool,
        input: CreatePaymentChannelInput,
    ) -> Result<InvoicePaymentChannelRecord, DbError> {
        let inv = sqlx::query!(
            r#"
            SELECT
                i.id,
                i.invoice_number,
                i.customer_id,
                i.currency,
                i.total_amount,
                i.paid_amount,
                c.customer_code
            FROM invoices i
            INNER JOIN customers c ON c.id = i.customer_id
            WHERE i.id = $1
            "#,
            input.invoice_id,
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Validation(format!("invoice not found: {}", input.invoice_id)))?;

        let remaining = (inv.total_amount - inv.paid_amount).max(Decimal::ZERO);
        let currency = parse_currency(&inv.currency)?;
        let bank = input
            .bank_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("BCA");

        let (account_or_payload, expected_amount, bank_code) = match input.channel {
            PaymentChannel::VaStatic => {
                let va = generate_static_va_number(bank, &inv.customer_code)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                (va, None, Some(bank.to_ascii_uppercase()))
            }
            PaymentChannel::VaDynamic => {
                let va = generate_dynamic_va_number(bank, &inv.invoice_number)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                (va, Some(remaining), Some(bank.to_ascii_uppercase()))
            }
            PaymentChannel::Qris => {
                let amt = Money::new(remaining, currency)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                let payload = generate_qris_payload("TELCORE ISP", &inv.invoice_number, amt)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                (payload, Some(remaining), None)
            }
            other => {
                return Err(DbError::Validation(format!(
                    "channel {} is not a gateway payment channel",
                    other.as_str()
                )));
            }
        };

        let row = sqlx::query_as!(
            InvoicePaymentChannelRecord,
            r#"
            INSERT INTO invoice_payment_channels (
                invoice_id,
                customer_id,
                channel,
                provider,
                bank_code,
                account_or_payload,
                expected_amount,
                expires_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (invoice_id, channel)
            DO UPDATE SET
                provider = EXCLUDED.provider,
                bank_code = EXCLUDED.bank_code,
                account_or_payload = EXCLUDED.account_or_payload,
                expected_amount = EXCLUDED.expected_amount,
                expires_at = EXCLUDED.expires_at
            RETURNING
                id,
                invoice_id,
                customer_id,
                channel,
                provider,
                bank_code,
                account_or_payload,
                expected_amount,
                expires_at,
                created_at
            "#,
            inv.id,
            inv.customer_id,
            input.channel.as_str(),
            input.provider.trim(),
            bank_code,
            account_or_payload,
            expected_amount,
            input.expires_at,
        )
        .fetch_one(pool)
        .await?;

        Ok(row)
    }

    pub async fn settle_gateway_payment(
        pool: &PgPool,
        input: GatewayWebhookSettlementInput,
    ) -> Result<PaymentReconciliationResult, DbError> {
        let idem = input.idempotency_key.trim();
        if idem.is_empty() {
            return Err(DbError::Validation(
                "idempotency_key is required".to_string(),
            ));
        }

        let mut tx = pool.begin().await?;

        // Idempotency check: if already recorded, return existing state with zero double mutation
        if let Some(existing) = sqlx::query_as!(
            PaymentRecord,
            r#"
            SELECT
                id,
                invoice_id,
                customer_id,
                channel,
                amount,
                applied_amount,
                overpayment_amount,
                currency,
                status,
                idempotency_key,
                external_reference,
                bank_name,
                proof_storage_key,
                verified_by,
                verified_at,
                verification_notes,
                created_at,
                updated_at
            FROM payments
            WHERE idempotency_key = $1
            "#,
            idem,
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            let inv = sqlx::query!(
                r#"SELECT status, paid_amount FROM invoices WHERE id = $1"#,
                existing.invoice_id
            )
            .fetch_one(&mut *tx)
            .await?;
            let bal = current_deposit_balance_in_tx(&mut tx, existing.customer_id).await?;
            tx.commit().await?;
            return Ok(PaymentReconciliationResult {
                payment: existing,
                invoice_status: inv.status,
                invoice_paid_amount: inv.paid_amount,
                deposit_balance_after: bal,
                duplicate: true,
            });
        }

        let customer_id: Uuid = sqlx::query_scalar!(
            r#"SELECT customer_id FROM invoices WHERE id = $1"#,
            input.invoice_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::Validation(format!("invoice not found: {}", input.invoice_id)))?;

        let inserted_id: Option<Uuid> = sqlx::query_scalar!(
            r#"
            INSERT INTO payments (
                invoice_id,
                customer_id,
                channel,
                amount,
                currency,
                status,
                idempotency_key,
                external_reference
            )
            VALUES ($1, $2, $3, $4, $5, 'settled', $6, $7)
            ON CONFLICT (idempotency_key) DO NOTHING
            RETURNING id
            "#,
            input.invoice_id,
            customer_id,
            input.channel.as_str(),
            input.amount,
            input.currency.trim().to_ascii_uppercase(),
            idem,
            input.external_reference,
        )
        .fetch_optional(&mut *tx)
        .await?;

        let Some(payment_id) = inserted_id else {
            // Concurrent race hit unique idempotency_key -> return duplicate safely
            let existing = sqlx::query_as!(
                PaymentRecord,
                r#"
                SELECT
                    id,
                    invoice_id,
                    customer_id,
                    channel,
                    amount,
                    applied_amount,
                    overpayment_amount,
                    currency,
                    status,
                    idempotency_key,
                    external_reference,
                    bank_name,
                    proof_storage_key,
                    verified_by,
                    verified_at,
                    verification_notes,
                    created_at,
                    updated_at
                FROM payments
                WHERE idempotency_key = $1
                "#,
                idem,
            )
            .fetch_one(&mut *tx)
            .await?;
            let inv = sqlx::query!(
                r#"SELECT status, paid_amount FROM invoices WHERE id = $1"#,
                existing.invoice_id
            )
            .fetch_one(&mut *tx)
            .await?;
            let bal = current_deposit_balance_in_tx(&mut tx, existing.customer_id).await?;
            tx.commit().await?;
            return Ok(PaymentReconciliationResult {
                payment: existing,
                invoice_status: inv.status,
                invoice_paid_amount: inv.paid_amount,
                deposit_balance_after: bal,
                duplicate: true,
            });
        };

        let (payment, invoice_status, invoice_paid_amount, deposit_balance_after) =
            apply_settlement_in_tx(
                &mut tx,
                payment_id,
                input.invoice_id,
                input.amount,
                &input.currency,
                &input.trace_id,
            )
            .await?;

        tx.commit().await?;

        Ok(PaymentReconciliationResult {
            payment,
            invoice_status,
            invoice_paid_amount,
            deposit_balance_after,
            duplicate: false,
        })
    }

    pub async fn create_manual_payment(
        pool: &PgPool,
        input: CreateManualPaymentInput,
    ) -> Result<PaymentRecord, DbError> {
        let proof_key = validate_storage_key(&input.proof_storage_key)
            .map_err(|e| DbError::Validation(e.to_string()))?;
        if input.amount <= Decimal::ZERO {
            return Err(DbError::Validation(
                "manual payment amount must be positive".to_string(),
            ));
        }
        let bank_name = input.bank_name.trim();
        if bank_name.is_empty() {
            return Err(DbError::Validation("bank_name is required".to_string()));
        }
        let idem = input.idempotency_key.trim();
        if idem.is_empty() {
            return Err(DbError::Validation(
                "idempotency_key is required".to_string(),
            ));
        }

        let customer_id: Uuid = sqlx::query_scalar!(
            r#"SELECT customer_id FROM invoices WHERE id = $1"#,
            input.invoice_id
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Validation(format!("invoice not found: {}", input.invoice_id)))?;

        let row = sqlx::query_as!(
            PaymentRecord,
            r#"
            INSERT INTO payments (
                invoice_id,
                customer_id,
                channel,
                amount,
                currency,
                status,
                idempotency_key,
                external_reference,
                bank_name,
                proof_storage_key
            )
            VALUES ($1, $2, 'manual_bank_transfer', $3, $4, 'pending_verification', $5, $6, $7, $8)
            RETURNING
                id,
                invoice_id,
                customer_id,
                channel,
                amount,
                applied_amount,
                overpayment_amount,
                currency,
                status,
                idempotency_key,
                external_reference,
                bank_name,
                proof_storage_key,
                verified_by,
                verified_at,
                verification_notes,
                created_at,
                updated_at
            "#,
            input.invoice_id,
            customer_id,
            input.amount,
            input.currency.trim().to_ascii_uppercase(),
            idem,
            input.external_reference,
            bank_name,
            proof_key,
        )
        .fetch_one(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23505") => {
                DbError::Conflict(format!("duplicate manual payment idempotency_key: {idem}"))
            }
            _ => DbError::Sqlx(e),
        })?;

        Ok(row)
    }

    pub async fn verify_manual_payment(
        pool: &PgPool,
        input: VerifyManualPaymentInput,
    ) -> Result<PaymentReconciliationResult, DbError> {
        let mut tx = pool.begin().await?;

        let existing = sqlx::query_as!(
            PaymentRecord,
            r#"
            SELECT
                id,
                invoice_id,
                customer_id,
                channel,
                amount,
                applied_amount,
                overpayment_amount,
                currency,
                status,
                idempotency_key,
                external_reference,
                bank_name,
                proof_storage_key,
                verified_by,
                verified_at,
                verification_notes,
                created_at,
                updated_at
            FROM payments
            WHERE id = $1
            FOR UPDATE
            "#,
            input.payment_id,
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::Validation(format!("payment not found: {}", input.payment_id)))?;

        if existing.status != "pending_verification" {
            return Err(DbError::Conflict(format!(
                "payment {} already finalized with status {}",
                existing.id, existing.status
            )));
        }

        if !input.approve {
            let rejected = sqlx::query_as!(
                PaymentRecord,
                r#"
                UPDATE payments
                SET status = 'rejected',
                    verified_by = $2,
                    verified_at = NOW(),
                    verification_notes = $3,
                    updated_at = NOW()
                WHERE id = $1
                RETURNING
                    id,
                    invoice_id,
                    customer_id,
                    channel,
                    amount,
                    applied_amount,
                    overpayment_amount,
                    currency,
                    status,
                    idempotency_key,
                    external_reference,
                    bank_name,
                    proof_storage_key,
                    verified_by,
                    verified_at,
                    verification_notes,
                    created_at,
                    updated_at
                "#,
                existing.id,
                input.verified_by,
                input.notes,
            )
            .fetch_one(&mut *tx)
            .await?;

            let inv = sqlx::query!(
                r#"SELECT status, paid_amount FROM invoices WHERE id = $1"#,
                existing.invoice_id
            )
            .fetch_one(&mut *tx)
            .await?;
            let bal = current_deposit_balance_in_tx(&mut tx, existing.customer_id).await?;
            tx.commit().await?;

            return Ok(PaymentReconciliationResult {
                payment: rejected,
                invoice_status: inv.status,
                invoice_paid_amount: inv.paid_amount,
                deposit_balance_after: bal,
                duplicate: false,
            });
        }

        sqlx::query!(
            r#"
            UPDATE payments
            SET verified_by = $2,
                verified_at = NOW(),
                verification_notes = $3,
                updated_at = NOW()
            WHERE id = $1
            "#,
            existing.id,
            input.verified_by,
            input.notes,
        )
        .execute(&mut *tx)
        .await?;

        let (payment, invoice_status, invoice_paid_amount, deposit_balance_after) =
            apply_settlement_in_tx(
                &mut tx,
                existing.id,
                existing.invoice_id,
                existing.amount,
                &existing.currency,
                &input.trace_id,
            )
            .await?;

        tx.commit().await?;

        Ok(PaymentReconciliationResult {
            payment,
            invoice_status,
            invoice_paid_amount,
            deposit_balance_after,
            duplicate: false,
        })
    }

    pub async fn get_customer_deposit_balance(
        pool: &PgPool,
        customer_id: Uuid,
    ) -> Result<Decimal, DbError> {
        let bal: Option<Decimal> = sqlx::query_scalar!(
            r#"
            SELECT balance_after
            FROM customer_deposit_ledger
            WHERE customer_id = $1
            ORDER BY created_at DESC, id DESC
            LIMIT 1
            "#,
            customer_id,
        )
        .fetch_optional(pool)
        .await?;
        let mut out = bal.unwrap_or_else(|| Decimal::new(0, 4));
        out.rescale(4);
        Ok(out)
    }

    pub async fn list_customer_deposit_ledger(
        pool: &PgPool,
        customer_id: Uuid,
    ) -> Result<Vec<CustomerDepositLedgerRecord>, DbError> {
        let rows = sqlx::query_as!(
            CustomerDepositLedgerRecord,
            r#"
            SELECT
                id,
                customer_id,
                invoice_id,
                payment_id,
                entry_type,
                amount,
                balance_after,
                currency,
                idempotency_key,
                notes,
                created_at
            FROM customer_deposit_ledger
            WHERE customer_id = $1
            ORDER BY created_at ASC, id ASC
            "#,
            customer_id,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }
}
