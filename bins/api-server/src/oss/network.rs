use crate::error::{ApiError, Db};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use telcore_db::oss::network::{
    allocate_ipam, assign_odp_port, create_device, create_ipam_prefix, create_odc, create_odp,
    create_olt_pon_port, create_pop, list_devices, list_ipam_allocations, list_ipam_prefixes,
    list_odcs, list_odp_assignments, list_odps, list_olt_pon_ports, list_pops,
    release_ipam_allocation, release_odp_assignment, AllocateIpamInput, AssignOdpPortInput,
    CreateDeviceInput, CreateIpamPrefixInput, CreateOdcInput, CreateOdpInput,
    CreateOltPonPortInput, CreatePopInput,
};
use uuid::Uuid;

use crate::AppState;

#[utoipa::path(
    get,
    path = "/api/v1/network/pops",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List network POPs", body = Vec<crate::openapi_schemas::NetworkPopSchema>)
    )
)]
pub(crate) async fn list_pops_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_pops(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/pops",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create network POP", body = crate::openapi_schemas::NetworkPopSchema)
    )
)]
pub(crate) async fn create_pop_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreatePopInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_pop(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/network/devices",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List network devices", body = Vec<crate::openapi_schemas::NetworkDeviceSchema>)
    )
)]
pub(crate) async fn list_devices_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_devices(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/devices",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create network device", body = crate::openapi_schemas::NetworkDeviceSchema)
    )
)]
pub(crate) async fn create_device_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreateDeviceInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_device(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/network/pon-ports",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List OLT PON ports", body = serde_json::Value)
    )
)]
pub(crate) async fn list_pon_ports_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_olt_pon_ports(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/pon-ports",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create OLT PON port", body = serde_json::Value)
    )
)]
pub(crate) async fn create_pon_port_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreateOltPonPortInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_olt_pon_port(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/network/odcs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List ODC cabinets", body = Vec<crate::openapi_schemas::OdcCabinetSchema>)
    )
)]
pub(crate) async fn list_odcs_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_odcs(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/odcs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create ODC cabinet", body = crate::openapi_schemas::OdcCabinetSchema)
    )
)]
pub(crate) async fn create_odc_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreateOdcInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_odc(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/network/odps",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List ODP boxes", body = Vec<crate::openapi_schemas::OdpBoxSchema>)
    )
)]
pub(crate) async fn list_odps_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_odps(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/odps",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create ODP box", body = crate::openapi_schemas::OdpBoxSchema)
    )
)]
pub(crate) async fn create_odp_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreateOdpInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_odp(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/network/odp-assignments",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List ODP port assignments", body = serde_json::Value)
    )
)]
pub(crate) async fn list_odp_assignments_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_odp_assignments(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/odp-assignments",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Assign ODP port to subscription", body = serde_json::Value)
    )
)]
pub(crate) async fn assign_odp_port_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: AssignOdpPortInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match assign_odp_port(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/network/odp-assignments/{id}/release",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Assignment UUID")),
    responses(
        (status = 200, description = "Release ODP assignment", body = serde_json::Value)
    )
)]
pub(crate) async fn release_odp_assignment_handler(
    Db(ref pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match release_odp_assignment(pool, id).await {
        Ok(item) => Ok((StatusCode::OK, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ipam/prefixes",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List IPAM prefixes", body = Vec<crate::openapi_schemas::IpamPrefixSchema>)
    )
)]
pub(crate) async fn list_ipam_prefixes_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_ipam_prefixes(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ipam/prefixes",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create IPAM prefix", body = crate::openapi_schemas::IpamPrefixSchema)
    )
)]
pub(crate) async fn create_ipam_prefix_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: CreateIpamPrefixInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match create_ipam_prefix(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ipam/allocations",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List IPAM allocations", body = Vec<crate::openapi_schemas::IpamAllocationSchema>)
    )
)]
pub(crate) async fn list_ipam_allocations_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match list_ipam_allocations(pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ipam/allocations",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Allocate IPAM address/prefix", body = crate::openapi_schemas::IpamAllocationSchema)
    )
)]
pub(crate) async fn allocate_ipam_handler(
    Db(ref pool): Db,
    Json(raw_body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let body: AllocateIpamInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => return Err(ApiError::UnprocessableEntity(err.to_string())),
    };

    match allocate_ipam(pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ipam/allocations/{id}/release",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Allocation UUID")),
    responses(
        (status = 200, description = "Release IPAM allocation", body = serde_json::Value)
    )
)]
pub(crate) async fn release_ipam_allocation_handler(
    Db(ref pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match release_ipam_allocation(pool, id).await {
        Ok(item) => Ok((StatusCode::OK, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/network/pops",
            require_permission(get(list_pops_handler), state, "network:read").merge(
                require_permission(post(create_pop_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/devices",
            require_permission(get(list_devices_handler), state, "network:read").merge(
                require_permission(post(create_device_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/pon-ports",
            require_permission(get(list_pon_ports_handler), state, "network:read").merge(
                require_permission(post(create_pon_port_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/odcs",
            require_permission(get(list_odcs_handler), state, "network:read").merge(
                require_permission(post(create_odc_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/odps",
            require_permission(get(list_odps_handler), state, "network:read").merge(
                require_permission(post(create_odp_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/odp-assignments",
            require_permission(get(list_odp_assignments_handler), state, "network:read").merge(
                require_permission(post(assign_odp_port_handler), state, "network:write"),
            ),
        )
        .route(
            "/api/v1/network/odp-assignments/{id}/release",
            require_permission(post(release_odp_assignment_handler), state, "network:write"),
        )
        .route(
            "/api/v1/ipam/prefixes",
            require_permission(get(list_ipam_prefixes_handler), state, "ipam:read").merge(
                require_permission(post(create_ipam_prefix_handler), state, "ipam:write"),
            ),
        )
        .route(
            "/api/v1/ipam/allocations",
            require_permission(get(list_ipam_allocations_handler), state, "ipam:read").merge(
                require_permission(post(allocate_ipam_handler), state, "ipam:write"),
            ),
        )
        .route(
            "/api/v1/ipam/allocations/{id}/release",
            require_permission(post(release_ipam_allocation_handler), state, "ipam:write"),
        )
}
