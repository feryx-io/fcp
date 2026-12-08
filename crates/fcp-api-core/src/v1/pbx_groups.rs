//! A tenant's hunt groups and pickup groups
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9c). A hunt group is a number in
//! the tenant's dial plan, so it is refused when its number is already
//! something else's; a pickup group's members are in no other of the
//! tenant's pickup groups. A call manager reads them every
//! `[pbx] groups_sync_secs`.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::pbx_groups::{HuntGroupRecord, PbxGroupStore, PickupGroupRecord};
use fcp_core::permissions::Permission;
use fcp_core::TenantId;
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn store(state: &ApiState) -> Result<&Arc<dyn PbxGroupStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.pbx_group_store())
        .ok_or_else(|| ApiError::Internal("Group store not configured".to_string()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn blank(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn members(v: Vec<String>) -> Vec<String> {
    v.into_iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect()
}

async fn announce(state: &ApiState, entity: &str, id: &str, tenant: TenantId) {
    let _ = state
        .event_bus
        .publish(PlatformEvent::System(SystemEvent::ConfigChanged {
            entity_type: entity.to_string(),
            entity_id: id.to_string(),
            tenant_id: tenant,
            timestamp: SystemTime::now(),
        }))
        .await;
}

// ─── Hunt groups ─────────────────────────────────────────────────────────

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HuntGroupResponse {
    pub id: String,
    pub tenant_id: String,
    pub extension: String,
    pub name: String,
    /// `simultaneous`, `sequential`, `round_robin` or `random`.
    pub strategy: String,
    pub members: Vec<String>,
    pub ring_timeout_secs: u32,
    pub total_timeout_secs: u32,
    pub no_answer_destination: Option<String>,
    pub skip_busy: bool,
    pub enabled: bool,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<HuntGroupRecord> for HuntGroupResponse {
    fn from(g: HuntGroupRecord) -> Self {
        Self {
            id: g.id,
            tenant_id: g.tenant_id.to_string(),
            extension: g.extension,
            name: g.name,
            strategy: g.strategy,
            members: g.members,
            ring_timeout_secs: g.ring_timeout_secs,
            total_timeout_secs: g.total_timeout_secs,
            no_answer_destination: g.no_answer_destination,
            skip_busy: g.skip_busy,
            enabled: g.enabled,
            created_at: secs(g.created_at),
            updated_at: secs(g.updated_at),
        }
    }
}

/// What a hunt group is written as; a `PUT` replaces it whole.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HuntGroupRequest {
    pub extension: String,
    pub name: String,
    /// `simultaneous` when unset.
    #[serde(default)]
    pub strategy: Option<String>,
    #[serde(default)]
    pub members: Vec<String>,
    /// 20 when unset.
    #[serde(default)]
    pub ring_timeout_secs: Option<u32>,
    /// 30 when unset.
    #[serde(default)]
    pub total_timeout_secs: Option<u32>,
    #[serde(default)]
    pub no_answer_destination: Option<String>,
    #[serde(default)]
    pub skip_busy: bool,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

fn apply_hunt(g: &mut HuntGroupRecord, req: HuntGroupRequest) -> Result<(), ApiError> {
    g.extension = req.extension.trim().to_string();
    g.name = req.name.trim().to_string();
    g.strategy = blank(req.strategy).unwrap_or_else(|| "simultaneous".to_string());
    g.members = members(req.members);
    g.ring_timeout_secs = req.ring_timeout_secs.unwrap_or(20);
    g.total_timeout_secs = req.total_timeout_secs.unwrap_or(30);
    g.no_answer_destination = blank(req.no_answer_destination);
    g.skip_busy = req.skip_busy;
    g.enabled = req.enabled;
    g.validate().map_err(ApiError::BadRequest)
}

/// Why `group`'s number is not free in its tenant, if it is not.
pub(crate) async fn hunt_clash(
    storage: &fcp_core::DynStorage,
    group: &HuntGroupRecord,
    existing: bool,
) -> Result<Option<String>, ApiError> {
    crate::v1::numbers::taken(
        storage,
        &group.tenant_id,
        std::slice::from_ref(&group.extension),
        crate::v1::numbers::Owner::HuntGroup(existing.then_some(group.id.as_str())),
    )
    .await
}

async fn owned_hunt(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<HuntGroupRecord, ApiError> {
    store(state)?
        .get_hunt_group(tenant, id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Hunt group {id} not found")))
}

fn storage(state: &ApiState) -> Result<&fcp_core::DynStorage, ApiError> {
    state
        .storage
        .as_deref()
        .ok_or_else(|| ApiError::Internal("Storage not configured".to_string()))
}

/// GET /api/v1/hunt-groups
#[utoipa::path(
    get,
    path = "/api/v1/hunt-groups",
    tag = "pbx",
    operation_id = "hunt_groups_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<HuntGroupResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_hunt_groups(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::ExtensionRead, state.deployment_mode)?;
    let groups = store(&state)?
        .list_hunt_groups(&tenant.0)
        .await
        .map_err(internal)?;
    Ok(Json(crate::page::paginate(
        groups
            .into_iter()
            .map(HuntGroupResponse::from)
            .collect::<Vec<_>>(),
        &page,
        crate::page::Order::Ascending,
        |r| format!("{:08}/{}/{}", r.extension.len(), r.extension, r.id),
    )?))
}

/// GET /api/v1/hunt-groups/:id
#[utoipa::path(
    get,
    path = "/api/v1/hunt-groups/{id}",
    tag = "pbx",
    operation_id = "hunt_groups_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = HuntGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_hunt_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::ExtensionRead, state.deployment_mode)?;
    Ok(Json(HuntGroupResponse::from(
        owned_hunt(&state, &tenant.0, &id).await?,
    )))
}

/// POST /api/v1/hunt-groups — 409 when its number is taken.
#[utoipa::path(
    post,
    path = "/api/v1/hunt-groups",
    tag = "pbx",
    operation_id = "hunt_groups_create",
    request_body = HuntGroupRequest,
    responses(
        (status = 201, description = "OK", body = HuntGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_hunt_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<HuntGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let mut group = HuntGroupRecord::new(tenant.0, "", "");
    apply_hunt(&mut group, req)?;
    if let Some(why) = hunt_clash(storage(&state)?, &group, false).await? {
        return Err(ApiError::Conflict(format!("{why} already")));
    }
    store(&state)?
        .put_hunt_group(&group)
        .await
        .map_err(internal)?;
    announce(&state, "hunt_group", &group.id, group.tenant_id).await;
    Ok((StatusCode::CREATED, Json(HuntGroupResponse::from(group))))
}

/// PUT /api/v1/hunt-groups/:id — the whole group, replaced.
#[utoipa::path(
    put,
    path = "/api/v1/hunt-groups/{id}",
    tag = "pbx",
    operation_id = "hunt_groups_update",
    params(("id" = String, Path)),
    request_body = HuntGroupRequest,
    responses(
        (status = 200, description = "OK", body = HuntGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_hunt_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<HuntGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let mut group = owned_hunt(&state, &tenant.0, &id).await?;
    apply_hunt(&mut group, req)?;
    group.updated_at = SystemTime::now();
    if let Some(why) = hunt_clash(storage(&state)?, &group, true).await? {
        return Err(ApiError::Conflict(format!("{why} already")));
    }
    store(&state)?
        .put_hunt_group(&group)
        .await
        .map_err(internal)?;
    announce(&state, "hunt_group", &group.id, group.tenant_id).await;
    Ok(Json(HuntGroupResponse::from(group)))
}

/// DELETE /api/v1/hunt-groups/:id
#[utoipa::path(
    delete,
    path = "/api/v1/hunt-groups/{id}",
    tag = "pbx",
    operation_id = "hunt_groups_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_hunt_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let group = owned_hunt(&state, &tenant.0, &id).await?;
    store(&state)?
        .delete_hunt_group(&tenant.0, &id)
        .await
        .map_err(internal)?;
    announce(&state, "hunt_group", &group.id, group.tenant_id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ─── Pickup groups ───────────────────────────────────────────────────────

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PickupGroupResponse {
    pub id: String,
    pub tenant_id: String,
    pub name: String,
    pub members: Vec<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<PickupGroupRecord> for PickupGroupResponse {
    fn from(g: PickupGroupRecord) -> Self {
        Self {
            id: g.id,
            tenant_id: g.tenant_id.to_string(),
            name: g.name,
            members: g.members,
            created_at: secs(g.created_at),
            updated_at: secs(g.updated_at),
        }
    }
}

/// What a pickup group is written as; a `PUT` replaces it whole.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PickupGroupRequest {
    pub name: String,
    #[serde(default)]
    pub members: Vec<String>,
}

/// Why `group` cannot be kept beside the tenant's others: a name taken, or
/// a member already in another group.
pub(crate) fn pickup_clash(
    group: &PickupGroupRecord,
    others: &[PickupGroupRecord],
) -> Option<String> {
    if let Some(o) = others
        .iter()
        .find(|o| o.id != group.id && o.name.eq_ignore_ascii_case(&group.name))
    {
        return Some(format!("a pickup group is called {:?} already", o.name));
    }
    fcp_core::pbx_groups::pickup_overlap(group, others)
        .map(|(m, other)| format!("{m} is in the pickup group {other:?} already"))
}

async fn owned_pickup(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<PickupGroupRecord, ApiError> {
    store(state)?
        .get_pickup_group(tenant, id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Pickup group {id} not found")))
}

async fn save_pickup(state: &ApiState, group: &PickupGroupRecord) -> Result<(), ApiError> {
    group.validate().map_err(ApiError::BadRequest)?;
    let others = store(state)?
        .list_pickup_groups(&group.tenant_id)
        .await
        .map_err(internal)?;
    if let Some(why) = pickup_clash(group, &others) {
        return Err(ApiError::Conflict(why));
    }
    store(state)?
        .put_pickup_group(group)
        .await
        .map_err(internal)?;
    announce(state, "pickup_group", &group.id, group.tenant_id).await;
    Ok(())
}

/// GET /api/v1/pickup-groups
#[utoipa::path(
    get,
    path = "/api/v1/pickup-groups",
    tag = "pbx",
    operation_id = "pickup_groups_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PickupGroupResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_pickup_groups(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::ExtensionRead, state.deployment_mode)?;
    let groups = store(&state)?
        .list_pickup_groups(&tenant.0)
        .await
        .map_err(internal)?;
    Ok(Json(crate::page::paginate(
        groups
            .into_iter()
            .map(PickupGroupResponse::from)
            .collect::<Vec<_>>(),
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name.to_lowercase(), r.id),
    )?))
}

/// GET /api/v1/pickup-groups/:id
#[utoipa::path(
    get,
    path = "/api/v1/pickup-groups/{id}",
    tag = "pbx",
    operation_id = "pickup_groups_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PickupGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_pickup_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::ExtensionRead, state.deployment_mode)?;
    Ok(Json(PickupGroupResponse::from(
        owned_pickup(&state, &tenant.0, &id).await?,
    )))
}

/// POST /api/v1/pickup-groups — 409 when its name is taken or a member is
/// in another group.
#[utoipa::path(
    post,
    path = "/api/v1/pickup-groups",
    tag = "pbx",
    operation_id = "pickup_groups_create",
    request_body = PickupGroupRequest,
    responses(
        (status = 201, description = "OK", body = PickupGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_pickup_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<PickupGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let mut group = PickupGroupRecord::new(tenant.0, req.name.trim());
    group.members = members(req.members);
    save_pickup(&state, &group).await?;
    Ok((StatusCode::CREATED, Json(PickupGroupResponse::from(group))))
}

/// PUT /api/v1/pickup-groups/:id — the whole group, replaced.
#[utoipa::path(
    put,
    path = "/api/v1/pickup-groups/{id}",
    tag = "pbx",
    operation_id = "pickup_groups_update",
    params(("id" = String, Path)),
    request_body = PickupGroupRequest,
    responses(
        (status = 200, description = "OK", body = PickupGroupResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_pickup_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<PickupGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let mut group = owned_pickup(&state, &tenant.0, &id).await?;
    group.name = req.name.trim().to_string();
    group.members = members(req.members);
    group.updated_at = SystemTime::now();
    save_pickup(&state, &group).await?;
    Ok(Json(PickupGroupResponse::from(group)))
}

/// DELETE /api/v1/pickup-groups/:id
#[utoipa::path(
    delete,
    path = "/api/v1/pickup-groups/{id}",
    tag = "pbx",
    operation_id = "pickup_groups_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_pickup_group(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::ExtensionManage,
        state.deployment_mode,
    )?;
    let group = owned_pickup(&state, &tenant.0, &id).await?;
    store(&state)?
        .delete_pickup_group(&tenant.0, &id)
        .await
        .map_err(internal)?;
    announce(&state, "pickup_group", &group.id, group.tenant_id).await;
    Ok(StatusCode::NO_CONTENT)
}
