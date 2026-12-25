use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use telcore_core::{
    AuthContext, CpeOwnership, CpeStatus, InventoryItemKind, TraceId, WarehouseKind,
};
use telcore_db::inventory::{
    consume_consumable_stock, create_inventory_item, create_warehouse, list_inventory_items,
    list_serialized_device_history, list_serialized_devices, list_stock_balances,
    list_stock_ledger, list_warehouses, receive_consumable_stock, register_serialized_device,
    transfer_consumable_stock, transition_serialized_device, ConsumeStockInput,
    CreateInventoryItemInput, CreateWarehouseInput, ReceiveStockInput,
    RegisterSerializedDeviceInput, TransferStockInput, TransitionSerializedDeviceInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct WarehousesQuery {
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateWarehouseBody {
    pub code: String,
    pub name: String,
    pub warehouse_kind: WarehouseKind,
    pub branch_id: Option<Uuid>,
    pub technician_user_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateItemBody {
    pub sku: String,
    pub name: String,
    pub item_kind: InventoryItemKind,
    pub category: String,
    pub uom: Option<String>,
    pub standard_unit_cost: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BalancesQuery {
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LedgerQuery {
    pub item_id: Option<Uuid>,
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReceiveStockBody {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransferStockBody {
    pub from_warehouse_id: Uuid,
    pub to_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConsumeStockBody {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub subscription_id: Option<Uuid>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DevicesQuery {
    pub status: Option<String>,
    pub subscription_id: Option<Uuid>,
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RegisterDeviceBody {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub serial_number: String,
    pub mac_address: Option<String>,
    pub ownership: Option<CpeOwnership>,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransitionDeviceBody {
    pub to_status: CpeStatus,
    pub target_warehouse_id: Option<Uuid>,
    pub technician_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub ownership: Option<CpeOwnership>,
    pub notes: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/warehouses",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List warehouses", body = Vec<telcore_db::WarehouseRecord>)
    )
)]
pub(crate) async fn list_warehouses_handler(
    State(state): State<AppState>,
    Query(q): Query<WarehousesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_warehouses(pool, q.kind.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/warehouses",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create warehouse", body = telcore_db::WarehouseRecord)
    )
)]
pub(crate) async fn create_warehouse_handler(
    State(state): State<AppState>,
    Json(body): Json<CreateWarehouseBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreateWarehouseInput {
        code: body.code,
        name: body.name,
        warehouse_kind: body.warehouse_kind,
        branch_id: body.branch_id,
        technician_user_id: body.technician_user_id,
    };
    match create_warehouse(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/items",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List items", body = serde_json::Value)
    )
)]
pub(crate) async fn list_items_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_inventory_items(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/items",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create item", body = serde_json::Value)
    )
)]
pub(crate) async fn create_item_handler(
    State(state): State<AppState>,
    Json(body): Json<CreateItemBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreateInventoryItemInput {
        sku: body.sku,
        name: body.name,
        item_kind: body.item_kind,
        category: body.category,
        uom: body.uom,
        standard_unit_cost: body.standard_unit_cost,
    };
    match create_inventory_item(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/balances",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List balances", body = Vec<telcore_db::StockBalanceRecord>)
    )
)]
pub(crate) async fn list_balances_handler(
    State(state): State<AppState>,
    Query(q): Query<BalancesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_stock_balances(pool, q.warehouse_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/ledger",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List ledger", body = serde_json::Value)
    )
)]
pub(crate) async fn list_ledger_handler(
    State(state): State<AppState>,
    Query(q): Query<LedgerQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_stock_ledger(pool, q.item_id, q.limit.unwrap_or(100)).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/stock/receive",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Receive stock", body = serde_json::Value)
    )
)]
pub(crate) async fn receive_stock_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<ReceiveStockBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = ReceiveStockInput {
        warehouse_id: body.warehouse_id,
        item_id: body.item_id,
        quantity: body.quantity,
        unit_cost: body.unit_cost,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match receive_consumable_stock(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/stock/transfer",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transfer stock", body = serde_json::Value)
    )
)]
pub(crate) async fn transfer_stock_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<TransferStockBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransferStockInput {
        from_warehouse_id: body.from_warehouse_id,
        to_warehouse_id: body.to_warehouse_id,
        item_id: body.item_id,
        quantity: body.quantity,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match transfer_consumable_stock(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/stock/consume",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Consume stock", body = serde_json::Value)
    )
)]
pub(crate) async fn consume_stock_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<ConsumeStockBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = ConsumeStockInput {
        warehouse_id: body.warehouse_id,
        item_id: body.item_id,
        quantity: body.quantity,
        subscription_id: body.subscription_id,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match consume_consumable_stock(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/devices",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List devices", body = Vec<telcore_db::SerializedDeviceRecord>)
    )
)]
pub(crate) async fn list_devices_handler(
    State(state): State<AppState>,
    Query(q): Query<DevicesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_serialized_devices(pool, q.status.as_deref(), q.subscription_id, q.warehouse_id)
        .await
    {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/devices",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Register device", body = serde_json::Value)
    )
)]
pub(crate) async fn register_device_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<RegisterDeviceBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = RegisterSerializedDeviceInput {
        item_id: body.item_id,
        warehouse_id: body.warehouse_id,
        serial_number: body.serial_number,
        mac_address: body.mac_address,
        ownership: body.ownership,
        unit_cost: body.unit_cost,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match register_serialized_device(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/inventory/devices/{id}/transition",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition device", body = serde_json::Value)
    )
)]
pub(crate) async fn transition_device_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(device_id): Path<Uuid>,
    Json(body): Json<TransitionDeviceBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransitionSerializedDeviceInput {
        to_status: body.to_status,
        target_warehouse_id: body.target_warehouse_id,
        technician_id: body.technician_id,
        subscription_id: body.subscription_id,
        ownership: body.ownership,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match transition_serialized_device(pool, device_id, input).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/inventory/devices/{id}/history",
    tag = "Inventory",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "List device history", body = serde_json::Value)
    )
)]
pub(crate) async fn list_device_history_handler(
    State(state): State<AppState>,
    Path(device_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_serialized_device_history(pool, device_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/inventory/warehouses",
            require_permission(get(list_warehouses_handler), state, "inventory:read").merge(
                require_permission(post(create_warehouse_handler), state, "inventory:write"),
            ),
        )
        .route(
            "/api/v1/inventory/items",
            require_permission(get(list_items_handler), state, "inventory:read").merge(
                require_permission(post(create_item_handler), state, "inventory:write"),
            ),
        )
        .route(
            "/api/v1/inventory/balances",
            require_permission(get(list_balances_handler), state, "inventory:read"),
        )
        .route(
            "/api/v1/inventory/ledger",
            require_permission(get(list_ledger_handler), state, "inventory:read"),
        )
        .route(
            "/api/v1/inventory/stock/receive",
            require_permission(post(receive_stock_handler), state, "inventory:write"),
        )
        .route(
            "/api/v1/inventory/stock/transfer",
            require_permission(post(transfer_stock_handler), state, "inventory:write"),
        )
        .route(
            "/api/v1/inventory/stock/consume",
            require_permission(post(consume_stock_handler), state, "inventory:write"),
        )
        .route(
            "/api/v1/inventory/devices",
            require_permission(get(list_devices_handler), state, "inventory:read").merge(
                require_permission(post(register_device_handler), state, "inventory:write"),
            ),
        )
        .route(
            "/api/v1/inventory/devices/{id}/transition",
            require_permission(post(transition_device_handler), state, "inventory:write"),
        )
        .route(
            "/api/v1/inventory/devices/{id}/history",
            require_permission(get(list_device_history_handler), state, "inventory:read"),
        )
}
