use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use telcore_core::{AuthContext, CpeOwnership, DismantleStatus, PrStatus, TraceId};
use telcore_db::procurement::{
    create_purchase_order_from_pr, create_purchase_request, list_dismantle_orders,
    list_goods_receipts, list_purchase_orders, list_purchase_requests, record_goods_receipt,
    transition_dismantle_order, transition_purchase_request, CreatePurchaseOrderInput,
    CreatePurchaseRequestInput, GoodsReceiptSerialInput, RecordGoodsReceiptInput,
    TransitionDismantleOrderInput, TransitionPurchaseRequestInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct StatusQuery {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePrBody {
    pub branch_id: Option<Uuid>,
    pub target_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub requested_qty: Decimal,
    pub estimated_unit_cost: Option<Decimal>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransitionPrBody {
    pub to_status: PrStatus,
    pub rejection_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePoBody {
    pub purchase_request_id: Uuid,
    pub vendor_name: String,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GoodsReceiptsQuery {
    pub purchase_order_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RecordGrBody {
    pub purchase_order_id: Uuid,
    pub received_qty: Decimal,
    pub ownership: Option<CpeOwnership>,
    #[serde(default)]
    pub serials: Vec<GoodsReceiptSerialInput>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DismantleQuery {
    pub subscription_id: Option<Uuid>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransitionDismantleBody {
    pub to_status: DismantleStatus,
    pub assigned_technician_id: Option<Uuid>,
    pub return_warehouse_id: Option<Uuid>,
    pub replacement_penalty_amount: Option<Decimal>,
    pub notes: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/procurement/purchase-requests",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List purchase requests", body = serde_json::Value)
    )
)]
pub(crate) async fn list_purchase_requests_handler(
    State(state): State<AppState>,
    Query(q): Query<StatusQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_purchase_requests(pool, q.status.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/purchase-requests",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create purchase request", body = telcore_db::PurchaseRequestRecord)
    )
)]
pub(crate) async fn create_purchase_request_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<CreatePrBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreatePurchaseRequestInput {
        branch_id: body.branch_id,
        target_warehouse_id: body.target_warehouse_id,
        item_id: body.item_id,
        requested_qty: body.requested_qty,
        estimated_unit_cost: body.estimated_unit_cost,
        notes: body.notes,
        requested_by: Some(auth.user_id),
    };
    match create_purchase_request(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/purchase-requests/{id}/transition",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition purchase request", body = serde_json::Value)
    )
)]
pub(crate) async fn transition_purchase_request_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(pr_id): Path<Uuid>,
    Json(body): Json<TransitionPrBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransitionPurchaseRequestInput {
        to_status: body.to_status,
        actor_id: Some(auth.user_id),
        rejection_reason: body.rejection_reason,
    };
    match transition_purchase_request(pool, pr_id, input).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/procurement/purchase-orders",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List purchase orders", body = Vec<telcore_db::PurchaseOrderRecord>)
    )
)]
pub(crate) async fn list_purchase_orders_handler(
    State(state): State<AppState>,
    Query(q): Query<StatusQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_purchase_orders(pool, q.status.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/purchase-orders",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create purchase order", body = serde_json::Value)
    )
)]
pub(crate) async fn create_purchase_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<CreatePoBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreatePurchaseOrderInput {
        purchase_request_id: body.purchase_request_id,
        vendor_name: body.vendor_name,
        unit_cost: body.unit_cost,
        notes: body.notes,
        issued_by: Some(auth.user_id),
    };
    match create_purchase_order_from_pr(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/procurement/goods-receipts",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List goods receipts", body = serde_json::Value)
    )
)]
pub(crate) async fn list_goods_receipts_handler(
    State(state): State<AppState>,
    Query(q): Query<GoodsReceiptsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_goods_receipts(pool, q.purchase_order_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/procurement/goods-receipts",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Record goods receipt", body = serde_json::Value)
    )
)]
pub(crate) async fn record_goods_receipt_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<RecordGrBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = RecordGoodsReceiptInput {
        purchase_order_id: body.purchase_order_id,
        received_qty: body.received_qty,
        ownership: body.ownership,
        serials: body.serials,
        notes: body.notes,
        received_by: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match record_goods_receipt(pool, input).await {
        Ok(outcome) => (StatusCode::CREATED, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/dismantle-orders",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List dismantle orders", body = serde_json::Value)
    )
)]
pub(crate) async fn list_dismantle_orders_handler(
    State(state): State<AppState>,
    Query(q): Query<DismantleQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_dismantle_orders(pool, q.subscription_id, q.status.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/dismantle-orders/{id}/transition",
    tag = "Inventory & Procurement",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition dismantle order", body = serde_json::Value)
    )
)]
pub(crate) async fn transition_dismantle_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(order_id): Path<Uuid>,
    Json(body): Json<TransitionDismantleBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransitionDismantleOrderInput {
        to_status: body.to_status,
        assigned_technician_id: body.assigned_technician_id,
        return_warehouse_id: body.return_warehouse_id,
        replacement_penalty_amount: body.replacement_penalty_amount,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match transition_dismantle_order(pool, order_id, input).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/procurement/purchase-requests",
            require_permission(
                get(list_purchase_requests_handler),
                state,
                "procurement:read",
            )
            .merge(require_permission(
                post(create_purchase_request_handler),
                state,
                "procurement:write",
            )),
        )
        .route(
            "/api/v1/procurement/purchase-requests/{id}/transition",
            require_permission(
                post(transition_purchase_request_handler),
                state,
                "procurement:write",
            ),
        )
        .route(
            "/api/v1/procurement/purchase-orders",
            require_permission(get(list_purchase_orders_handler), state, "procurement:read").merge(
                require_permission(
                    post(create_purchase_order_handler),
                    state,
                    "procurement:write",
                ),
            ),
        )
        .route(
            "/api/v1/procurement/goods-receipts",
            require_permission(get(list_goods_receipts_handler), state, "procurement:read").merge(
                require_permission(
                    post(record_goods_receipt_handler),
                    state,
                    "procurement:write",
                ),
            ),
        )
        .route(
            "/api/v1/inventory/dismantle-orders",
            require_permission(
                get(list_dismantle_orders_handler),
                state,
                "procurement:read",
            ),
        )
        .route(
            "/api/v1/inventory/dismantle-orders/{id}/transition",
            require_permission(
                post(transition_dismantle_order_handler),
                state,
                "procurement:write",
            ),
        )
}
