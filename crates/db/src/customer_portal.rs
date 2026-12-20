use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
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
    let row = sqlx::query(
        r#"
        SELECT customer_id
        FROM users
        WHERE id = $1 AND is_active = TRUE
        "#,
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;

    Ok(row.and_then(|r| r.get::<Option<Uuid>, _>("customer_id")))
}

/// Binds a user account to a customer record and ensures the `customer_portal` role is assigned.
pub async fn bind_user_to_customer_portal(
    pool: &PgPool,
    user_id: Uuid,
    customer_id: Uuid,
) -> Result<(), PortalDbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE users SET customer_id = $2, updated_at = NOW() WHERE id = $1")
        .bind(user_id)
        .bind(customer_id)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        r#"
        INSERT INTO user_roles (user_id, role_id)
        SELECT $1, id FROM roles WHERE slug = 'customer_portal'
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(user_id)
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
    let cust_row = sqlx::query(
        r#"
        SELECT id, customer_code, customer_type, full_name, company_name,
               phone, email, billing_address
        FROM customers
        WHERE id = $1
        "#,
    )
    .bind(customer_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("akun pelanggan tidak ditemukan".to_string()))?;

    let customer = PortalCustomerProfile {
        id: cust_row.get("id"),
        customer_code: cust_row.get("customer_code"),
        customer_type: cust_row.get("customer_type"),
        full_name: cust_row.get("full_name"),
        company_name: cust_row.get("company_name"),
        phone: cust_row.get("phone"),
        email: cust_row.get("email"),
        billing_address: cust_row.get("billing_address"),
    };

    let sub_rows = sqlx::query(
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
               ob.code AS odp_code,
               soa.port_number AS odp_port,
               opt.rx_power_dbm AS latest_rx_dbm,
               opt.health AS optical_health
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
    )
    .bind(customer_id)
    .fetch_all(pool)
    .await?;

    let subscriptions = sub_rows
        .into_iter()
        .map(|r| {
            let status: String = r.get("status");
            let optical_health: Option<String> = r.get("optical_health");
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
                id: r.get("id"),
                subscription_code: r.get("subscription_code"),
                status,
                connection_state,
                package_id: r.get("package_id"),
                package_code: r.get("package_code"),
                package_name: r.get("package_name"),
                download_mbps: r.get("download_mbps"),
                upload_mbps: r.get("upload_mbps"),
                mrc_amount: r.get("mrc_amount"),
                site_label: r.get("site_label"),
                installation_address: r.get("installation_address"),
                odp_code: r.get("odp_code"),
                odp_port: r.get("odp_port"),
                latest_rx_dbm: r.get("latest_rx_dbm"),
                optical_health,
            }
        })
        .collect();

    let inv_agg = sqlx::query(
        r#"
        SELECT COUNT(*) AS unpaid_count,
               COALESCE(SUM(total_amount), 0::numeric(18,4)) AS total_outstanding
        FROM invoices
        WHERE customer_id = $1
          AND status IN ('issued', 'partially_paid', 'overdue')
        "#,
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;

    let open_ticket_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM tickets
        WHERE customer_id = $1
          AND status NOT IN ('closed', 'cancelled')
        "#,
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;

    Ok(PortalOverview {
        customer,
        subscriptions,
        unpaid_invoice_count: inv_agg.get("unpaid_count"),
        total_outstanding_amount: inv_agg.get("total_outstanding"),
        open_ticket_count,
    })
}

/// Lists invoices strictly belonging to `customer_id`.
pub async fn list_portal_invoices(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<PortalInvoiceSummary>, PortalDbError> {
    let rows = sqlx::query(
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
    )
    .bind(customer_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| PortalInvoiceSummary {
            id: r.get("id"),
            invoice_number: r.get("invoice_number"),
            subscription_id: r.get("subscription_id"),
            subscription_code: r.get("subscription_code"),
            period_start: r.get("period_start"),
            period_end: r.get("period_end"),
            issue_date: r.get("issue_date"),
            due_date: r.get("due_date"),
            currency: r.get("currency"),
            subtotal_amount: r.get("subtotal_amount"),
            discount_amount: r.get("discount_amount"),
            total_amount: r.get("total_amount"),
            status: r.get("status"),
            created_at: r.get("created_at"),
        })
        .collect())
}

/// Renders an invoice PDF after enforcing strict anti-IDOR ownership (`invoice.customer_id == actor_customer_id`).
pub async fn get_portal_invoice_pdf(
    pool: &PgPool,
    actor_customer_id: Uuid,
    invoice_id: Uuid,
) -> Result<(String, Vec<u8>), PortalDbError> {
    let row = sqlx::query(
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
    )
    .bind(invoice_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("invoice tidak ditemukan".to_string()))?;

    let owner_customer_id: Uuid = row.get("customer_id");
    ensure_same_customer(actor_customer_id, owner_customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let item_rows = sqlx::query(
        r#"
        SELECT description, quantity, unit_amount, line_amount, is_prorated
        FROM invoice_items
        WHERE invoice_id = $1
        ORDER BY created_at ASC
        "#,
    )
    .bind(invoice_id)
    .fetch_all(pool)
    .await?;

    let mut items = Vec::with_capacity(item_rows.len());
    for item in item_rows {
        let unit_dec: Decimal = item.get("unit_amount");
        let line_dec: Decimal = item.get("line_amount");
        items.push(InvoicePdfLineItem {
            description: item.get("description"),
            quantity: item.get("quantity"),
            unit_amount: Money::new(unit_dec, Currency::IDR)
                .map_err(|e| PortalDbError::Validation(e.to_string()))?,
            line_amount: Money::new(line_dec, Currency::IDR)
                .map_err(|e| PortalDbError::Validation(e.to_string()))?,
            is_prorated: item.get("is_prorated"),
        });
    }

    let invoice_number: String = row.get("invoice_number");
    let period_start: NaiveDate = row.get("period_start");
    let period_end: NaiveDate = row.get("period_end");
    let subtotal_dec: Decimal = row.get("subtotal_amount");
    let discount_dec: Decimal = row.get("discount_amount");
    let dpp_dec = (subtotal_dec - discount_dec).max(Decimal::ZERO);

    let pdf_doc = InvoicePdfDocument {
        invoice_number: invoice_number.clone(),
        branch_code: row.get("branch_code"),
        branch_name: row.get("branch_name"),
        customer_name: row.get("customer_name"),
        customer_code: row.get("customer_code"),
        billing_address: row.get("billing_address"),
        period: BillingPeriod {
            start: period_start,
            end: period_end,
            cycle_days: (period_end - period_start).num_days().max(1) as u32 + 1,
        },
        issue_date: row.get("issue_date"),
        due_date: row.get("due_date"),
        is_prorated: row.get("is_prorated"),
        billable_days: row.get::<i32, _>("billable_days").max(0) as u32,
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

    let row = sqlx::query(
        r#"
        SELECT id, invoice_number, customer_id, total_amount, status
        FROM invoices
        WHERE id = $1
        "#,
    )
    .bind(invoice_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("invoice tidak ditemukan".to_string()))?;

    let owner_customer_id: Uuid = row.get("customer_id");
    ensure_same_customer(actor_customer_id, owner_customer_id)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let status: String = row.get("status");
    if status == "paid" || status == "void" {
        return Err(PortalDbError::Conflict(format!(
            "invoice sudah berstatus {status} dan tidak dapat dibayar ulang"
        )));
    }

    let invoice_number: String = row.get("invoice_number");
    let total_amount: Decimal = row.get("total_amount");

    let instruction =
        build_portal_payment_instruction(channel, &invoice_number, total_amount, "Telcore ISP")
            .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let expires_at = Utc::now() + Duration::hours(24);
    let intent_row = sqlx::query(
        r#"
        INSERT INTO portal_payment_intents (
            customer_id, invoice_id, channel, payment_code, qris_payload,
            amount_due, instructions, status, expires_at, request_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending', $8, $9)
        RETURNING id, customer_id, invoice_id, channel, payment_code, qris_payload,
                  amount_due, instructions, status, expires_at, created_at
        "#,
    )
    .bind(actor_customer_id)
    .bind(invoice_id)
    .bind(instruction.channel.as_str())
    .bind(&instruction.payment_code)
    .bind(&instruction.qris_payload)
    .bind(instruction.amount_due)
    .bind(&instruction.instructions)
    .bind(expires_at)
    .bind(request_id)
    .fetch_one(pool)
    .await?;

    Ok(PortalPaymentIntentRecord {
        id: intent_row.get("id"),
        customer_id: intent_row.get("customer_id"),
        invoice_id: intent_row.get("invoice_id"),
        invoice_number,
        channel: intent_row.get("channel"),
        payment_code: intent_row.get("payment_code"),
        qris_payload: intent_row.get("qris_payload"),
        amount_due: intent_row.get("amount_due"),
        instructions: intent_row.get("instructions"),
        status: intent_row.get("status"),
        expires_at: intent_row.get("expires_at"),
        created_at: intent_row.get("created_at"),
    })
}

/// Lists tickets strictly owned by `customer_id`.
pub async fn list_portal_tickets(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<PortalTicketSummary>, PortalDbError> {
    let rows = sqlx::query(
        r#"
        SELECT id, ticket_number, ticket_type, category, subject, description,
               status, priority, subscription_id, created_at, updated_at
        FROM tickets
        WHERE customer_id = $1
        ORDER BY created_at DESC
        "#,
    )
    .bind(customer_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| PortalTicketSummary {
            id: r.get("id"),
            ticket_number: r.get("ticket_number"),
            ticket_type: r.get("ticket_type"),
            category: r.get("category"),
            subject: r.get("subject"),
            description: r.get("description"),
            status: r.get("status"),
            priority: r.get("priority"),
            subscription_id: r.get("subscription_id"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
        .collect())
}

/// Returns a ticket detail and ONLY its public comments after anti-IDOR ownership verification.
pub async fn get_portal_ticket_detail(
    pool: &PgPool,
    actor_customer_id: Uuid,
    ticket_id: Uuid,
) -> Result<PortalTicketDetail, PortalDbError> {
    let row = sqlx::query(
        r#"
        SELECT id, ticket_number, ticket_type, category, subject, description,
               status, priority, customer_id, subscription_id, created_at, updated_at
        FROM tickets
        WHERE id = $1
        "#,
    )
    .bind(ticket_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("tiket tidak ditemukan".to_string()))?;

    let owner_customer_id: Option<Uuid> = row.get("customer_id");
    match owner_customer_id {
        Some(owner_id) => ensure_same_customer(actor_customer_id, owner_id)
            .map_err(|e| PortalDbError::Forbidden(e.to_string()))?,
        None => {
            return Err(PortalDbError::Forbidden(
                "tiket internal jaringan tidak dapat diakses melalui portal pelanggan".to_string(),
            ))
        }
    }

    let comment_rows = sqlx::query(
        r#"
        SELECT tc.id, tc.ticket_id, tc.body, u.full_name AS author_name, tc.created_at
        FROM ticket_comments tc
        LEFT JOIN users u ON u.id = tc.author_id
        WHERE tc.ticket_id = $1
          AND tc.visibility = 'public'
        ORDER BY tc.created_at ASC
        "#,
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await?;

    let comments = comment_rows
        .into_iter()
        .map(|c| PortalPublicComment {
            id: c.get("id"),
            ticket_id: c.get("ticket_id"),
            body: c.get("body"),
            author_name: c.get("author_name"),
            created_at: c.get("created_at"),
        })
        .collect();

    Ok(PortalTicketDetail {
        ticket: PortalTicketSummary {
            id: row.get("id"),
            ticket_number: row.get("ticket_number"),
            ticket_type: row.get("ticket_type"),
            category: row.get("category"),
            subject: row.get("subject"),
            description: row.get("description"),
            status: row.get("status"),
            priority: row.get("priority"),
            subscription_id: row.get("subscription_id"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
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
        let sub_row = sqlx::query(
            r#"
            SELECT s.customer_id, csl.branch_id
            FROM subscriptions s
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            WHERE s.id = $1
            "#,
        )
        .bind(sub_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

        let sub_owner: Uuid = sub_row.get("customer_id");
        ensure_same_customer(actor_customer_id, sub_owner)
            .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;
        Some(sub_row.get("branch_id"))
    } else {
        sqlx::query_scalar(
            "SELECT branch_id FROM customer_service_locations WHERE customer_id = $1 ORDER BY created_at ASC LIMIT 1",
        )
        .bind(actor_customer_id)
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

    let row = sqlx::query(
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
    )
    .bind(&ticket_number)
    .bind(ticket_type)
    .bind(&validated.category)
    .bind(&validated.subject)
    .bind(&validated.description)
    .bind(impact)
    .bind(urgency)
    .bind(priority)
    .bind(branch_id)
    .bind(actor_customer_id)
    .bind(input.subscription_id)
    .bind(actor_user_id)
    .fetch_one(pool)
    .await?;

    Ok(PortalTicketSummary {
        id: row.get("id"),
        ticket_number: row.get("ticket_number"),
        ticket_type: row.get("ticket_type"),
        category: row.get("category"),
        subject: row.get("subject"),
        description: row.get("description"),
        status: row.get("status"),
        priority: row.get("priority"),
        subscription_id: row.get("subscription_id"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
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

    let owner: Option<Uuid> = sqlx::query_scalar("SELECT customer_id FROM tickets WHERE id = $1")
        .bind(ticket_id)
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

    let row = sqlx::query(
        r#"
        INSERT INTO ticket_comments (ticket_id, visibility, body, author_id, customer_notified)
        VALUES ($1, 'public', $2, $3, FALSE)
        RETURNING id, ticket_id, body, created_at
        "#,
    )
    .bind(ticket_id)
    .bind(trimmed)
    .bind(actor_user_id)
    .fetch_one(pool)
    .await?;

    let author_name: Option<String> =
        sqlx::query_scalar("SELECT full_name FROM users WHERE id = $1")
            .bind(actor_user_id)
            .fetch_optional(pool)
            .await?;

    Ok(PortalPublicComment {
        id: row.get("id"),
        ticket_id: row.get("ticket_id"),
        body: row.get("body"),
        author_name,
        created_at: row.get("created_at"),
    })
}

/// Lists higher-tier active packages available for self-service upgrade on a customer's subscription.
pub async fn list_portal_upgrade_options(
    pool: &PgPool,
    actor_customer_id: Uuid,
    subscription_id: Uuid,
) -> Result<Vec<PortalUpgradePackageOption>, PortalDbError> {
    let sub_row = sqlx::query(
        r#"
        SELECT s.customer_id, s.package_id, sp.mrc_amount
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        "#,
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

    let sub_owner: Uuid = sub_row.get("customer_id");
    ensure_same_customer(actor_customer_id, sub_owner)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let current_package_id: Uuid = sub_row.get("package_id");
    let current_mrc: Decimal = sub_row.get("mrc_amount");

    let pkg_rows = sqlx::query(
        r#"
        SELECT id, code, name, download_mbps, upload_mbps, mrc_amount, sla_tier
        FROM service_packages
        WHERE is_active = TRUE
          AND id <> $1
          AND mrc_amount > $2
        ORDER BY mrc_amount ASC
        "#,
    )
    .bind(current_package_id)
    .bind(current_mrc)
    .fetch_all(pool)
    .await?;

    Ok(pkg_rows
        .into_iter()
        .map(|r| {
            let mrc: Decimal = r.get("mrc_amount");
            PortalUpgradePackageOption {
                id: r.get("id"),
                code: r.get("code"),
                name: r.get("name"),
                download_mbps: r.get("download_mbps"),
                upload_mbps: r.get("upload_mbps"),
                mrc_amount: mrc,
                sla_tier: r.get("sla_tier"),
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

    let sub_row = sqlx::query(
        r#"
        SELECT s.customer_id, s.status, s.package_id, sp.mrc_amount AS current_mrc
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        "#,
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| PortalDbError::NotFound("layanan tidak ditemukan".to_string()))?;

    let sub_owner: Uuid = sub_row.get("customer_id");
    ensure_same_customer(actor_customer_id, sub_owner)
        .map_err(|e| PortalDbError::Forbidden(e.to_string()))?;

    let status_str: String = sub_row.get("status");
    let sub_status = SubscriptionStatus::parse(&status_str)
        .map_err(|e| PortalDbError::Validation(e.to_string()))?;
    let current_package_id: Uuid = sub_row.get("package_id");
    let current_mrc: Decimal = sub_row.get("current_mrc");

    let target_row =
        sqlx::query("SELECT id, mrc_amount, is_active FROM service_packages WHERE id = $1")
            .bind(target_package_id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| PortalDbError::NotFound("paket tujuan tidak ditemukan".to_string()))?;

    let is_active: bool = target_row.get("is_active");
    if !is_active {
        return Err(PortalDbError::Validation(
            "paket tujuan tidak aktif".to_string(),
        ));
    }
    let target_mrc: Decimal = target_row.get("mrc_amount");

    validate_self_service_upgrade(
        sub_status,
        current_package_id,
        target_package_id,
        current_mrc,
        target_mrc,
    )
    .map_err(|e| PortalDbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        r#"
        INSERT INTO service_change_requests (
            subscription_id, change_type, effective_mode, from_package_id,
            to_package_id, prorata_delta_amount, status, reason, requested_by, request_id
        )
        VALUES ($1, 'upgrade', $2, $3, $4, $5, 'scheduled', $6, $7, $8)
        RETURNING id, subscription_id, from_package_id, to_package_id,
                  effective_mode, status, reason, created_at
        "#,
    )
    .bind(subscription_id)
    .bind(mode)
    .bind(current_package_id)
    .bind(target_package_id)
    .bind(target_mrc - current_mrc)
    .bind(reason.map(str::trim).filter(|s| !s.is_empty()))
    .bind(actor_user_id)
    .bind(request_id)
    .fetch_one(&mut *tx)
    .await?;

    let change_id: Uuid = row.get("id");
    let payload = serde_json::json!({
        "service_change_request_id": change_id,
        "customer_id": actor_customer_id,
        "subscription_id": subscription_id,
        "from_package_id": current_package_id,
        "to_package_id": target_package_id,
        "effective_mode": mode,
        "source": "customer_self_service_portal",
    });

    sqlx::query(
        r#"
        INSERT INTO outbox_events (
            aggregate_type, aggregate_id, event_type, subject,
            trace_id, payload, max_attempts
        )
        VALUES ($1, $2, $3, $4, $5, $6, 5)
        "#,
    )
    .bind("service_change_request")
    .bind(change_id.to_string())
    .bind("self_service_upgrade_requested")
    .bind("telcore.platform.crm.self_service_upgrade_requested")
    .bind(request_id)
    .bind(payload)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(PortalUpgradeRequestRecord {
        id: change_id,
        subscription_id: row.get("subscription_id"),
        from_package_id: row.get("from_package_id"),
        to_package_id: row.get("to_package_id"),
        effective_mode: row.get("effective_mode"),
        status: row.get("status"),
        reason: row.get("reason"),
        created_at: row.get("created_at"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seed_customer_fixture(
        pool: &PgPool,
        suffix: &str,
        branch_id: Uuid,
        package_id: Uuid,
    ) -> (Uuid, Uuid, Uuid, Uuid, Uuid) {
        let user_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO users (username, email, password_hash, full_name, is_active, all_branches)
            VALUES ($1, $2, 'hash', $3, TRUE, FALSE)
            RETURNING id
            "#,
        )
        .bind(format!("portal_{suffix}"))
        .bind(format!("portal_{suffix}@example.com"))
        .bind(format!("Customer {suffix}"))
        .fetch_one(pool)
        .await
        .expect("insert user");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, phone, email, billing_address)
            VALUES ($1, 'residential', $2, $3, $4, 'Jl. Merdeka 1')
            RETURNING id
            "#,
        )
        .bind(format!("CUST-{suffix}"))
        .bind(format!("Customer {suffix}"))
        .bind(format!("0812000{suffix}"))
        .bind(format!("cust_{suffix}@example.com"))
        .fetch_one(pool)
        .await
        .expect("insert customer");

        bind_user_to_customer_portal(pool, user_id, customer_id)
            .await
            .expect("bind portal user");

        let loc_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Rumah Utama', 'Jl. Merdeka 1')
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(branch_id)
        .fetch_one(pool)
        .await
        .expect("insert location");

        let sub_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
            VALUES ($1, $2, $3, $4, 'active')
            RETURNING id
            "#,
        )
        .bind(format!("SUB-{suffix}"))
        .bind(customer_id)
        .bind(loc_id)
        .bind(package_id)
        .fetch_one(pool)
        .await
        .expect("insert subscription");

        let inv_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO invoices (
                invoice_number, subscription_id, customer_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end,
                issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                status, is_prorated, billable_days, cycle_days
            )
            VALUES (
                $1, $2, $3, $4,
                'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
                '2026-12-01', '2026-12-10', 300000.0000, 0.0000, 333000.0000,
                'issued', FALSE, 31, 31
            )
            RETURNING id
            "#,
        )
        .bind(format!("INV-202612-{suffix}"))
        .bind(sub_id)
        .bind(customer_id)
        .bind(format!("idem-inv-{suffix}"))
        .fetch_one(pool)
        .await
        .expect("insert invoice");

        sqlx::query(
            r#"
            INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount)
            VALUES ($1, 'package_mrc', 'Paket Fiber 50 Mbps', 1, 300000.0000, 300000.0000)
            "#,
        )
        .bind(inv_id)
        .execute(pool)
        .await
        .expect("insert invoice item");

        let ticket = create_portal_ticket(
            pool,
            customer_id,
            user_id,
            PortalCreateTicketInput {
                category: "connectivity_down".to_string(),
                subject: format!("Gangguan {suffix}"),
                description: "Modem merah".to_string(),
                subscription_id: Some(sub_id),
            },
        )
        .await
        .expect("create ticket");

        // Add an internal NOC note that MUST NOT leak to customer portal
        sqlx::query(
            r#"
            INSERT INTO ticket_comments (ticket_id, visibility, body)
            VALUES ($1, 'internal', 'INTERNAL NOC: Secret escalation note')
            "#,
        )
        .bind(ticket.id)
        .execute(pool)
        .await
        .expect("insert internal note");

        (user_id, customer_id, sub_id, inv_id, ticket.id)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn customer_portal_isolation_and_anti_idor_enforced(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('MDN', 'Medan') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("insert branch");

        let pkg_50: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('HOME-50', 'Fiber Home 50 Mbps', 50, 25, 150000, 300000, 'silver', 'home-50m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("insert pkg 50");

        let pkg_100: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('HOME-100', 'Fiber Home 100 Mbps', 100, 50, 150000, 480000, 'gold', 'home-100m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("insert pkg 100");

        let (alice_user, alice_cust, alice_sub, alice_inv, alice_tkt) =
            seed_customer_fixture(&pool, "ALICE", branch_id, pkg_50).await;
        let (_bob_user, bob_cust, bob_sub, bob_inv, bob_tkt) =
            seed_customer_fixture(&pool, "BOB", branch_id, pkg_50).await;

        assert_eq!(
            resolve_portal_customer_id(&pool, alice_user)
                .await
                .expect("resolve"),
            Some(alice_cust)
        );
        assert_ne!(alice_cust, bob_cust);

        // 1. Alice can access her own overview, invoice PDF, VA/QRIS payment, ticket (no internal notes), upgrade
        let overview = get_portal_overview(&pool, alice_cust)
            .await
            .expect("alice overview");
        assert_eq!(overview.subscriptions.len(), 1);
        assert_eq!(overview.subscriptions[0].connection_state, "online");
        assert_eq!(overview.unpaid_invoice_count, 1);

        let (_inv_no, pdf) = get_portal_invoice_pdf(&pool, alice_cust, alice_inv)
            .await
            .expect("alice pdf");
        assert!(pdf.starts_with(b"%PDF-"));

        let qris = initiate_portal_payment(&pool, alice_cust, alice_inv, "qris", "req-qris-1")
            .await
            .expect("alice qris");
        assert!(qris
            .qris_payload
            .as_deref()
            .unwrap_or("")
            .starts_with("000201"));

        let detail = get_portal_ticket_detail(&pool, alice_cust, alice_tkt)
            .await
            .expect("alice ticket detail");
        assert!(
            detail.comments.is_empty(),
            "internal NOC note must be hidden from customer portal"
        );

        let upgrade_opts = list_portal_upgrade_options(&pool, alice_cust, alice_sub)
            .await
            .expect("upgrade options");
        assert_eq!(upgrade_opts.len(), 1);
        assert_eq!(upgrade_opts[0].id, pkg_100);

        let upgrade = submit_portal_upgrade_request(
            &pool,
            alice_cust,
            alice_user,
            alice_sub,
            pkg_100,
            "next_cycle",
            Some("Butuh bandwidth lebih besar"),
            "req-upg-1",
        )
        .await
        .expect("alice upgrade");
        assert_eq!(upgrade.status, "scheduled");

        // 2. ANTI-IDOR: Alice MUST be blocked (Forbidden) from accessing ANY of Bob's resources
        assert!(matches!(
            get_portal_invoice_pdf(&pool, alice_cust, bob_inv).await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            initiate_portal_payment(&pool, alice_cust, bob_inv, "va_bca", "req-idor-1").await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            get_portal_ticket_detail(&pool, alice_cust, bob_tkt).await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            add_portal_ticket_reply(&pool, alice_cust, alice_user, bob_tkt, "IDOR reply").await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            create_portal_ticket(
                &pool,
                alice_cust,
                alice_user,
                PortalCreateTicketInput {
                    category: "slow_speed".to_string(),
                    subject: "IDOR ticket".to_string(),
                    description: "Attempting cross-account sub".to_string(),
                    subscription_id: Some(bob_sub),
                },
            )
            .await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            list_portal_upgrade_options(&pool, alice_cust, bob_sub).await,
            Err(PortalDbError::Forbidden(_))
        ));
        assert!(matches!(
            submit_portal_upgrade_request(
                &pool,
                alice_cust,
                alice_user,
                bob_sub,
                pkg_100,
                "immediate_prorata",
                None,
                "req-idor-upg",
            )
            .await,
            Err(PortalDbError::Forbidden(_))
        ));
    }
}
