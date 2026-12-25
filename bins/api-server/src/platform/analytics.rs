use axum::{
    extract::{Extension, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;
use telcore_core::{AuthContext, CustomerSegmentFilter};
use telcore_db::platform::analytics::{get_executive_kpis, ExecutiveKpiQuery};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

#[derive(Debug, Deserialize)]
pub(crate) struct ExecutiveKpiQueryParams {
    pub period_start: Option<NaiveDate>,
    pub period_end: Option<NaiveDate>,
    pub branch_id: Option<Uuid>,
    pub customer_segment: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/analytics/executive-kpis",
    tag = "Analytics",
    security(("BearerAuth" = [])),
    params(
        ("period_start" = Option<String>, Query, description = "Start date (YYYY-MM-DD)"),
        ("period_end" = Option<String>, Query, description = "End date (YYYY-MM-DD)"),
        ("branch_id" = Option<String>, Query, description = "Optional branch UUID filter"),
        ("customer_segment" = Option<String>, Query, description = "Customer segment filter")
    ),
    responses(
        (status = 200, description = "Executive KPI report", body = crate::openapi_schemas::ExecutiveKpiReportSchema),
        (status = 400, description = "Invalid query parameters", body = crate::ErrorBody),
        (status = 403, description = "Forbidden", body = crate::ErrorBody)
    )
)]
pub(crate) async fn get_executive_kpis_handler(
    Db(pool): Db,
    Extension(auth): Extension<AuthContext>,
    Query(params): Query<ExecutiveKpiQueryParams>,
) -> Result<impl IntoResponse, ApiError> {
    let today = Utc::now().date_naive();
    let period_end = params.period_end.unwrap_or(today);
    let period_start = params
        .period_start
        .unwrap_or_else(|| period_end - Duration::days(30));

    let customer_segment = CustomerSegmentFilter::parse(params.customer_segment.as_deref())
        .map_err(|err| ApiError::BadRequest(err.to_string()))?;

    // Enforce branch scope for users without all_branches
    let allowed_branch_ids = if auth.all_branches {
        None
    } else {
        if let Some(requested_branch) = params.branch_id {
            if !auth.branch_ids.contains(&requested_branch) {
                return Err(ApiError::Forbidden("branch access denied".to_string()));
            }
        }
        Some(auth.branch_ids.clone())
    };

    let report = get_executive_kpis(
        &pool,
        ExecutiveKpiQuery {
            period_start,
            period_end,
            branch_id: params.branch_id,
            allowed_branch_ids,
            customer_segment,
        },
    )
    .await?;

    Ok((StatusCode::OK, Json(report)))
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::get;
    axum::Router::new().route(
        "/api/v1/analytics/executive-kpis",
        require_permission(get(get_executive_kpis_handler), state, "analytics:read"),
    )
}
