//! Config template management API endpoints.

use crate::{auth::AuthIdentity, error::ApiError, state::ApiState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::config_template::{ConfigTemplate, PhoneVendor};
use fcp_core::permissions::Permission;
use fcp_core::storage::DeviceStore;
use fcp_core::ConfigTemplateId;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::time::SystemTime;
use tracing::info;

/// Helper macro to get storage or return error.
macro_rules! require_storage {
    ($state:expr) => {
        $state.storage.as_ref().ok_or_else(|| {
            ApiError::NotFound("Storage is required but not configured".to_string())
        })?
    };
}

/// Helper to get config template store or return error.
fn require_template_store(
    storage: &fcp_core::DynStorage,
) -> Result<&std::sync::Arc<dyn fcp_core::storage::ConfigTemplateStore>, ApiError> {
    storage
        .config_template_store()
        .ok_or_else(|| ApiError::Internal("Config template store not configured".to_string()))
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// A body whose syntax is refused names the line (`docs/PROVISIONING.md` §5).
fn checked_body(body: &str) -> Result<(), ApiError> {
    fcp_core::config_template::check_template(body)
        .map_err(|e| ApiError::BadRequest(format!("template_body: {e}")))
}

/// Config template response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConfigTemplateResponse {
    pub id: String,
    /// Unset for a platform template (`docs/PHONE_MODELS.md` §3.4).
    pub tenant_id: Option<String>,
    /// The platform's, offered to every tenant: read-only to a tenant,
    /// which copies it to change it.
    pub platform: bool,
    /// For a tenant's copy, the platform template it stands in for.
    /// Deleting the copy restores the platform's.
    pub overrides: Option<String>,
    /// For a platform template seeded from a built-in starter, its vendor.
    pub builtin: Option<String>,
    pub name: String,
    pub vendor: String,
    pub model_pattern: Option<String>,
    pub template_body: String,
    pub description: Option<String>,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: SystemTime,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: SystemTime,
}

impl From<ConfigTemplate> for ConfigTemplateResponse {
    fn from(t: ConfigTemplate) -> Self {
        Self {
            id: t.id.to_string(),
            platform: t.tenant_id.is_none(),
            tenant_id: t.tenant_id.map(|t| t.to_string()),
            overrides: t.overrides.map(|o| o.to_string()),
            builtin: t.builtin,
            name: t.name,
            vendor: t.vendor.to_string(),
            model_pattern: t.model_pattern,
            template_body: t.template_body,
            description: t.description,
            created_at: t.created_at,
            updated_at: t.updated_at,
        }
    }
}

/// Create config template request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateConfigTemplateRequest {
    pub name: String,
    pub vendor: String,
    pub model_pattern: Option<String>,
    pub template_body: String,
    pub description: Option<String>,
}

/// Update config template request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateConfigTemplateRequest {
    pub name: Option<String>,
    pub vendor: Option<String>,
    pub model_pattern: Option<String>,
    pub template_body: Option<String>,
    pub description: Option<String>,
}

/// List config templates for the authenticated tenant.
#[utoipa::path(
    get,
    path = "/api/v1/config-templates",
    tag = "config_templates",
    operation_id = "config_templates_list_config_templates",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<ConfigTemplateResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_config_templates(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceRead, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    // Its own, then the platform's it has not copied.
    let templates = template_store
        .templates_for_tenant(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?;

    let response: Vec<ConfigTemplateResponse> = templates.into_iter().map(Into::into).collect();

    info!("Listed {} config templates", response.len());
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name, r.id),
    )?))
}

/// Get a config template by ID.
#[utoipa::path(
    get,
    path = "/api/v1/config-templates/{id}",
    tag = "config_templates",
    operation_id = "config_templates_get_config_template",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_config_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<ConfigTemplateResponse>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceRead, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    let id = ConfigTemplateId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;

    let template = template_store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Config template {} not found", id)))?;

    if !template.visible_to(&tenant.0) {
        return Err(ApiError::NotFound(format!(
            "Config template {} not found",
            id
        )));
    }

    Ok(Json(template.into()))
}

/// Create a new config template.
#[utoipa::path(
    post,
    path = "/api/v1/config-templates",
    tag = "config_templates",
    operation_id = "config_templates_create_config_template",
    request_body = CreateConfigTemplateRequest,
    responses(
        (status = 201, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_config_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<CreateConfigTemplateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceCreate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    let vendor: PhoneVendor = req
        .vendor
        .parse()
        .map_err(|e: String| ApiError::BadRequest(e))?;
    checked_body(&req.template_body)?;

    let now = SystemTime::now();
    let template = ConfigTemplate {
        id: ConfigTemplateId::new(),
        tenant_id: Some(tenant.0),
        overrides: None,
        builtin: None,
        name: req.name,
        vendor,
        model_pattern: req.model_pattern.and_then(non_empty),
        template_body: req.template_body,
        description: req.description,
        created_at: now,
        updated_at: now,
    };

    template_store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create config template: {}", e)))?;

    info!(
        "Created config template {} ({})",
        template.id, template.name
    );

    Ok((
        StatusCode::CREATED,
        Json(ConfigTemplateResponse::from(template)),
    ))
}

/// Update a config template.
#[utoipa::path(
    patch,
    path = "/api/v1/config-templates/{id}",
    tag = "config_templates",
    operation_id = "config_templates_update_config_template",
    params(("id" = String, Path)),
    request_body = UpdateConfigTemplateRequest,
    responses(
        (status = 200, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_config_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<UpdateConfigTemplateRequest>,
) -> Result<Json<ConfigTemplateResponse>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    let id = ConfigTemplateId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;

    let mut template = template_store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Config template {} not found", id)))?;

    own_template(&template, &tenant.0)?;

    if let Some(name) = req.name {
        template.name = name;
    }
    if let Some(vendor_str) = req.vendor {
        template.vendor = vendor_str
            .parse()
            .map_err(|e: String| ApiError::BadRequest(e))?;
    }
    if let Some(pattern) = req.model_pattern {
        // Empty is any model.
        template.model_pattern = non_empty(pattern);
    }
    if let Some(body) = req.template_body {
        checked_body(&body)?;
        template.template_body = body;
    }
    if req.description.is_some() {
        template.description = req.description;
    }
    template.updated_at = SystemTime::now();

    template_store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update config template: {}", e)))?;

    info!(
        "Updated config template {} ({})",
        template.id, template.name
    );

    Ok(Json(template.into()))
}

/// Delete a config template.
#[utoipa::path(
    delete,
    path = "/api/v1/config-templates/{id}",
    tag = "config_templates",
    operation_id = "config_templates_delete_config_template",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_config_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceDelete, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    let id = ConfigTemplateId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;

    // Verify the template exists and belongs to the tenant
    let template = template_store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Config template {} not found", id)))?;

    own_template(&template, &tenant.0)?;

    // A copy's devices and models go back to the platform's template it
    // stood in for: deleting it is Restore.
    if let Some(platform) = template.overrides {
        let moved = template_store
            .rename_config_template_uses(&tenant.0, &id, &platform)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to restore: {e}")))?;
        template_store
            .delete_config_template(&id)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to delete config template: {}", e)))?;
        info!(template_id = %id, %platform, moved, "Restored a platform template");
        return Ok(StatusCode::NO_CONTENT);
    }

    // A phone that names the template would be given nothing at its next
    // fetch, not a template picked for it: the device is moved first.
    let id_str = id.to_string();
    if let Some(device) = storage
        .list_devices(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list devices: {}", e)))?
        .into_iter()
        .find(|d| d.config_template_id.as_deref() == Some(id_str.as_str()))
    {
        return Err(ApiError::Conflict(format!(
            "Config template {id} is device {}'s ({}); give it another first",
            device.id, device.name
        )));
    }

    template_store
        .delete_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to delete config template: {}", e)))?;

    info!("Deleted config template {}", id);
    Ok(StatusCode::NO_CONTENT)
}

/// Built-in template library entry response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LibraryTemplateResponse {
    pub vendor: String,
    pub name: String,
    pub model_pattern: Option<String>,
    pub description: String,
    pub template_body: String,
}

/// GET /api/v1/config-templates/library — List the built-in vendor starter
/// templates shipped with FCP.
#[utoipa::path(
    get,
    path = "/api/v1/config-templates/library",
    tag = "config_templates",
    operation_id = "config_templates_list_template_library",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<LibraryTemplateResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_template_library(
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let entries: Vec<LibraryTemplateResponse> = fcp_core::config_template::builtin_templates()
        .iter()
        .map(|t| LibraryTemplateResponse {
            vendor: t.vendor.to_string(),
            name: t.name.to_string(),
            model_pattern: t.model_pattern.map(str::to_string),
            description: t.description.to_string(),
            template_body: t.body.to_string(),
        })
        .collect();
    Ok(Json(crate::page::paginate(
        entries,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.vendor, r.name),
    )?))
}

/// POST /api/v1/config-templates/library/:vendor — Instantiate a built-in
/// starter template as a tenant-owned config template the tenant can then
/// customize and assign to devices.
#[utoipa::path(
    post,
    path = "/api/v1/config-templates/library/{vendor}",
    tag = "config_templates",
    operation_id = "config_templates_instantiate_library_template",
    params(("vendor" = String, Path)),
    responses(
        (status = 201, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn instantiate_library_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(vendor): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceCreate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;

    let vendor: PhoneVendor = vendor
        .parse()
        .map_err(|e: String| ApiError::BadRequest(e))?;
    let builtin = fcp_core::config_template::builtin_templates()
        .iter()
        .find(|t| t.vendor == vendor)
        .ok_or_else(|| {
            ApiError::NotFound(format!("No built-in starter template for vendor {vendor}"))
        })?;

    // The starter as the platform keeps it, copied as an override; where
    // the platform has none (a store that seeds nothing), the release's.
    let platform = template_store
        .list_platform_config_templates()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?
        .into_iter()
        .find(|t| t.builtin.as_deref() == Some(vendor.to_string().as_str()))
        .unwrap_or_else(|| {
            let mut t = fcp_core::config_template::builtin_platform_template(builtin);
            t.id = ConfigTemplateId::new();
            t
        });
    let template = copy_for_tenant(template_store.as_ref(), &tenant.0, &platform).await?;
    info!(
        "Instantiated built-in {} starter template as {} for tenant {}",
        vendor, template.id, tenant.0
    );

    Ok((
        StatusCode::CREATED,
        Json(ConfigTemplateResponse::from(template)),
    ))
}

/// A 404 for another tenant's template, a 403 for the platform's.
fn own_template(template: &ConfigTemplate, tenant: &fcp_core::TenantId) -> Result<(), ApiError> {
    match template.tenant_id {
        Some(t) if t == *tenant => Ok(()),
        None => Err(ApiError::Forbidden(format!(
            "Config template {} is the platform's: copy it to change it",
            template.id
        ))),
        Some(_) => Err(ApiError::NotFound(format!(
            "Config template {} not found",
            template.id
        ))),
    }
}

/// The tenant's copy of a template, under its name; a copy of a platform
/// template overrides it. A 409 when the tenant has a copy already or a
/// template of that name.
async fn copy_for_tenant(
    store: &dyn fcp_core::storage::ConfigTemplateStore,
    tenant: &fcp_core::TenantId,
    source: &ConfigTemplate,
) -> Result<ConfigTemplate, ApiError> {
    let own = store
        .list_config_templates(tenant)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?;
    if let Some(copy) = own.iter().find(|t| t.overrides == Some(source.id)) {
        return Err(ApiError::Conflict(format!(
            "The tenant has a copy of '{}' already ({}); edit it, or delete it to restore the platform's",
            source.name, copy.id
        )));
    }
    if own.iter().any(|t| t.name == source.name) {
        return Err(ApiError::Conflict(format!(
            "Template '{}' already exists for this tenant; edit or delete it instead",
            source.name
        )));
    }
    let now = SystemTime::now();
    let template = ConfigTemplate {
        id: ConfigTemplateId::new(),
        tenant_id: Some(*tenant),
        overrides: source.is_platform().then_some(source.id),
        builtin: None,
        name: source.name.clone(),
        vendor: source.vendor,
        model_pattern: source.model_pattern.clone(),
        template_body: source.template_body.clone(),
        description: source.description.clone(),
        created_at: now,
        updated_at: now,
    };
    store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create config template: {}", e)))?;
    Ok(template)
}

/// POST /api/v1/config-templates/:id/copy — the tenant's own copy of a
/// platform template, which its phones get in its place until the copy is
/// deleted (`docs/PHONE_MODELS.md` §3.4).
#[utoipa::path(
    post,
    path = "/api/v1/config-templates/{id}/copy",
    tag = "config_templates",
    operation_id = "config_templates_copy",
    params(("id" = String, Path)),
    responses(
        (status = 201, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn copy_platform_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceCreate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;
    let id = ConfigTemplateId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;
    let source = template_store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .filter(|t| t.visible_to(&tenant.0))
        .ok_or_else(|| ApiError::NotFound(format!("Config template {} not found", id)))?;
    if !source.is_platform() {
        return Err(ApiError::BadRequest(format!(
            "Config template {id} is the tenant's own already"
        )));
    }
    let template = copy_for_tenant(template_store.as_ref(), &tenant.0, &source).await?;
    info!(template_id = %template.id, overrides = %id, "Copied a platform template");
    Ok((
        StatusCode::CREATED,
        Json(ConfigTemplateResponse::from(template)),
    ))
}

// ---- The platform's templates (`docs/PHONE_MODELS.md` §3.4, §4) ----

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

async fn platform_template(
    store: &dyn fcp_core::storage::ConfigTemplateStore,
    id: &str,
) -> Result<ConfigTemplate, ApiError> {
    let id = ConfigTemplateId::from_str(id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;
    store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .filter(ConfigTemplate::is_platform)
        .ok_or_else(|| ApiError::NotFound(format!("Platform template {} not found", id)))
}

/// GET /api/v1/system/config-templates — the platform's templates.
#[utoipa::path(
    get,
    path = "/api/v1/system/config-templates",
    tag = "config_templates",
    operation_id = "config_templates_list_platform",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<ConfigTemplateResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let store = require_template_store(storage)?;
    let templates = store
        .list_platform_config_templates()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?;
    let response: Vec<ConfigTemplateResponse> = templates.into_iter().map(Into::into).collect();
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name, r.id),
    )?))
}

/// POST /api/v1/system/config-templates — a platform template, offered to
/// every tenant at once.
#[utoipa::path(
    post,
    path = "/api/v1/system/config-templates",
    tag = "config_templates",
    operation_id = "config_templates_create_platform",
    request_body = CreateConfigTemplateRequest,
    responses(
        (status = 201, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<CreateConfigTemplateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let store = require_template_store(storage)?;
    let vendor: PhoneVendor = req
        .vendor
        .parse()
        .map_err(|e: String| ApiError::BadRequest(e))?;
    checked_body(&req.template_body)?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("name: required".into()));
    }
    let existing = store
        .list_platform_config_templates()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?;
    if existing.iter().any(|t| t.name == name) {
        return Err(ApiError::Conflict(format!(
            "The platform has a template named '{name}' already"
        )));
    }
    let now = SystemTime::now();
    let template = ConfigTemplate {
        id: ConfigTemplateId::new(),
        tenant_id: None,
        overrides: None,
        builtin: None,
        name,
        vendor,
        model_pattern: req.model_pattern.and_then(non_empty),
        template_body: req.template_body,
        description: req.description,
        created_at: now,
        updated_at: now,
    };
    store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create config template: {}", e)))?;
    info!(template_id = %template.id, "Created a platform template");
    Ok((
        StatusCode::CREATED,
        Json(ConfigTemplateResponse::from(template)),
    ))
}

/// PATCH /api/v1/system/config-templates/:id — change a platform template
/// for every tenant without a copy. A starter changed here is no longer
/// brought up to later releases' starter until it is reset.
#[utoipa::path(
    patch,
    path = "/api/v1/system/config-templates/{id}",
    tag = "config_templates",
    operation_id = "config_templates_update_platform",
    params(("id" = String, Path)),
    request_body = UpdateConfigTemplateRequest,
    responses(
        (status = 200, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<UpdateConfigTemplateRequest>,
) -> Result<Json<ConfigTemplateResponse>, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let store = require_template_store(storage)?;
    let mut template = platform_template(store.as_ref(), &id).await?;
    if let Some(name) = req.name.map(|n| n.trim().to_string()) {
        if name.is_empty() {
            return Err(ApiError::BadRequest("name: required".into()));
        }
        let taken = store
            .list_platform_config_templates()
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to list config templates: {}", e)))?
            .iter()
            .any(|t| t.name == name && t.id != template.id);
        if taken {
            return Err(ApiError::Conflict(format!(
                "The platform has a template named '{name}' already"
            )));
        }
        template.name = name;
    }
    if let Some(vendor_str) = req.vendor {
        template.vendor = vendor_str
            .parse()
            .map_err(|e: String| ApiError::BadRequest(e))?;
    }
    if let Some(pattern) = req.model_pattern {
        template.model_pattern = non_empty(pattern);
    }
    if let Some(body) = req.template_body {
        checked_body(&body)?;
        template.template_body = body;
    }
    if req.description.is_some() {
        template.description = req.description;
    }
    template.updated_at = SystemTime::now();
    store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update config template: {}", e)))?;
    info!(template_id = %template.id, "Updated a platform template");
    Ok(Json(template.into()))
}

/// POST /api/v1/system/config-templates/:id/reset — a starter put back to
/// this release's, and brought up to later releases' again.
#[utoipa::path(
    post,
    path = "/api/v1/system/config-templates/{id}/reset",
    tag = "config_templates",
    operation_id = "config_templates_reset_platform",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = ConfigTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn reset_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<ConfigTemplateResponse>, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let store = require_template_store(storage)?;
    let mut template = platform_template(store.as_ref(), &id).await?;
    let builtin = template
        .builtin
        .as_deref()
        .and_then(|v| v.parse::<PhoneVendor>().ok())
        .and_then(|v| {
            fcp_core::config_template::builtin_templates()
                .iter()
                .find(|b| b.vendor == v)
        })
        .ok_or_else(|| {
            ApiError::BadRequest(format!("Config template {id} is no built-in starter"))
        })?;
    let release = fcp_core::config_template::builtin_platform_template(builtin);
    template.name = release.name;
    template.vendor = release.vendor;
    template.model_pattern = release.model_pattern;
    template.template_body = release.template_body;
    template.description = release.description;
    template.updated_at = SystemTime::now();
    store
        .put_config_template(template.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update config template: {}", e)))?;
    info!(template_id = %template.id, "Reset a starter to this release's");
    Ok(Json(template.into()))
}

/// DELETE /api/v1/system/config-templates/:id — a platform template no
/// device or model names. Tenants' copies of it become their own. A
/// built-in starter is kept.
#[utoipa::path(
    delete,
    path = "/api/v1/system/config-templates/{id}",
    tag = "config_templates",
    operation_id = "config_templates_delete_platform",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let store = require_template_store(storage)?;
    let template = platform_template(store.as_ref(), &id).await?;
    if template.builtin.is_some() {
        return Err(ApiError::Conflict(
            "a built-in starter is kept: edit it, or reset it to this release's".into(),
        ));
    }
    let uses = store
        .count_config_template_uses(&template.id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to count uses: {e}")))?;
    if uses > 0 {
        return Err(ApiError::Conflict(format!(
            "{uses} devices and phone models name this template; give them another first"
        )));
    }
    store
        .delete_config_template(&template.id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to delete config template: {}", e)))?;
    info!(template_id = %template.id, "Deleted a platform template");
    Ok(StatusCode::NO_CONTENT)
}

/// A template body to try against sample values.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PreviewTemplateRequest {
    pub template_body: String,
    /// Unset: `generic` (no XML escaping).
    pub vendor: Option<String>,
}

/// A body rendered against sample values.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PreviewTemplateResponse {
    pub content: String,
    /// The values it was rendered with (`docs/PROVISIONING.md` §5).
    #[schema(value_type = Object)]
    pub context: serde_json::Value,
}

/// POST /api/v1/config-templates/preview — a body rendered against sample
/// values: every variable a template has, filled in, so an author sees
/// the output and the errors before saving.
#[utoipa::path(
    post,
    path = "/api/v1/config-templates/preview",
    tag = "config_templates",
    operation_id = "config_templates_preview",
    request_body = PreviewTemplateRequest,
    responses(
        (status = 200, description = "OK", body = PreviewTemplateResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn preview_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<PreviewTemplateRequest>,
) -> Result<Json<PreviewTemplateResponse>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceRead, state.deployment_mode)?;
    let vendor: PhoneVendor = match req.vendor.as_deref().map(str::trim) {
        Some(v) if !v.is_empty() => v.parse().map_err(|e: String| ApiError::BadRequest(e))?,
        _ => PhoneVendor::Generic,
    };
    let mut context = fcp_core::config_template::TemplateContext::sample();
    context.vendor = vendor.to_string();
    let content = fcp_core::config_template::render(&req.template_body, vendor, &context)
        .map_err(|e| ApiError::BadRequest(format!("The template fails: {e}")))?;
    Ok(Json(PreviewTemplateResponse {
        content,
        context: serde_json::to_value(&context).map_err(|e| ApiError::Internal(e.to_string()))?,
    }))
}

/// What a template's resync did.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateResyncResponse {
    /// The tenant's devices given this template (named, or picked by vendor
    /// and model), enabled.
    pub devices: u64,
    /// NOTIFYs sent: one per registered contact.
    pub sent: u64,
}

/// POST /api/v1/config-templates/:id/resync — tell every phone this
/// template is rendered for to fetch its configuration again
/// (`docs/PROVISIONING.md` §8).
#[utoipa::path(
    post,
    path = "/api/v1/config-templates/{id}/resync",
    tag = "config_templates",
    operation_id = "config_templates_resync",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = TemplateResyncResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn resync_template(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<TemplateResyncResponse>, ApiError> {
    use fcp_core::storage::DeviceStore;
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let template_store = require_template_store(storage)?;
    let id = ConfigTemplateId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {}", e)))?;
    template_store
        .get_config_template(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get config template: {}", e)))?
        .filter(|t| t.visible_to(&tenant.0))
        .ok_or_else(|| ApiError::NotFound(format!("Config template {} not found", id)))?;
    let hint = fcp_core::provisioning::PhoneIdentity::default();
    let (mut devices, mut sent) = (0, 0);
    for device in storage.list_devices(&tenant.0).await? {
        if !device.enabled {
            continue;
        }
        let theirs = crate::v1::provisioning::choose_template(storage, &device, &hint).await?;
        if theirs.is_some_and(|t| t.id == id) {
            devices += 1;
            sent += crate::v1::devices::resync_one(&state, &device).await?;
        }
    }
    info!(template_id = %id, devices, sent, "Resynced a template's phones");
    Ok(Json(TemplateResyncResponse { devices, sent }))
}
