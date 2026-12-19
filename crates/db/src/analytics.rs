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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use telcore_core::{COA_ACCOUNTS_RECEIVABLE, COA_SERVICE_REVENUE};

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn executive_kpis_match_subledger_invoices_payments_and_sla_across_filters(pool: PgPool) {
        let suffix = Uuid::new_v4().simple().to_string()[..6].to_uppercase();
        let today = Utc::now().date_naive();

        let branch_id = Uuid::new_v4();
        sqlx::query("INSERT INTO branches (id, code, name, is_active) VALUES ($1, $2, $3, true)")
            .bind(branch_id)
            .bind(format!("AN{}", &suffix[..4]))
            .bind(format!("Analytics Branch {suffix}"))
            .execute(&pool)
            .await
            .expect("branch");

        let pkg_res_id = Uuid::new_v4();
        let pkg_corp_id = Uuid::new_v4();
        for (pid, code, name, mrc, tier) in [
            (
                pkg_res_id,
                format!("ANRES{suffix}"),
                "Home 50M",
                d("300000.0000"),
                "bronze",
            ),
            (
                pkg_corp_id,
                format!("ANCORP{suffix}"),
                "Dedicated 200M",
                d("1000000.0000"),
                "gold",
            ),
        ] {
            sqlx::query(
                r#"
                INSERT INTO service_packages (
                    id, code, name, download_mbps, upload_mbps, currency,
                    otc_amount, mrc_amount, sla_tier, radius_profile, is_active
                )
                VALUES ($1, $2, $3, 100, 100, 'IDR', 0, $4, $5, 'prof-an', true)
                "#,
            )
            .bind(pid)
            .bind(code)
            .bind(name)
            .bind(mrc)
            .bind(tier)
            .execute(&pool)
            .await
            .expect("package");
        }

        let c_res_id = Uuid::new_v4();
        let c_corp_id = Uuid::new_v4();
        let c_churn_id = Uuid::new_v4();
        for (cid, code, ctype, name) in [
            (
                c_res_id,
                format!("CRES-{suffix}"),
                "residential",
                "Andi Res",
            ),
            (
                c_corp_id,
                format!("CCORP-{suffix}"),
                "corporate",
                "PT Maju Fiber",
            ),
            (
                c_churn_id,
                format!("CCHURN-{suffix}"),
                "residential",
                "Budi Churn",
            ),
        ] {
            sqlx::query(
                r#"
                INSERT INTO customers (
                    id, customer_code, customer_type, full_name, phone, billing_address, is_active
                )
                VALUES ($1, $2, $3, $4, '0812000000', 'Jl. Analytics', true)
                "#,
            )
            .bind(cid)
            .bind(code)
            .bind(ctype)
            .bind(name)
            .execute(&pool)
            .await
            .expect("customer");
        }

        let loc_res_id = Uuid::new_v4();
        let loc_corp_id = Uuid::new_v4();
        let loc_churn_id = Uuid::new_v4();
        for (lid, cid, label) in [
            (loc_res_id, c_res_id, "Rumah"),
            (loc_corp_id, c_corp_id, "HQ"),
            (loc_churn_id, c_churn_id, "Rumah Lama"),
        ] {
            sqlx::query(
                r#"
                INSERT INTO customer_service_locations (
                    id, customer_id, branch_id, site_label, installation_address, is_active
                )
                VALUES ($1, $2, $3, $4, 'Jl. Site', true)
                "#,
            )
            .bind(lid)
            .bind(cid)
            .bind(branch_id)
            .bind(label)
            .execute(&pool)
            .await
            .expect("location");
        }

        let sub_res_id = Uuid::new_v4();
        let sub_corp_id = Uuid::new_v4();
        let sub_churn_id = Uuid::new_v4();
        for (sid, code, cid, lid, pid, status, disc) in [
            (
                sub_res_id,
                format!("SRES-{suffix}"),
                c_res_id,
                loc_res_id,
                pkg_res_id,
                "active",
                d("0.0000"),
            ),
            (
                sub_corp_id,
                format!("SCORP-{suffix}"),
                c_corp_id,
                loc_corp_id,
                pkg_corp_id,
                "active",
                d("100000.0000"),
            ),
            (
                sub_churn_id,
                format!("SCHURN-{suffix}"),
                c_churn_id,
                loc_churn_id,
                pkg_res_id,
                "terminated",
                d("0.0000"),
            ),
        ] {
            sqlx::query(
                r#"
                INSERT INTO subscriptions (
                    id, subscription_code, customer_id, service_location_id, package_id,
                    status, discount_amount, effective_date
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
                "#,
            )
            .bind(sid)
            .bind(code)
            .bind(cid)
            .bind(lid)
            .bind(pid)
            .bind(status)
            .bind(disc)
            .execute(&pool)
            .await
            .expect("subscription");

            // Record activation history
            sqlx::query(
                r#"
                INSERT INTO subscription_status_history (
                    subscription_id, from_status, to_status, effective_date, request_id
                )
                VALUES ($1, 'provisioning', 'active', NOW(), $2)
                "#,
            )
            .bind(sid)
            .bind(format!("req-act-{sid}"))
            .execute(&pool)
            .await
            .expect("act history");
        }

        // Record termination history for sub_churn
        sqlx::query(
            r#"
            INSERT INTO subscription_status_history (
                subscription_id, from_status, to_status, effective_date, request_id
            )
            VALUES ($1, 'active', 'terminated', NOW(), $2)
            "#,
        )
        .bind(sub_churn_id)
        .bind(format!("req-term-{suffix}"))
        .execute(&pool)
        .await
        .expect("term history");

        // Insert 2 invoices + balanced sub-ledger journal entries + settled payments
        // Residential: invoiced 300,000, paid 300,000
        // Corporate: invoiced 900,000, paid 450,000
        let inv_res_id = Uuid::new_v4();
        let inv_corp_id = Uuid::new_v4();
        for (inv_id, inv_no, sub_id, cust_id, total, paid) in [
            (
                inv_res_id,
                format!("INV-AN-RES-{suffix}"),
                sub_res_id,
                c_res_id,
                d("300000.0000"),
                d("300000.0000"),
            ),
            (
                inv_corp_id,
                format!("INV-AN-CORP-{suffix}"),
                sub_corp_id,
                c_corp_id,
                d("900000.0000"),
                d("450000.0000"),
            ),
        ] {
            let status = if paid >= total {
                "paid"
            } else {
                "partially_paid"
            };
            sqlx::query(
                r#"
                INSERT INTO invoices (
                    id, invoice_number, subscription_id, customer_id, branch_id, idempotency_key,
                    billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date,
                    currency, subtotal_amount, discount_amount, total_amount, paid_amount, status,
                    is_prorated, billable_days, cycle_days
                )
                VALUES (
                    $1, $2, $3, $4, $5, $6,
                    'prepaid', 'calendar_first', $7, $7, $7, $8,
                    'IDR', $9, 0, $9, $10, $11,
                    false, 30, 30
                )
                "#,
            )
            .bind(inv_id)
            .bind(&inv_no)
            .bind(sub_id)
            .bind(cust_id)
            .bind(branch_id)
            .bind(format!("idem-{inv_no}"))
            .bind(today)
            .bind(today + Duration::days(14))
            .bind(total)
            .bind(paid)
            .bind(status)
            .execute(&pool)
            .await
            .expect("invoice");

            // Balanced sub-ledger journal entry for invoice_issued
            let mut tx = pool.begin().await.expect("tx");
            let je_id = Uuid::new_v4();
            sqlx::query(
                r#"
                INSERT INTO journal_entries (
                    id, entry_number, entry_date, reference_type, reference_id,
                    customer_id, branch_id, currency, description,
                    total_debit, total_credit, idempotency_key
                )
                VALUES ($1, $2, $3, 'invoice_issued', $4, $5, $6, 'IDR', 'Invoice issued', $7, $7, $8)
                "#,
            )
            .bind(je_id)
            .bind(format!("JE-{inv_no}"))
            .bind(today)
            .bind(inv_id)
            .bind(cust_id)
            .bind(branch_id)
            .bind(total)
            .bind(format!("je-idem-{inv_no}"))
            .execute(&mut *tx)
            .await
            .expect("je");

            sqlx::query(
                r#"
                INSERT INTO journal_entry_lines (
                    journal_entry_id, account_code, memo, debit, credit
                )
                VALUES
                    ($1, $2, 'AR', $4, 0),
                    ($1, $3, 'Revenue', 0, $4)
                "#,
            )
            .bind(je_id)
            .bind(COA_ACCOUNTS_RECEIVABLE)
            .bind(COA_SERVICE_REVENUE)
            .bind(total)
            .execute(&mut *tx)
            .await
            .expect("je lines");
            tx.commit().await.expect("commit je");

            // Settled payment matching paid_amount
            sqlx::query(
                r#"
                INSERT INTO payments (
                    invoice_id, customer_id, channel, amount, applied_amount, overpayment_amount,
                    currency, status, idempotency_key
                )
                VALUES ($1, $2, 'va_static', $3, $3, 0, 'IDR', 'settled', $4)
                "#,
            )
            .bind(inv_id)
            .bind(cust_id)
            .bind(paid)
            .bind(format!("pay-idem-{inv_no}"))
            .execute(&pool)
            .await
            .expect("payment");
        }

        // Insert 2 tickets: 1 SLA compliant (30m <= 240m), 1 SLA breached (300m > 240m)
        sqlx::query(
            r#"
            INSERT INTO tickets (
                ticket_number, ticket_type, category, subject, description, status,
                impact, urgency, priority, branch_id, customer_id, subscription_id,
                calendar_mode, response_target_minutes, resolution_target_minutes,
                created_at, resolved_at
            )
            VALUES
                ($1, 'incident', 'los_red_light', 'LOS Compliant', 'desc', 'resolved',
                 'medium', 'medium', 'p3', $3, $4, $5, '24x7', 30, 240,
                 NOW() - INTERVAL '1 hour', NOW() - INTERVAL '30 minutes'),
                ($2, 'incident', 'los_red_light', 'LOS Breached', 'desc', 'resolved',
                 'high', 'high', 'p1', $3, $6, $7, '24x7', 15, 240,
                 NOW() - INTERVAL '6 hours', NOW() - INTERVAL '1 hour')
            "#,
        )
        .bind(format!("TKT-AN-OK-{suffix}"))
        .bind(format!("TKT-AN-BR-{suffix}"))
        .bind(branch_id)
        .bind(c_res_id)
        .bind(sub_res_id)
        .bind(c_corp_id)
        .bind(sub_corp_id)
        .execute(&pool)
        .await
        .expect("tickets");

        // Query all segments for branch_id
        let report = get_executive_kpis(
            &pool,
            ExecutiveKpiQuery {
                period_start: today - Duration::days(1),
                period_end: today,
                branch_id: Some(branch_id),
                allowed_branch_ids: None,
                customer_segment: CustomerSegmentFilter::All,
            },
        )
        .await
        .expect("kpi report");

        // MRR = 300,000 + (1,000,000 - 100,000) = 1,200,000
        assert_eq!(report.mrr, d("1200000.0000"));
        assert_eq!(report.active_customers, 2);
        assert_eq!(report.active_subscriptions, 2);
        assert_eq!(report.arpu, d("600000.00"));
        assert_eq!(report.new_subscriptions, 3);
        assert_eq!(report.churned_subscriptions, 1);
        assert_eq!(report.net_subscription_growth, 2);
        assert_eq!(report.churn_rate_percent, d("33.33"));
        // Invoices & Sub-ledger match 1:1
        assert_eq!(report.total_invoiced, d("1200000.0000"));
        assert_eq!(report.subledger_ar_billed, d("1200000.0000"));
        assert_eq!(report.total_collected, d("750000.0000"));
        assert_eq!(report.subledger_settled_payments, d("750000.0000"));
        assert_eq!(report.collection_ratio_percent, d("62.50"));
        // SLA = 1 compliant / 2 total = 50.00%
        assert_eq!(report.total_tickets, 2);
        assert_eq!(report.sla_compliant_tickets, 1);
        assert_eq!(report.sla_breached_tickets, 1);
        assert_eq!(report.sla_compliance_percent, d("50.00"));
        assert_eq!(report.segment_breakdown.len(), 2);
        assert_eq!(report.branch_breakdown.len(), 1);

        // Filter by corporate segment only
        let corp_only = get_executive_kpis(
            &pool,
            ExecutiveKpiQuery {
                period_start: today - Duration::days(1),
                period_end: today,
                branch_id: Some(branch_id),
                allowed_branch_ids: None,
                customer_segment: CustomerSegmentFilter::Corporate,
            },
        )
        .await
        .expect("corp report");
        assert_eq!(corp_only.mrr, d("900000.0000"));
        assert_eq!(corp_only.active_customers, 1);
        assert_eq!(corp_only.total_invoiced, d("900000.0000"));
        assert_eq!(corp_only.total_collected, d("450000.0000"));
        assert_eq!(corp_only.collection_ratio_percent, d("50.00"));
        assert_eq!(corp_only.total_tickets, 1);
        assert_eq!(corp_only.sla_compliance_percent, d("0.00"));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn executive_dashboard_query_p95_latency_stays_under_200ms(pool: PgPool) {
        let today = Utc::now().date_naive();
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let report = get_executive_kpis(
                &pool,
                ExecutiveKpiQuery {
                    period_start: today - Duration::days(30),
                    period_end: today,
                    branch_id: None,
                    allowed_branch_ids: None,
                    customer_segment: CustomerSegmentFilter::All,
                },
            )
            .await
            .expect("kpi report");
            samples.push(report.query_duration_ms);
        }
        samples.sort_unstable();
        let p95_idx = ((samples.len() as f64) * 0.95).ceil() as usize - 1;
        let p95_ms = samples[p95_idx.min(samples.len() - 1)];
        assert!(
            p95_ms < 200,
            "expected executive dashboard p95 < 200ms, got {p95_ms}ms (samples: {samples:?})"
        );
    }
}
