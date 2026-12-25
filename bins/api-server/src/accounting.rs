use axum::{
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::NaiveDate;
use serde::Deserialize;
use telcore_core::{export_accounting_xlsx, export_ar_aging_csv, export_journals_csv};
use telcore_db::accounting::{AccountingRepo, ArAgingFilter};
use uuid::Uuid;

use crate::{error_response, map_db_error, rbac::require_permission, require_db, AppState};

pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/accounting/coa",
            require_permission(get(list_coa_handler), state, "accounting:read"),
        )
        .route(
            "/api/v1/accounting/journals",
            require_permission(get(list_journals_handler), state, "accounting:read"),
        )
        .route(
            "/api/v1/accounting/reconciliation",
            require_permission(get(ar_reconciliation_handler), state, "accounting:read"),
        )
        .route(
            "/api/v1/accounting/ar-aging",
            require_permission(get(ar_aging_handler), state, "accounting:read"),
        )
        .route(
            "/api/v1/accounting/export",
            require_permission(get(export_accounting_handler), state, "accounting:export"),
        )
}

#[derive(Debug, Deserialize)]
pub struct ArAgingQuery {
    pub as_of: Option<NaiveDate>,
    pub segment: Option<String>,
    pub branch_id: Option<Uuid>,
    pub sales_user_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct AccountingExportQuery {
    pub format: Option<String>,
    pub dataset: Option<String>,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
    pub as_of: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
pub struct ListJournalsQuery {
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/journals",
    tag = "Accounting",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List general ledger journal entries", body = Vec<telcore_core::JournalExportRow>)
    )
)]
pub(crate) async fn list_journals_handler(
    State(state): State<AppState>,
    Query(query): Query<ListJournalsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::list_journal_export_rows(pool, query.from_date, query.to_date).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/coa",
    tag = "Accounting",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List chart of accounts", body = Vec<telcore_db::accounting::ChartOfAccountRecord>)
    )
)]
pub(crate) async fn list_coa_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::list_coa(pool).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/reconciliation",
    tag = "Accounting",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get AR reconciliation summary", body = telcore_db::accounting::ArReconciliationSummary)
    )
)]
pub(crate) async fn ar_reconciliation_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::reconcile_ar_subledger(pool).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/ar-aging",
    tag = "Accounting",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get AR aging report", body = telcore_db::accounting::ArAgingReport)
    )
)]
pub(crate) async fn ar_aging_handler(
    State(state): State<AppState>,
    Query(query): Query<ArAgingQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::ar_aging_report(
        pool,
        ArAgingFilter {
            as_of_date: query.as_of,
            customer_segment: query.segment,
            branch_id: query.branch_id,
            sales_user_id: query.sales_user_id,
        },
    )
    .await
    {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/export",
    tag = "Accounting",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Export accounting dataset (CSV/JSON)")
    )
)]
pub(crate) async fn export_accounting_handler(
    State(state): State<AppState>,
    Query(query): Query<AccountingExportQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let format = query
        .format
        .as_deref()
        .unwrap_or("csv")
        .trim()
        .to_ascii_lowercase();
    let dataset = query
        .dataset
        .as_deref()
        .unwrap_or("journals")
        .trim()
        .to_ascii_lowercase();

    match format.as_str() {
        "csv" => {
            if dataset == "ar_aging" {
                let aging = match AccountingRepo::ar_aging_report(
                    pool,
                    ArAgingFilter {
                        as_of_date: query.as_of,
                        ..Default::default()
                    },
                )
                .await
                {
                    Ok(a) => a,
                    Err(err) => return map_db_error(err),
                };
                let csv = export_ar_aging_csv(&aging.rows);
                (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"ar_aging.csv\"",
                        ),
                    ],
                    csv,
                )
                    .into_response()
            } else {
                let journals = match AccountingRepo::list_journal_export_rows(
                    pool,
                    query.from_date,
                    query.to_date,
                )
                .await
                {
                    Ok(j) => j,
                    Err(err) => return map_db_error(err),
                };
                let csv = export_journals_csv(&journals);
                (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"journals.csv\"",
                        ),
                    ],
                    csv,
                )
                    .into_response()
            }
        }
        "xlsx" => {
            let journals = match AccountingRepo::list_journal_export_rows(
                pool,
                query.from_date,
                query.to_date,
            )
            .await
            {
                Ok(j) => j,
                Err(err) => return map_db_error(err),
            };
            let invoices = match AccountingRepo::list_invoice_export_rows(
                pool,
                query.from_date,
                query.to_date,
            )
            .await
            {
                Ok(i) => i,
                Err(err) => return map_db_error(err),
            };
            let aging = match AccountingRepo::ar_aging_report(
                pool,
                ArAgingFilter {
                    as_of_date: query.as_of,
                    ..Default::default()
                },
            )
            .await
            {
                Ok(a) => a,
                Err(err) => return map_db_error(err),
            };
            let bytes = export_accounting_xlsx(&journals, &invoices, &aging.rows);
            (
                StatusCode::OK,
                [
                    (
                        header::CONTENT_TYPE,
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        "attachment; filename=\"telcore_accounting_report.xlsx\"",
                    ),
                ],
                bytes,
            )
                .into_response()
        }
        other => error_response(
            StatusCode::BAD_REQUEST,
            format!("unsupported export format: {other}; expected csv or xlsx"),
        ),
    }
}
