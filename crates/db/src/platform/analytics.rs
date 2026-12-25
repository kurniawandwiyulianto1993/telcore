use std::time::Instant;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    compute_arpu, compute_churn_rate_percent, compute_collection_ratio_percent,
    compute_sla_compliance_percent, validate_analytics_date_range, CustomerSegmentFilter,
    COA_ACCOUNTS_RECEIVABLE,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone)]
pub struct ExecutiveKpiQuery {
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub branch_id: Option<Uuid>,
    pub allowed_branch_ids: Option<Vec<Uuid>>,
    pub customer_segment: CustomerSegmentFilter,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentKpiBreakdown {
    pub segment: String,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub mrr: Decimal,
    pub arpu: Decimal,
    pub total_invoiced: Decimal,
    pub total_collected: Decimal,
    pub collection_ratio_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchKpiBreakdown {
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub mrr: Decimal,
    pub total_invoiced: Decimal,
    pub total_collected: Decimal,
    pub collection_ratio_percent: Decimal,
    pub total_tickets: i64,
    pub sla_compliance_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutiveKpiReport {
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub branch_id: Option<Uuid>,
    pub customer_segment: CustomerSegmentFilter,
    pub currency: String,
    pub mrr: Decimal,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub arpu: Decimal,
    pub new_subscriptions: i64,
    pub churned_subscriptions: i64,
    pub net_subscription_growth: i64,
    pub churn_rate_percent: Decimal,
    pub total_invoiced: Decimal,
    pub total_collected: Decimal,
    pub subledger_ar_billed: Decimal,
    pub subledger_settled_payments: Decimal,
    pub collection_ratio_percent: Decimal,
    pub total_tickets: i64,
    pub sla_compliant_tickets: i64,
    pub sla_breached_tickets: i64,
    pub sla_compliance_percent: Decimal,
    pub segment_breakdown: Vec<SegmentKpiBreakdown>,
    pub branch_breakdown: Vec<BranchKpiBreakdown>,
    pub query_duration_ms: i64,
}

pub async fn get_executive_kpis(
    pool: &PgPool,
    query: ExecutiveKpiQuery,
) -> Result<ExecutiveKpiReport, DbError> {
    validate_analytics_date_range(query.period_start, query.period_end)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let started = Instant::now();
    let segment_filter = query.customer_segment.as_db_filter();
    let allowed_branches = query.allowed_branch_ids.as_deref();

    // 1. MRR, active customers/subscriptions, new activations & churn
    let sub_fut = sqlx::query(
        r#"
        WITH active_subs AS (
            SELECT
                s.id,
                s.customer_id,
                GREATEST(sp.mrc_amount - s.discount_amount, 0) + COALESCE(ad.addons_mrc, 0) AS effective_mrc
            FROM subscriptions s
            JOIN service_packages sp ON sp.id = s.package_id
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            JOIN customers c ON c.id = s.customer_id
            LEFT JOIN (
                SELECT
                    sa.subscription_id,
                    SUM(a.mrc_amount * sa.quantity) AS addons_mrc
                FROM subscription_addons sa
                JOIN service_addons a ON a.id = sa.addon_id
                GROUP BY sa.subscription_id
            ) ad ON ad.subscription_id = s.id
            WHERE s.status = 'active'
              AND ($3::uuid IS NULL OR csl.branch_id = $3)
              AND ($4::uuid[] IS NULL OR csl.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
        ),
        period_transitions AS (
            SELECT
                h.to_status,
                h.from_status,
                h.subscription_id
            FROM subscription_status_history h
            JOIN subscriptions s ON s.id = h.subscription_id
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            JOIN customers c ON c.id = s.customer_id
            WHERE h.effective_date >= $1::date
              AND h.effective_date < ($2::date + INTERVAL '1 day')
              AND h.to_status IN ('active', 'terminated')
              AND ($3::uuid IS NULL OR csl.branch_id = $3)
              AND ($4::uuid[] IS NULL OR csl.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
        )
        SELECT
            COALESCE((SELECT SUM(effective_mrc) FROM active_subs), 0)::numeric(18,4) AS mrr,
            (SELECT COUNT(DISTINCT customer_id) FROM active_subs)::bigint AS active_customers,
            (SELECT COUNT(*) FROM active_subs)::bigint AS active_subscriptions,
            (SELECT COUNT(DISTINCT subscription_id)
             FROM period_transitions
             WHERE to_status = 'active' AND from_status IS DISTINCT FROM 'suspended')::bigint AS new_subscriptions,
            (SELECT COUNT(DISTINCT subscription_id)
             FROM period_transitions
             WHERE to_status = 'terminated')::bigint AS churned_subscriptions
        "#,
    )
    .bind(query.period_start)
    .bind(query.period_end)
    .bind(query.branch_id)
    .bind(allowed_branches)
    .bind(segment_filter)
    .fetch_one(pool);

    // 2. Invoices, Collections & Sub-ledger Reconciliation
    let billing_fut = sqlx::query(
        r#"
        WITH scoped_invoices AS (
            SELECT
                i.id,
                i.total_amount,
                i.paid_amount,
                i.deposit_applied_amount
            FROM invoices i
            JOIN customers c ON c.id = i.customer_id
            WHERE i.status <> 'void'
              AND i.issue_date >= $1
              AND i.issue_date <= $2
              AND ($3::uuid IS NULL OR i.branch_id = $3)
              AND ($4::uuid[] IS NULL OR i.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
        )
        SELECT
            COALESCE((SELECT SUM(total_amount) FROM scoped_invoices), 0)::numeric(18,4) AS total_invoiced,
            COALESCE((SELECT SUM(paid_amount + deposit_applied_amount) FROM scoped_invoices), 0)::numeric(18,4) AS total_collected,
            COALESCE((
                SELECT SUM(jel.debit)
                FROM journal_entries je
                JOIN journal_entry_lines jel ON jel.journal_entry_id = je.id
                WHERE je.reference_type = 'invoice_issued'
                  AND je.reference_id IN (SELECT id FROM scoped_invoices)
                  AND jel.account_code = $6
            ), 0)::numeric(18,4) AS subledger_ar_billed,
            COALESCE((
                SELECT SUM(p.applied_amount)
                FROM payments p
                WHERE p.status = 'settled'
                  AND p.invoice_id IN (SELECT id FROM scoped_invoices)
            ), 0)::numeric(18,4) AS subledger_settled_payments
        "#,
    )
    .bind(query.period_start)
    .bind(query.period_end)
    .bind(query.branch_id)
    .bind(allowed_branches)
    .bind(segment_filter)
    .bind(COA_ACCOUNTS_RECEIVABLE)
    .fetch_one(pool);

    // 3. Ticket SLA Compliance
    let sla_fut = sqlx::query(
        r#"
        WITH scoped_tickets AS (
            SELECT
                t.id,
                t.created_at,
                t.resolved_at,
                t.resolution_target_minutes
            FROM tickets t
            LEFT JOIN customers c ON c.id = t.customer_id
            WHERE t.status <> 'cancelled'
              AND t.created_at >= $1::date
              AND t.created_at < ($2::date + INTERVAL '1 day')
              AND ($3::uuid IS NULL OR t.branch_id = $3)
              AND ($4::uuid[] IS NULL OR t.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
        ),
        ticket_eval AS (
            SELECT
                st.id,
                (
                    GREATEST(
                        EXTRACT(EPOCH FROM (COALESCE(st.resolved_at, NOW()) - st.created_at)) / 60.0
                        - COALESCE((
                            SELECT SUM(
                                GREATEST(
                                    EXTRACT(EPOCH FROM (
                                        LEAST(COALESCE(p.resumed_at, COALESCE(st.resolved_at, NOW())), COALESCE(st.resolved_at, NOW()))
                                        - p.paused_at
                                    )) / 60.0,
                                    0
                                )
                            )
                            FROM ticket_sla_pauses p
                            WHERE p.ticket_id = st.id
                        ), 0),
                        0
                    ) <= st.resolution_target_minutes
                ) AS is_compliant
            FROM scoped_tickets st
        )
        SELECT
            COUNT(*)::bigint AS total_tickets,
            COUNT(*) FILTER (WHERE is_compliant)::bigint AS sla_compliant_tickets,
            COUNT(*) FILTER (WHERE NOT is_compliant)::bigint AS sla_breached_tickets
        FROM ticket_eval
        "#,
    )
    .bind(query.period_start)
    .bind(query.period_end)
    .bind(query.branch_id)
    .bind(allowed_branches)
    .bind(segment_filter)
    .fetch_one(pool);

    // 4. Segment Breakdown (Residential vs Corporate)
    let seg_fut = sqlx::query(
        r#"
        WITH segments AS (
            SELECT unnest(ARRAY['residential', 'corporate']) AS segment
        ),
        sub_agg AS (
            SELECT
                c.customer_type AS segment,
                COUNT(DISTINCT s.customer_id)::bigint AS active_customers,
                COUNT(*)::bigint AS active_subscriptions,
                COALESCE(SUM(GREATEST(sp.mrc_amount - s.discount_amount, 0) + COALESCE(ad.addons_mrc, 0)), 0)::numeric(18,4) AS mrr
            FROM subscriptions s
            JOIN service_packages sp ON sp.id = s.package_id
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            JOIN customers c ON c.id = s.customer_id
            LEFT JOIN (
                SELECT sa.subscription_id, SUM(a.mrc_amount * sa.quantity) AS addons_mrc
                FROM subscription_addons sa
                JOIN service_addons a ON a.id = sa.addon_id
                GROUP BY sa.subscription_id
            ) ad ON ad.subscription_id = s.id
            WHERE s.status = 'active'
              AND ($3::uuid IS NULL OR csl.branch_id = $3)
              AND ($4::uuid[] IS NULL OR csl.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
            GROUP BY c.customer_type
        ),
        inv_agg AS (
            SELECT
                c.customer_type AS segment,
                COALESCE(SUM(i.total_amount), 0)::numeric(18,4) AS total_invoiced,
                COALESCE(SUM(i.paid_amount + i.deposit_applied_amount), 0)::numeric(18,4) AS total_collected
            FROM invoices i
            JOIN customers c ON c.id = i.customer_id
            WHERE i.status <> 'void'
              AND i.issue_date >= $1
              AND i.issue_date <= $2
              AND ($3::uuid IS NULL OR i.branch_id = $3)
              AND ($4::uuid[] IS NULL OR i.branch_id = ANY($4))
              AND ($5::text IS NULL OR c.customer_type = $5)
            GROUP BY c.customer_type
        )
        SELECT
            seg.segment,
            COALESCE(sa.active_customers, 0)::bigint AS active_customers,
            COALESCE(sa.active_subscriptions, 0)::bigint AS active_subscriptions,
            COALESCE(sa.mrr, 0)::numeric(18,4) AS mrr,
            COALESCE(ia.total_invoiced, 0)::numeric(18,4) AS total_invoiced,
            COALESCE(ia.total_collected, 0)::numeric(18,4) AS total_collected
        FROM segments seg
        LEFT JOIN sub_agg sa ON sa.segment = seg.segment
        LEFT JOIN inv_agg ia ON ia.segment = seg.segment
        WHERE ($5::text IS NULL OR seg.segment = $5)
        ORDER BY seg.segment ASC
        "#,
    )
    .bind(query.period_start)
    .bind(query.period_end)
    .bind(query.branch_id)
    .bind(allowed_branches)
    .bind(segment_filter)
    .fetch_all(pool);

    // 5. Branch Breakdown
    let branch_fut = sqlx::query(
        r#"
        WITH scoped_branches AS (
            SELECT id, code, name
            FROM branches
            WHERE ($3::uuid IS NULL OR id = $3)
              AND ($4::uuid[] IS NULL OR id = ANY($4))
        ),
        sub_agg AS (
            SELECT
                csl.branch_id,
                COUNT(DISTINCT s.customer_id)::bigint AS active_customers,
                COUNT(*)::bigint AS active_subscriptions,
                COALESCE(SUM(GREATEST(sp.mrc_amount - s.discount_amount, 0) + COALESCE(ad.addons_mrc, 0)), 0)::numeric(18,4) AS mrr
            FROM subscriptions s
            JOIN service_packages sp ON sp.id = s.package_id
            JOIN customer_service_locations csl ON csl.id = s.service_location_id
            JOIN customers c ON c.id = s.customer_id
            LEFT JOIN (
                SELECT sa.subscription_id, SUM(a.mrc_amount * sa.quantity) AS addons_mrc
                FROM subscription_addons sa
                JOIN service_addons a ON a.id = sa.addon_id
                GROUP BY sa.subscription_id
            ) ad ON ad.subscription_id = s.id
            WHERE s.status = 'active'
              AND ($5::text IS NULL OR c.customer_type = $5)
            GROUP BY csl.branch_id
        ),
        inv_agg AS (
            SELECT
                i.branch_id,
                COALESCE(SUM(i.total_amount), 0)::numeric(18,4) AS total_invoiced,
                COALESCE(SUM(i.paid_amount + i.deposit_applied_amount), 0)::numeric(18,4) AS total_collected
            FROM invoices i
            JOIN customers c ON c.id = i.customer_id
            WHERE i.status <> 'void'
              AND i.issue_date >= $1
              AND i.issue_date <= $2
              AND ($5::text IS NULL OR c.customer_type = $5)
            GROUP BY i.branch_id
        ),
        tkt_agg AS (
            SELECT
                t.branch_id,
                COUNT(*)::bigint AS total_tickets,
                COUNT(*) FILTER (
                    WHERE GREATEST(
                        EXTRACT(EPOCH FROM (COALESCE(t.resolved_at, NOW()) - t.created_at)) / 60.0
                        - COALESCE((
                            SELECT SUM(
                                GREATEST(
                                    EXTRACT(EPOCH FROM (
                                        LEAST(COALESCE(p.resumed_at, COALESCE(t.resolved_at, NOW())), COALESCE(t.resolved_at, NOW()))
                                        - p.paused_at
                                    )) / 60.0,
                                    0
                                )
                            )
                            FROM ticket_sla_pauses p
                            WHERE p.ticket_id = t.id
                        ), 0),
                        0
                    ) <= t.resolution_target_minutes
                )::bigint AS compliant_tickets
            FROM tickets t
            LEFT JOIN customers c ON c.id = t.customer_id
            WHERE t.status <> 'cancelled'
              AND t.created_at >= $1::date
              AND t.created_at < ($2::date + INTERVAL '1 day')
              AND ($5::text IS NULL OR c.customer_type = $5)
            GROUP BY t.branch_id
        )
        SELECT
            b.id AS branch_id,
            b.code AS branch_code,
            b.name AS branch_name,
            COALESCE(sa.active_customers, 0)::bigint AS active_customers,
            COALESCE(sa.active_subscriptions, 0)::bigint AS active_subscriptions,
            COALESCE(sa.mrr, 0)::numeric(18,4) AS mrr,
            COALESCE(ia.total_invoiced, 0)::numeric(18,4) AS total_invoiced,
            COALESCE(ia.total_collected, 0)::numeric(18,4) AS total_collected,
            COALESCE(ta.total_tickets, 0)::bigint AS total_tickets,
            COALESCE(ta.compliant_tickets, 0)::bigint AS compliant_tickets
        FROM scoped_branches b
        LEFT JOIN sub_agg sa ON sa.branch_id = b.id
        LEFT JOIN inv_agg ia ON ia.branch_id = b.id
        LEFT JOIN tkt_agg ta ON ta.branch_id = b.id
        ORDER BY b.code ASC
        "#,
    )
    .bind(query.period_start)
    .bind(query.period_end)
    .bind(query.branch_id)
    .bind(allowed_branches)
    .bind(segment_filter)
    .fetch_all(pool);

    let sub_row = sub_fut.await?;
    let billing_row = billing_fut.await?;
    let sla_row = sla_fut.await?;
    let seg_rows = seg_fut.await?;
    let branch_rows = branch_fut.await?;

    let mrr: Decimal = sub_row.try_get("mrr")?;
    let active_customers: i64 = sub_row.try_get("active_customers")?;
    let active_subscriptions: i64 = sub_row.try_get("active_subscriptions")?;
    let new_subscriptions: i64 = sub_row.try_get("new_subscriptions")?;
    let churned_subscriptions: i64 = sub_row.try_get("churned_subscriptions")?;

    let arpu =
        compute_arpu(mrr, active_customers).map_err(|e| DbError::Validation(e.to_string()))?;
    let churn_rate_percent = compute_churn_rate_percent(
        churned_subscriptions,
        active_subscriptions + churned_subscriptions,
    )
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let total_invoiced: Decimal = billing_row.try_get("total_invoiced")?;
    let total_collected: Decimal = billing_row.try_get("total_collected")?;
    let subledger_ar_billed: Decimal = billing_row.try_get("subledger_ar_billed")?;
    let subledger_settled_payments: Decimal = billing_row.try_get("subledger_settled_payments")?;
    let collection_ratio_percent =
        compute_collection_ratio_percent(total_collected, total_invoiced)
            .map_err(|e| DbError::Validation(e.to_string()))?;

    let total_tickets: i64 = sla_row.try_get("total_tickets")?;
    let sla_compliant_tickets: i64 = sla_row.try_get("sla_compliant_tickets")?;
    let sla_breached_tickets: i64 = sla_row.try_get("sla_breached_tickets")?;
    let sla_compliance_percent =
        compute_sla_compliance_percent(sla_compliant_tickets, total_tickets)
            .map_err(|e| DbError::Validation(e.to_string()))?;

    let mut segment_breakdown = Vec::with_capacity(seg_rows.len());
    for row in seg_rows {
        let seg_mrr: Decimal = row.try_get("mrr")?;
        let seg_cust: i64 = row.try_get("active_customers")?;
        let seg_invoiced: Decimal = row.try_get("total_invoiced")?;
        let seg_collected: Decimal = row.try_get("total_collected")?;
        segment_breakdown.push(SegmentKpiBreakdown {
            segment: row.try_get("segment")?,
            active_customers: seg_cust,
            active_subscriptions: row.try_get("active_subscriptions")?,
            mrr: seg_mrr,
            arpu: compute_arpu(seg_mrr, seg_cust)
                .map_err(|e| DbError::Validation(e.to_string()))?,
            total_invoiced: seg_invoiced,
            total_collected: seg_collected,
            collection_ratio_percent: compute_collection_ratio_percent(seg_collected, seg_invoiced)
                .map_err(|e| DbError::Validation(e.to_string()))?,
        });
    }

    let mut branch_breakdown = Vec::with_capacity(branch_rows.len());
    for row in branch_rows {
        let b_invoiced: Decimal = row.try_get("total_invoiced")?;
        let b_collected: Decimal = row.try_get("total_collected")?;
        let b_tickets: i64 = row.try_get("total_tickets")?;
        let b_compliant: i64 = row.try_get("compliant_tickets")?;
        branch_breakdown.push(BranchKpiBreakdown {
            branch_id: row.try_get("branch_id")?,
            branch_code: row.try_get("branch_code")?,
            branch_name: row.try_get("branch_name")?,
            active_customers: row.try_get("active_customers")?,
            active_subscriptions: row.try_get("active_subscriptions")?,
            mrr: row.try_get("mrr")?,
            total_invoiced: b_invoiced,
            total_collected: b_collected,
            collection_ratio_percent: compute_collection_ratio_percent(b_collected, b_invoiced)
                .map_err(|e| DbError::Validation(e.to_string()))?,
            total_tickets: b_tickets,
            sla_compliance_percent: compute_sla_compliance_percent(b_compliant, b_tickets)
                .map_err(|e| DbError::Validation(e.to_string()))?,
        });
    }

    let query_duration_ms = started.elapsed().as_millis() as i64;

    Ok(ExecutiveKpiReport {
        period_start: query.period_start,
        period_end: query.period_end,
        branch_id: query.branch_id,
        customer_segment: query.customer_segment,
        currency: "IDR".to_string(),
        mrr,
        active_customers,
        active_subscriptions,
        arpu,
        new_subscriptions,
        churned_subscriptions,
        net_subscription_growth: new_subscriptions - churned_subscriptions,
        churn_rate_percent,
        total_invoiced,
        total_collected,
        subledger_ar_billed,
        subledger_settled_payments,
        collection_ratio_percent,
        total_tickets,
        sla_compliant_tickets,
        sla_breached_tickets,
        sla_compliance_percent,
        segment_breakdown,
        branch_breakdown,
        query_duration_ms,
    })
}
