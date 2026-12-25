use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{
    billing::{BillingPeriod, InvoicePdfDocument, InvoicePdfLineItem},
    customer_portal::{
        build_portal_payment_instruction, ensure_same_customer, validate_portal_ticket_input,
        validate_self_service_upgrade, PortalPaymentChannel,
    },
    render_invoice_pdf, Currency, Money, SubscriptionStatus, TaxRate,
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum PortalDbError {
    #[error("akses ditolak: {0}")]
    Forbidden(String),
    #[error("data tidak ditemukan: {0}")]
    NotFound(String),
    #[error("input tidak valid: {0}")]
    Validation(String),
    #[error("konflik: {0}")]
    Conflict(String),
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalCustomerProfile {
    pub id: Uuid,
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalSubscriptionStatus {
    pub id: Uuid,
    pub subscription_code: String,
    pub status: String,
    pub connection_state: String,
    pub package_id: Uuid,
    pub package_code: String,
    pub package_name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub mrc_amount: Decimal,
    pub site_label: String,
    pub installation_address: String,
    pub odp_code: Option<String>,
    pub odp_port: Option<i32>,
    pub latest_rx_dbm: Option<Decimal>,
    pub optical_health: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalOverview {
    pub customer: PortalCustomerProfile,
    pub subscriptions: Vec<PortalSubscriptionStatus>,
    pub unpaid_invoice_count: i64,
    pub total_outstanding_amount: Decimal,
    pub open_ticket_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalInvoiceSummary {
    pub id: Uuid,
    pub invoice_number: String,
    pub subscription_id: Uuid,
    pub subscription_code: String,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub issue_date: NaiveDate,
    pub due_date: NaiveDate,
    pub currency: String,
    pub subtotal_amount: Decimal,
    pub discount_amount: Decimal,
    pub total_amount: Decimal,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalPaymentIntentRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub channel: String,
    pub payment_code: String,
    pub qris_payload: Option<String>,
    pub amount_due: Decimal,
    pub instructions: String,
    pub status: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalTicketSummary {
    pub id: Uuid,
    pub ticket_number: String,
    pub ticket_type: String,
    pub category: String,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub subscription_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalPublicComment {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub body: String,
    pub author_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalTicketDetail {
    pub ticket: PortalTicketSummary,
    pub comments: Vec<PortalPublicComment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalCreateTicketInput {
    pub category: String,
    pub subject: String,
    pub description: String,
    pub subscription_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalUpgradePackageOption {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub mrc_amount: Decimal,
    pub sla_tier: String,
    pub price_delta: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalUpgradeRequestRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub from_package_id: Option<Uuid>,
    pub to_package_id: Option<Uuid>,
    pub effective_mode: String,
    pub status: String,
    pub reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Resolves the strictly bound `customer_id` for an authenticated portal user.
pub async fn resolve_portal_customer_id(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Option<Uuid>, PortalDbError> {
    let row = sqlx::query!(
        r#"
        SELECT customer_id
        FROM users
        WHERE id = $1 AND is_active = TRUE
        "#,
        user_id,
    )
    .fetch_optional(pool)
    .await?;

    Ok(row.and_then(|r| r.customer_id))
}

/// Binds a user account to a customer record and ensures the `customer_portal` role is assigned.
pub async fn bind_user_to_customer_portal(
    pool: &PgPool,
    user_id: Uuid,
    customer_id: Uuid,
) -> Result<(), PortalDbError> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "UPDATE users SET customer_id = $2, updated_at = NOW() WHERE id = $1",
        user_id,
        customer_id,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        r#"
        INSERT INTO user_roles (user_id, role_id)
        SELECT $1, id FROM roles WHERE slug = 'customer_portal'
        ON CONFLICT DO NOTHING
        "#,
        user_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Fetches the authenticated customer's profile, subscriptions with connection status,
/// and summary counters.
pub async fn get_portal_overview(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<PortalOverview, PortalDbError> {
    let customer = sqlx::query_as!(
        PortalCustomerProfile,
        r#"
        SELECT id, customer_code, customer_type, full_name, company_name,
               phone, email, billing_address
        FROM customers
        WHERE id = $1
        "#,
        customer_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("akun pelanggan tidak ditemukan".to_string()))?;

    let sub_rows = sqlx::query!(
        r#"
        SELECT s.id,
               s.subscription_code,
               s.status,
               s.package_id,
               sp.code AS package_code,
               sp.name AS package_name,
               sp.download_mbps,
               sp.upload_mbps,
               sp.mrc_amount,
               csl.site_label,
               csl.installation_address,
               ob.code AS "odp_code?",
               soa.port_number AS "odp_port?",
               opt.rx_power_dbm AS "latest_rx_dbm?",
               opt.health AS "optical_health?"
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        JOIN customer_service_locations csl ON csl.id = s.service_location_id
        LEFT JOIN subscription_odp_assignments soa
            ON soa.subscription_id = s.id AND soa.released_at IS NULL
        LEFT JOIN odp_boxes ob ON ob.id = soa.odp_id
        LEFT JOIN LATERAL (
            SELECT rx_power_dbm, health
            FROM ont_optical_snapshots
            WHERE subscription_id = s.id
            ORDER BY sampled_at DESC
            LIMIT 1
        ) opt ON TRUE
        WHERE s.customer_id = $1
        ORDER BY s.created_at DESC
        "#,
        customer_id,
    )
    .fetch_all(pool)
    .await?;

    let subscriptions = sub_rows
        .into_iter()
        .map(|r| {
            let status = r.status;
            let optical_health = r.optical_health;
            let connection_state = match status.as_str() {
                "active" => match optical_health.as_deref() {
                    Some("los") => "offline_los".to_string(),
                    Some("critical") | Some("warning") => "degraded".to_string(),
                    _ => "online".to_string(),
                },
                "suspended" => "isolated".to_string(),
                "terminated" => "terminated".to_string(),
                _ => "provisioning".to_string(),
            };
            PortalSubscriptionStatus {
                id: r.id,
                subscription_code: r.subscription_code,
                status,
                connection_state,
                package_id: r.package_id,
                package_code: r.package_code,
                package_name: r.package_name,
                download_mbps: r.download_mbps,
                upload_mbps: r.upload_mbps,
                mrc_amount: r.mrc_amount,
                site_label: r.site_label,
                installation_address: r.installation_address,
                odp_code: r.odp_code,
                odp_port: r.odp_port,
                latest_rx_dbm: r.latest_rx_dbm,
                optical_health,
            }
        })
        .collect();

    let inv_agg = sqlx::query!(
        r#"
        SELECT COUNT(*) AS "unpaid_count!",
               COALESCE(SUM(total_amount), 0::numeric(18,4)) AS "total_outstanding!"
        FROM invoices
        WHERE customer_id = $1
          AND status IN ('issued', 'partially_paid', 'overdue')
        "#,
        customer_id,
    )
    .fetch_one(pool)
    .await?;

    let open_ticket_count: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*) AS "count!"
        FROM tickets
        WHERE customer_id = $1
          AND status NOT IN ('closed', 'cancelled')
        "#,
        customer_id,
    )
    .fetch_one(pool)
    .await?;

    Ok(PortalOverview {
        customer,
        subscriptions,
        unpaid_invoice_count: inv_agg.unpaid_count,
        total_outstanding_amount: inv_agg.total_outstanding,
        open_ticket_count,
    })
}

/// Lists invoices strictly belonging to `customer_id`.
pub async fn list_portal_invoices(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<PortalInvoiceSummary>, PortalDbError> {
    let rows = sqlx::query_as!(
        PortalInvoiceSummary,
        r#"
        SELECT i.id,
               i.invoice_number,
               i.subscription_id,
               s.subscription_code,
               i.period_start,
               i.period_end,
               i.issue_date,
               i.due_date,
               i.currency,
               i.subtotal_amount,
               i.discount_amount,
               i.total_amount,
               i.status,
               i.created_at
        FROM invoices i
        JOIN subscriptions s ON s.id = i.subscription_id
        WHERE i.customer_id = $1
        ORDER BY i.issue_date DESC, i.created_at DESC
        "#,
        customer_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows)
}

/// Renders an invoice PDF after enforcing strict anti-IDOR ownership (`invoice.customer_id == actor_customer_id`).
pub async fn get_portal_invoice_pdf(
    pool: &PgPool,
    actor_customer_id: Uuid,
    invoice_id: Uuid,
) -> Result<(String, Vec<u8>), PortalDbError> {
    let row = sqlx::query!(
        r#"
        SELECT i.id,
               i.invoice_number,
               i.customer_id,
               i.period_start,
               i.period_end,
               i.issue_date,
               i.due_date,
               i.subtotal_amount,
               i.discount_amount,
               i.total_amount,
               i.is_prorated,
               i.billable_days,
               c.full_name AS customer_name,
               c.customer_code,
               c.billing_address,
               b.code AS branch_code,
               b.name AS branch_name
        FROM invoices i
        JOIN customers c ON c.id = i.customer_id
        JOIN subscriptions s ON s.id = i.subscription_id
        JOIN customer_service_locations csl ON csl.id = s.service_location_id
        JOIN branches b ON b.id = csl.branch_id
        WHERE i.id = $1
        "#,
        invoice_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("invoice tidak ditemukan".to_string()))?;

    ensure_same_customer(actor_customer_id, row.customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let item_rows = sqlx::query!(
        r#"
        SELECT description, quantity, unit_amount, line_amount, is_prorated
        FROM invoice_items
        WHERE invoice_id = $1
        ORDER BY created_at ASC
        "#,
        invoice_id,
    )
    .fetch_all(pool)
    .await?;

    let mut items = Vec::with_capacity(item_rows.len());
    for item in item_rows {
        items.push(InvoicePdfLineItem {
            description: item.description,
            quantity: item.quantity,
            unit_amount: Money::new(item.unit_amount, Currency::IDR)
                .map_err(|e| PortalDbError::Validation(e.to_string()))?,
            line_amount: Money::new(item.line_amount, Currency::IDR)
                .map_err(|e| PortalDbError::Validation(e.to_string()))?,
            is_prorated: item.is_prorated,
        });
    }

    let invoice_number = row.invoice_number;
    let period_start = row.period_start;
    let period_end = row.period_end;
    let subtotal_dec = row.subtotal_amount;
    let discount_dec = row.discount_amount;
    let dpp_dec = (subtotal_dec - discount_dec).max(Decimal::ZERO);

    let pdf_doc = InvoicePdfDocument {
        invoice_number: invoice_number.clone(),
        branch_code: row.branch_code,
        branch_name: row.branch_name,
        customer_name: row.customer_name,
        customer_code: row.customer_code,
        billing_address: row.billing_address,
        period: BillingPeriod {
            start: period_start,
            end: period_end,
            cycle_days: (period_end - period_start).num_days().max(1) as u32 + 1,
        },
        issue_date: row.issue_date,
        due_date: row.due_date,
        is_prorated: row.is_prorated,
        billable_days: row.billable_days.max(0) as u32,
        subtotal_amount: Money::new(subtotal_dec, Currency::IDR)
            .map_err(|e| PortalDbError::Validation(e.to_string()))?,
        discount_amount: Money::new(discount_dec, Currency::IDR)
            .map_err(|e| PortalDbError::Validation(e.to_string()))?,
        dpp_amount: Money::new(dpp_dec, Currency::IDR)
            .map_err(|e| PortalDbError::Validation(e.to_string()))?,
        tax_rate: TaxRate::from_fraction(Decimal::new(11, 2))
            .map_err(|e| PortalDbError::Validation(e.to_string()))?,
        payment_instructions: vec![format!(
            "Bayar melalui Portal Pelanggan via VA/QRIS untuk {invoice_number}"
        )],
        items,
    };

    let bytes =
        render_invoice_pdf(&pdf_doc).map_err(|e| PortalDbError::Validation(e.to_string()))?;
    Ok((invoice_number, bytes))
}

/// Initiates a VA or QRIS payment session for an unpaid invoice owned by `actor_customer_id`.
pub async fn initiate_portal_payment(
    pool: &PgPool,
    actor_customer_id: Uuid,
    invoice_id: Uuid,
    channel_raw: &str,
    request_id: &str,
) -> Result<PortalPaymentIntentRecord, PortalDbError> {
    let channel = PortalPaymentChannel::parse(channel_raw)
        .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let row = sqlx::query!(
        r#"
        SELECT id, invoice_number, customer_id, total_amount, status
        FROM invoices
        WHERE id = $1
        "#,
        invoice_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("invoice tidak ditemukan".to_string()))?;

    ensure_same_customer(actor_customer_id, row.customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let status = row.status;
    if status == "paid" || status == "void" {
        return Err(PortalDbError::Conflict(format!(
            "invoice sudah berstatus {status} dan tidak dapat dibayar ulang"
        )));
    }

    let invoice_number = row.invoice_number;
    let total_amount = row.total_amount;

    let instruction =
        build_portal_payment_instruction(channel, &invoice_number, total_amount, "Telcore ISP")
            .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let expires_at = Utc::now() + Duration::hours(24);
    let intent_row = sqlx::query!(
        r#"
        INSERT INTO portal_payment_intents (
            customer_id, invoice_id, channel, payment_code, qris_payload,
            amount_due, instructions, status, expires_at, request_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending', $8, $9)
        RETURNING id, customer_id, invoice_id, channel, payment_code, qris_payload,
                  amount_due, instructions, status, expires_at, created_at
        "#,
        actor_customer_id,
        invoice_id,
        instruction.channel.as_str(),
        &instruction.payment_code,
        instruction.qris_payload.as_deref(),
        instruction.amount_due,
        &instruction.instructions,
        expires_at,
        request_id,
    )
    .fetch_one(pool)
    .await?;

    Ok(PortalPaymentIntentRecord {
        id: intent_row.id,
        customer_id: intent_row.customer_id,
        invoice_id: intent_row.invoice_id,
        invoice_number,
        channel: intent_row.channel,
        payment_code: intent_row.payment_code,
        qris_payload: intent_row.qris_payload,
        amount_due: intent_row.amount_due,
        instructions: intent_row.instructions,
        status: intent_row.status,
        expires_at: intent_row.expires_at,
        created_at: intent_row.created_at,
    })
}

/// Lists tickets strictly owned by `customer_id`.
pub async fn list_portal_tickets(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<PortalTicketSummary>, PortalDbError> {
    let rows = sqlx::query_as!(
        PortalTicketSummary,
        r#"
        SELECT id, ticket_number, ticket_type, category, subject, description,
               status, priority, subscription_id, created_at, updated_at
        FROM tickets
        WHERE customer_id = $1
        ORDER BY created_at DESC
        "#,
        customer_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows)
}

/// Returns a ticket detail and ONLY its public comments after anti-IDOR ownership verification.
pub async fn get_portal_ticket_detail(
    pool: &PgPool,
    actor_customer_id: Uuid,
    ticket_id: Uuid,
) -> Result<PortalTicketDetail, PortalDbError> {
    let row = sqlx::query!(
        r#"
        SELECT id, ticket_number, ticket_type, category, subject, description,
               status, priority, customer_id, subscription_id, created_at, updated_at
        FROM tickets
        WHERE id = $1
        "#,
        ticket_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("tiket tidak ditemukan".to_string()))?;

    match row.customer_id {
        Some(owner_id) => ensure_same_customer(actor_customer_id, owner_id)
            .map_err(|e| PortalDbError::Forbidden(e.to_string()))?,
        None => {
            return Err(PortalDbError::Forbidden(
                "tiket internal jaringan tidak dapat diakses melalui portal pelanggan".to_string(),
            ))
        }
    }

    let comments = sqlx::query_as!(
        PortalPublicComment,
        r#"
        SELECT tc.id, tc.ticket_id, tc.body, u.full_name AS "author_name?", tc.created_at
        FROM ticket_comments tc
        LEFT JOIN users u ON u.id = tc.author_id
        WHERE tc.ticket_id = $1
          AND tc.visibility = 'public'
        ORDER BY tc.created_at ASC
        "#,
        ticket_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(PortalTicketDetail {
        ticket: PortalTicketSummary {
            id: row.id,
            ticket_number: row.ticket_number,
            ticket_type: row.ticket_type,
            category: row.category,
            subject: row.subject,
            description: row.description,
            status: row.status,
            priority: row.priority,
            subscription_id: row.subscription_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        comments,
    })
}

/// Opens a new customer support/incident ticket after validating ownership of optional `subscription_id`.
pub async fn create_portal_ticket(
    pool: &PgPool,
    actor_customer_id: Uuid,
    actor_user_id: Uuid,
    input: PortalCreateTicketInput,
) -> Result<PortalTicketSummary, PortalDbError> {
    let validated =
        validate_portal_ticket_input(&input.category, &input.subject, &input.description)
            .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let branch_id: Option<Uuid> = if let Some(sub_id) = input.subscription_id {
        let sub_row = sqlx::query!(
            r#"
            SELECT s.customer_id, csl.branch_id
            FROM subscriptions s
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            WHERE s.id = $1
            "#,
            sub_id,
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

        ensure_same_customer(actor_customer_id, sub_row.customer_id)
            .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;
        Some(sub_row.branch_id)
    } else {
        sqlx::query_scalar!(
            "SELECT branch_id FROM customer_service_locations WHERE customer_id = $1 ORDER BY created_at ASC LIMIT 1",
            actor_customer_id,
        )
        .fetch_optional(pool)
        .await?
    };

    let ticket_type = if validated.category == "billing_question" || validated.category == "other" {
        "service_request"
    } else {
        "incident"
    };
    let (impact, urgency, priority) = if validated.category == "connectivity_down" {
        ("medium", "high", "p2")
    } else {
        ("low", "medium", "p3")
    };
    let ticket_number = format!(
        "TKT-PORTAL-{}",
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );

    let row = sqlx::query_as!(
        PortalTicketSummary,
        r#"
        INSERT INTO tickets (
            ticket_number, ticket_type, category, subject, description,
            status, impact, urgency, priority, branch_id, customer_id,
            subscription_id, calendar_mode, response_target_minutes,
            resolution_target_minutes, created_by
        )
        VALUES (
            $1, $2, $3, $4, $5,
            'new', $6, $7, $8, $9, $10,
            $11, '24x7', 30, 240, $12
        )
        RETURNING id, ticket_number, ticket_type, category, subject, description,
                  status, priority, subscription_id, created_at, updated_at
        "#,
        &ticket_number,
        ticket_type,
        &validated.category,
        &validated.subject,
        &validated.description,
        impact,
        urgency,
        priority,
        branch_id,
        actor_customer_id,
        input.subscription_id,
        actor_user_id,
    )
    .fetch_one(pool)
    .await?;

    Ok(row)
}

/// Adds a public reply to a customer's own ticket (anti-IDOR enforced).
pub async fn add_portal_ticket_reply(
    pool: &PgPool,
    actor_customer_id: Uuid,
    actor_user_id: Uuid,
    ticket_id: Uuid,
    body: &str,
) -> Result<PortalPublicComment, PortalDbError> {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.len() > 2000 {
        return Err(PortalDbError::Validation(
            "pesan balasan wajib diisi (maks 2000 karakter)".to_string(),
        ));
    }

    let owner: Option<Uuid> =
        sqlx::query_scalar!("SELECT customer_id FROM tickets WHERE id = $1", ticket_id,)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| PortalDbError::NotFound("tiket tidak ditemukan".to_string()))?;

    match owner {
        Some(owner_id) => ensure_same_customer(actor_customer_id, owner_id)
            .map_err(|e| PortalDbError::Forbidden(e.to_string()))?,
        None => {
            return Err(PortalDbError::Forbidden(
                "tiket bukan milik akun pelanggan ini".to_string(),
            ))
        }
    }

    let row = sqlx::query!(
        r#"
        INSERT INTO ticket_comments (ticket_id, visibility, body, author_id, customer_notified)
        VALUES ($1, 'public', $2, $3, FALSE)
        RETURNING id, ticket_id, body, created_at
        "#,
        ticket_id,
        trimmed,
        actor_user_id,
    )
    .fetch_one(pool)
    .await?;

    let author_name: Option<String> =
        sqlx::query_scalar!("SELECT full_name FROM users WHERE id = $1", actor_user_id,)
            .fetch_optional(pool)
            .await?;

    Ok(PortalPublicComment {
        id: row.id,
        ticket_id: row.ticket_id,
        body: row.body,
        author_name,
        created_at: row.created_at,
    })
}

/// Lists higher-tier active packages available for self-service upgrade on a customer's subscription.
pub async fn list_portal_upgrade_options(
    pool: &PgPool,
    actor_customer_id: Uuid,
    subscription_id: Uuid,
) -> Result<Vec<PortalUpgradePackageOption>, PortalDbError> {
    let sub_row = sqlx::query!(
        r#"
        SELECT s.customer_id, s.package_id, sp.mrc_amount
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        "#,
        subscription_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

    ensure_same_customer(actor_customer_id, sub_row.customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let current_package_id = sub_row.package_id;
    let current_mrc = sub_row.mrc_amount;

    let pkg_rows = sqlx::query!(
        r#"
        SELECT id, code, name, download_mbps, upload_mbps, mrc_amount, sla_tier
        FROM service_packages
        WHERE is_active = TRUE
          AND id <> $1
          AND mrc_amount > $2
        ORDER BY mrc_amount ASC
        "#,
        current_package_id,
        current_mrc,
    )
    .fetch_all(pool)
    .await?;

    Ok(pkg_rows
        .into_iter()
        .map(|r| {
            let mrc = r.mrc_amount;
            PortalUpgradePackageOption {
                id: r.id,
                code: r.code,
                name: r.name,
                download_mbps: r.download_mbps,
                upload_mbps: r.upload_mbps,
                mrc_amount: mrc,
                sla_tier: r.sla_tier,
                price_delta: mrc - current_mrc,
            }
        })
        .collect())
}

/// Submits a self-service package upgrade request for a customer's own active subscription.
#[allow(clippy::too_many_arguments)]
pub async fn submit_portal_upgrade_request(
    pool: &PgPool,
    actor_customer_id: Uuid,
    actor_user_id: Uuid,
    subscription_id: Uuid,
    target_package_id: Uuid,
    effective_mode: &str,
    reason: Option<&str>,
    request_id: &str,
) -> Result<PortalUpgradeRequestRecord, PortalDbError> {
    let mode = match effective_mode.trim().to_ascii_lowercase().as_str() {
        "immediate_prorata" => "immediate_prorata",
        "next_cycle" => "next_cycle",
        other => {
            return Err(PortalDbError::Validation(format!(
                "effective_mode tidak valid: {other}"
            )))
        }
    };

    let sub_row = sqlx::query!(
        r#"
        SELECT s.customer_id, s.status, s.package_id, sp.mrc_amount AS current_mrc
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        "#,
        subscription_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

    ensure_same_customer(actor_customer_id, sub_row.customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let sub_status = SubscriptionStatus::parse(&sub_row.status)
        .map_err(|e| PortalDbError::Validation(e.to_string()))?;
    let current_package_id = sub_row.package_id;
    let current_mrc = sub_row.current_mrc;

    let target_row = sqlx::query!(
        "SELECT id, mrc_amount, is_active FROM service_packages WHERE id = $1",
        target_package_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("paket tujuan tidak ditemukan".to_string()))?;

    if !target_row.is_active {
        return Err(PortalDbError::Validation(
            "paket tujuan tidak aktif".to_string(),
        ));
    }
    let target_mrc = target_row.mrc_amount;

    validate_self_service_upgrade(
        sub_status,
        current_package_id,
        target_package_id,
        current_mrc,
        target_mrc,
    )
    .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let row = sqlx::query_as!(
        PortalUpgradeRequestRecord,
        r#"
        INSERT INTO service_change_requests (
            subscription_id, change_type, effective_mode, from_package_id,
            to_package_id, prorata_delta_amount, status, reason, requested_by, request_id
        )
        VALUES ($1, 'upgrade', $2, $3, $4, $5, 'scheduled', $6, $7, $8)
        RETURNING id, subscription_id, from_package_id, to_package_id,
                  effective_mode, status, reason, created_at
        "#,
        subscription_id,
        mode,
        current_package_id,
        target_package_id,
        target_mrc - current_mrc,
        reason.map(str::trim).filter(|s| !s.is_empty()),
        actor_user_id,
        request_id,
    )
    .fetch_one(&mut *tx)
    .await?;

    let change_id = row.id;
    let payload = serde_json::json!({
        "service_change_request_id": change_id,
        "customer_id": actor_customer_id,
        "subscription_id": subscription_id,
        "from_package_id": current_package_id,
        "to_package_id": target_package_id,
        "effective_mode": mode,
        "source": "customer_self_service_portal",
    });

    sqlx::query!(
        r#"
        INSERT INTO outbox_events (
            aggregate_type, aggregate_id, event_type, subject,
            trace_id, payload, max_attempts
        )
        VALUES ($1, $2, $3, $4, $5, $6, 5)
        "#,
        "service_change_request",
        change_id.to_string(),
        "self_service_upgrade_requested",
        "telcore.platform.crm.self_service_upgrade_requested",
        request_id,
        payload,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(row)
}
