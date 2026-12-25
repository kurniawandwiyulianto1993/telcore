use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::inventory_advanced::{
    create_rma_ticket, evaluate_and_dispatch_reorder_alerts, finalize_barcode_stock_opname,
    list_reorder_alerts, list_vendor_price_history, register_device_warranty, review_vendor_bill,
    submit_vendor_bill_and_three_way_match, transition_rma_ticket, upsert_reorder_policy,
    CreateRmaTicketInput, FinalizeStockOpnameInput, RegisterWarrantyInput,
    StockOpnameScanLineInput, SubmitVendorBillInput, TransitionRmaInput, UpsertReorderPolicyInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct SubmitVendorBillBody {
    pub bill_number: String,
    pub purchase_order_id: Uuid,
    pub billed_qty: Decimal,
    pub billed_unit_cost: Decimal,
    pub price_tolerance_percent: Option<Decimal>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReviewVendorBillBody {
    pub approve: bool,
    pub review_notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct VendorPriceHistoryQuery {
    pub item_id: Option<Uuid>,
    pub vendor_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RegisterWarrantyBody {
    pub warranty_start_date: NaiveDate,
    pub warranty_end_date: NaiveDate,
    pub manufacturer_name: String,
    pub distributor_name: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateRmaBody {
    pub serialized_device_id: Uuid,
    pub distributor_name: Option<String>,
    pub fault_description: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransitionRmaBody {
    pub to_status: String,
    pub replacement_serial_number: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertReorderPolicyBody {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub min_stock_qty: Decimal,
    pub reorder_qty: Decimal,
    pub notify_channel: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReorderAlertsQuery {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct FinalizeStockOpnameBody {
    pub warehouse_id: Uuid,
    pub notes: Option<String>,
    pub lines: Vec<StockOpnameScanLineInput>,
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/vendor-bills",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Submit vendor bill", body = serde_json::Value)
    )
)]
pub(crate) async fn submit_vendor_bill_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<SubmitVendorBillBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = SubmitVendorBillInput {
        bill_number: body.bill_number,
        purchase_order_id: body.purchase_order_id,
        billed_qty: body.billed_qty,
        billed_unit_cost: body.billed_unit_cost,
        price_tolerance_percent: body.price_tolerance_percent,
        submitted_by: Some(auth.user_id),
    };
    match submit_vendor_bill_and_three_way_match(pool, input).await {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/vendor-bills/{id}/review",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Review vendor bill", body = serde_json::Value)
    )
)]
pub(crate) async fn review_vendor_bill_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<Uuid>,
    Json(body): Json<ReviewVendorBillBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match review_vendor_bill(
        pool,
        id,
        body.approve,
        Some(auth.user_id),
        body.review_notes.as_deref(),
    )
    .await
    {
        Ok(rec) => (StatusCode::OK, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/procurement/vendor-price-history",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List vendor price history", body = serde_json::Value)
    )
)]
pub(crate) async fn list_vendor_price_history_handler(
    State(state): State<AppState>,
    Query(q): Query<VendorPriceHistoryQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_vendor_price_history(pool, q.item_id, q.vendor_name.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/devices/{id}/warranty",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Register device warranty", body = serde_json::Value)
    )
)]
pub(crate) async fn register_device_warranty_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<RegisterWarrantyBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = RegisterWarrantyInput {
        warranty_start_date: body.warranty_start_date,
        warranty_end_date: body.warranty_end_date,
        manufacturer_name: body.manufacturer_name,
        distributor_name: body.distributor_name,
    };
    match register_device_warranty(pool, id, input).await {
        Ok(rec) => (StatusCode::OK, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/rma",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create rma ticket", body = serde_json::Value)
    )
)]
pub(crate) async fn create_rma_ticket_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<CreateRmaBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreateRmaTicketInput {
        serialized_device_id: body.serialized_device_id,
        distributor_name: body.distributor_name,
        fault_description: body.fault_description,
        created_by: Some(auth.user_id),
    };
    match create_rma_ticket(pool, input).await {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/rma/{id}/transition",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition rma ticket", body = serde_json::Value)
    )
)]
pub(crate) async fn transition_rma_ticket_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<TransitionRmaBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransitionRmaInput {
        to_status: body.to_status,
        replacement_serial_number: body.replacement_serial_number,
        notes: body.notes,
    };
    match transition_rma_ticket(pool, id, input).await {
        Ok(rec) => (StatusCode::OK, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/reorder-policies",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert reorder policy", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_reorder_policy_handler(
    State(state): State<AppState>,
    Json(body): Json<UpsertReorderPolicyBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = UpsertReorderPolicyInput {
        warehouse_id: body.warehouse_id,
        item_id: body.item_id,
        min_stock_qty: body.min_stock_qty,
        reorder_qty: body.reorder_qty,
        notify_channel: body.notify_channel,
    };
    match upsert_reorder_policy(pool, input).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/reorder-alerts/evaluate",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Evaluate reorder alerts", body = serde_json::Value)
    )
)]
pub(crate) async fn evaluate_reorder_alerts_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let trace_id = trace_id.as_str().to_string();
    match evaluate_and_dispatch_reorder_alerts(pool, &trace_id).await {
        Ok(alerts) => (StatusCode::OK, Json(alerts)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/reorder-alerts",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List reorder alerts", body = serde_json::Value)
    )
)]
pub(crate) async fn list_reorder_alerts_handler(
    State(state): State<AppState>,
    Query(q): Query<ReorderAlertsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_reorder_alerts(pool, q.status.as_deref()).await {
        Ok(alerts) => (StatusCode::OK, Json(alerts)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/stock-opname",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Finalize stock opname", body = serde_json::Value)
    )
)]
pub(crate) async fn finalize_stock_opname_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<FinalizeStockOpnameBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = FinalizeStockOpnameInput {
        warehouse_id: body.warehouse_id,
        notes: body.notes,
        performed_by: Some(auth.user_id),
        lines: body.lines,
    };
    match finalize_barcode_stock_opname(pool, input).await {
        Ok(session) => (StatusCode::CREATED, Json(session)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/procurement/vendor-bills",
            require_permission(post(submit_vendor_bill_handler), state, "procurement:write"),
        )
        .route(
            "/api/v1/procurement/vendor-bills/{id}/review",
            require_permission(post(review_vendor_bill_handler), state, "procurement:write"),
        )
        .route(
            "/api/v1/procurement/vendor-price-history",
            require_permission(
                get(list_vendor_price_history_handler),
                state,
                "procurement:read",
            ),
        )
        .route(
            "/api/v1/inventory/devices/{id}/warranty",
            require_permission(
                post(register_device_warranty_handler),
                state,
                "inventory:write",
            ),
        )
        .route(
            "/api/v1/inventory/rma",
            require_permission(post(create_rma_ticket_handler), state, "inventory:write"),
        )
        .route(
            "/api/v1/inventory/rma/{id}/transition",
            require_permission(
                post(transition_rma_ticket_handler),
                state,
                "inventory:write",
            ),
        )
        .route(
            "/api/v1/inventory/reorder-policies",
            require_permission(
                post(upsert_reorder_policy_handler),
                state,
                "inventory:write",
            ),
        )
        .route(
            "/api/v1/inventory/reorder-alerts/evaluate",
            require_permission(
                post(evaluate_reorder_alerts_handler),
                state,
                "inventory:write",
            ),
        )
        .route(
            "/api/v1/inventory/reorder-alerts",
            require_permission(get(list_reorder_alerts_handler), state, "inventory:read"),
        )
        .route(
            "/api/v1/inventory/stock-opname",
            require_permission(
                post(finalize_stock_opname_handler),
                state,
                "inventory:write",
            ),
        )
}
