//! Phone models (`docs/PHONE_MODELS.md` §4): the platform's catalog under
//! `/system/phone-models`, a platform administrator's alone, and a
//! tenant's under `/phone-models` — the catalog it sees, its own models,
//! and its overrides of the platform's (another template, or hidden).

use std::sync::Arc;
use std::time::SystemTime;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::config_template::PhoneVendor;
use fcp_core::permissions::Permission;
use fcp_core::phone_model::{CatalogEntry, PhoneModel, PhoneModelStore};
use fcp_core::storage::DeviceStore;
use fcp_core::TenantId;
use serde::{Deserialize, Serialize};

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;

/// One model as the API shows it: a platform model as a tenant sees it
/// (its override laid on), a tenant's own, or a platform row.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PhoneModelView {
    pub id: String,
    pub vendor: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// Line keys on the phone: a new device's lines.
    pub line_keys: u8,
    pub blf: bool,
    pub video: bool,
    pub sidecar: bool,
    /// The template a device of the model gets when it names none; unset,
    /// one is picked by vendor and pattern against the model's names.
    pub template_id: Option<String>,
    /// Still matched, not offered for new devices.
    pub discontinued: bool,
    /// The platform's, offered to every tenant.
    pub platform: bool,
    /// Not offered to this tenant (its override hides it).
    pub hidden: bool,
    /// The tenant's override of the platform model, when it has one.
    pub override_id: Option<String>,
    /// How many of the tenant's devices are it (the platform's view:
    /// every tenant's).
    pub devices: u64,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: SystemTime,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: SystemTime,
}

impl PhoneModelView {
    fn of(entry: CatalogEntry, devices: u64) -> Self {
        let m = entry.model;
        Self {
            id: m.id,
            vendor: m.vendor.to_string(),
            name: m.name,
            aliases: m.aliases,
            line_keys: m.line_keys,
            blf: m.blf,
            video: m.video,
            sidecar: m.sidecar,
            template_id: m.template_id,
            discontinued: m.discontinued,
            platform: entry.platform,
            hidden: m.hidden,
            override_id: entry.override_id,
            devices,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }

    fn platform(m: PhoneModel, devices: u64) -> Self {
        Self::of(
            CatalogEntry {
                model: m,
                platform: true,
                override_id: None,
            },
            devices,
        )
    }
}

/// A model as it is written; a `PUT` replaces it whole.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PhoneModelRequest {
    /// `yealink`, `polycom`, `grandstream`, `cisco`, `fanvil` or `snom`.
    pub vendor: String,
    pub name: String,
    /// Other spellings that name it: a User-Agent's, a marketing name.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// One when unset.
    #[serde(default)]
    pub line_keys: Option<u8>,
    #[serde(default)]
    pub blf: bool,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub sidecar: bool,
    /// One of the tenant's templates. A platform model names none until
    /// templates can be the platform's (`docs/PHONE_MODELS.md` M2).
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub discontinued: bool,
}

/// A tenant's override of a platform model.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PhoneModelOverrideRequest {
    /// One of the tenant's templates, for its devices of the model.
    #[serde(default)]
    pub template_id: Option<String>,
    /// Not offered to the tenant. A device that is it keeps it.
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CatalogQuery {
    /// Only this vendor's.
    pub vendor: Option<String>,
}

fn store(state: &ApiState) -> Result<&Arc<dyn PhoneModelStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.phone_model_store())
        .ok_or_else(|| ApiError::Internal("Phone model store not configured".to_string()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

fn vendor_of(value: &str) -> Result<PhoneVendor, ApiError> {
    let vendor: PhoneVendor = value
        .trim()
        .parse()
        .map_err(|e: String| ApiError::BadRequest(e))?;
    if !PhoneVendor::PHONES.contains(&vendor) {
        return Err(ApiError::BadRequest(format!(
            "vendor `{}` is not a phone's vendor",
            value.trim()
        )));
    }
    Ok(vendor)
}

fn blank(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `req` laid onto `m`, normalized and checked on its own.
fn apply(m: &mut PhoneModel, req: PhoneModelRequest) -> Result<(), ApiError> {
    m.vendor = vendor_of(&req.vendor)?;
    m.name = req.name;
    m.aliases = req.aliases;
    m.line_keys = req.line_keys.unwrap_or(1);
    m.blf = req.blf;
    m.video = req.video;
    m.sidecar = req.sidecar;
    m.template_id = blank(req.template_id);
    m.discontinued = req.discontinued;
    m.updated_at = SystemTime::now();
    m.normalize().map_err(ApiError::BadRequest)
}

/// A 409 when one of `m`'s names is another model's in `others`.
fn refuse_clash(m: &PhoneModel, others: &[PhoneModel]) -> Result<(), ApiError> {
    for other in others {
        if let Some(name) = m.clash_with(other) {
            let whose = if other.tenant_id.is_none() {
                "the platform's"
            } else {
                "a tenant's"
            };
            return Err(ApiError::Conflict(format!(
                "`{name}` already names {whose} {} {}: a spelling names one model",
                other.vendor, other.name
            )));
        }
    }
    Ok(())
}

/// A 400 unless `template_id` is one of the tenant's templates or the
/// platform's.
async fn tenant_template(
    state: &ApiState,
    tenant: &TenantId,
    template_id: Option<String>,
) -> Result<Option<String>, ApiError> {
    match template_id {
        None => Ok(None),
        Some(id) => {
            let storage = state
                .storage
                .as_ref()
                .ok_or_else(|| ApiError::Internal("Storage not configured".to_string()))?;
            Ok(Some(
                crate::v1::devices::validate_config_template_for_tenant(storage, tenant, &id)
                    .await?,
            ))
        }
    }
}

/// A 409 while devices are the model.
async fn refuse_in_use(store: &Arc<dyn PhoneModelStore>, id: &str) -> Result<(), ApiError> {
    let n = store
        .count_devices_with_phone_model(id)
        .await
        .map_err(internal)?;
    if n > 0 {
        return Err(ApiError::Conflict(format!(
            "{n} device{} {} this model: give {} another model first",
            if n == 1 { "" } else { "s" },
            if n == 1 { "is" } else { "are" },
            if n == 1 { "it" } else { "them" },
        )));
    }
    Ok(())
}

// ---- A tenant's catalog ----

/// How many of the tenant's devices are each model.
async fn device_counts(
    state: &ApiState,
    tenant: &TenantId,
) -> Result<std::collections::HashMap<String, u64>, ApiError> {
    let mut counts = std::collections::HashMap::new();
    if let Some(storage) = state.storage.as_ref() {
        for d in storage
            .list_devices(tenant)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            if let Some(id) = d.phone_model_id {
                *counts.entry(id).or_default() += 1;
            }
        }
    }
    Ok(counts)
}

/// The tenant's entry `id`: a platform model or its own, never an
/// override row, and never another tenant's.
async fn entry(state: &ApiState, tenant: &TenantId, id: &str) -> Result<CatalogEntry, ApiError> {
    store(state)?
        .catalog_for_tenant(tenant)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|e| e.model.id == id)
        .ok_or_else(|| ApiError::NotFound(format!("Phone model {id} not found")))
}

/// The tenant's own model `id`, for writing. A platform model is refused:
/// it is overridden, not edited.
async fn own(state: &ApiState, tenant: &TenantId, id: &str) -> Result<PhoneModel, ApiError> {
    let e = entry(state, tenant, id).await?;
    if e.platform {
        return Err(ApiError::Forbidden(format!(
            "{} {} is the platform's: override it (PUT /phone-models/{id}/override) or add a model of the tenant's own",
            e.model.vendor, e.model.name
        )));
    }
    Ok(e.model)
}

/// GET /api/v1/phone-models — the catalog the tenant sees (§3.2): the
/// platform's models with its overrides laid on, then its own. Hidden and
/// discontinued models are listed, marked.
#[utoipa::path(
    get,
    path = "/api/v1/phone-models",
    tag = "devices",
    operation_id = "phone_models_list_catalog",
    params(crate::page::PageQuery, CatalogQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PhoneModelView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_catalog(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Query(page): Query<crate::page::PageQuery>,
    Query(q): Query<CatalogQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceRead, state.deployment_mode)?;
    let vendor = blank(q.vendor).map(|v| vendor_of(&v)).transpose()?;
    let counts = device_counts(&state, &tenant.0).await?;
    let views: Vec<PhoneModelView> = store(&state)?
        .catalog_for_tenant(&tenant.0)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|e| vendor.is_none_or(|v| e.model.vendor == v))
        .map(|e| {
            let n = counts.get(&e.model.id).copied().unwrap_or(0);
            PhoneModelView::of(e, n)
        })
        .collect();
    Ok(Json(crate::page::paginate(
        views,
        &page,
        crate::page::Order::Ascending,
        |v| format!("{}/{}/{}", v.vendor, v.name.to_lowercase(), v.id),
    )?))
}

/// GET /api/v1/phone-models/:id — one entry of the tenant's catalog.
#[utoipa::path(
    get,
    path = "/api/v1/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_get_entry",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_entry(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PhoneModelView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceRead, state.deployment_mode)?;
    let e = entry(&state, &tenant.0, &id).await?;
    let n = device_counts(&state, &tenant.0)
        .await?
        .get(&id)
        .copied()
        .unwrap_or(0);
    Ok(Json(PhoneModelView::of(e, n)))
}

/// Checks a tenant's model's names against the platform's and the
/// tenant's own.
async fn check_tenant_names(
    state: &ApiState,
    tenant: &TenantId,
    m: &PhoneModel,
) -> Result<(), ApiError> {
    let store = store(state)?;
    let mut others = store.list_platform_phone_models().await.map_err(internal)?;
    others.extend(
        store
            .list_tenant_phone_models(tenant)
            .await
            .map_err(internal)?,
    );
    refuse_clash(m, &others)
}

/// POST /api/v1/phone-models — a model of the tenant's own.
#[utoipa::path(
    post,
    path = "/api/v1/phone-models",
    tag = "devices",
    operation_id = "phone_models_create_model",
    request_body = PhoneModelRequest,
    responses(
        (status = 201, description = "Created", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_model(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<PhoneModelRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let mut m = PhoneModel::new(Some(tenant.0), PhoneVendor::Generic, "");
    let template = blank(req.template_id.clone());
    apply(&mut m, req)?;
    m.template_id = tenant_template(&state, &tenant.0, template).await?;
    check_tenant_names(&state, &tenant.0, &m).await?;
    store(&state)?.put_phone_model(&m).await.map_err(internal)?;
    Ok((
        StatusCode::CREATED,
        Json(PhoneModelView::of(
            CatalogEntry {
                model: m,
                platform: false,
                override_id: None,
            },
            0,
        )),
    ))
}

/// PUT /api/v1/phone-models/:id — replace one of the tenant's own models.
#[utoipa::path(
    put,
    path = "/api/v1/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_update_model",
    params(("id" = String, Path)),
    request_body = PhoneModelRequest,
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_model(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<PhoneModelRequest>,
) -> Result<Json<PhoneModelView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let mut m = own(&state, &tenant.0, &id).await?;
    let vendor = m.vendor;
    let template = blank(req.template_id.clone());
    apply(&mut m, req)?;
    if m.vendor != vendor
        && store(&state)?
            .count_devices_with_phone_model(&id)
            .await
            .map_err(internal)?
            > 0
    {
        return Err(ApiError::Conflict(
            "devices are this model: a model in use keeps its vendor".to_string(),
        ));
    }
    m.template_id = tenant_template(&state, &tenant.0, template).await?;
    check_tenant_names(&state, &tenant.0, &m).await?;
    store(&state)?.put_phone_model(&m).await.map_err(internal)?;
    let n = device_counts(&state, &tenant.0)
        .await?
        .get(&id)
        .copied()
        .unwrap_or(0);
    Ok(Json(PhoneModelView::of(
        CatalogEntry {
            model: m,
            platform: false,
            override_id: None,
        },
        n,
    )))
}

/// DELETE /api/v1/phone-models/:id — one of the tenant's own models,
/// while no device is it.
#[utoipa::path(
    delete,
    path = "/api/v1/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_delete_model",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_model(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    own(&state, &tenant.0, &id).await?;
    let store = store(&state)?;
    refuse_in_use(store, &id).await?;
    store.delete_phone_model(&id).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// PUT /api/v1/phone-models/:id/override — the tenant's template for a
/// platform model, or the model hidden from it.
#[utoipa::path(
    put,
    path = "/api/v1/phone-models/{id}/override",
    tag = "devices",
    operation_id = "phone_models_put_override",
    params(("id" = String, Path)),
    request_body = PhoneModelOverrideRequest,
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_override(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<PhoneModelOverrideRequest>,
) -> Result<Json<PhoneModelView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let store = store(&state)?;
    let e = entry(&state, &tenant.0, &id).await?;
    if !e.platform {
        return Err(ApiError::BadRequest(
            "only a platform model is overridden: edit the tenant's own model instead".into(),
        ));
    }
    let template_id = tenant_template(&state, &tenant.0, blank(req.template_id)).await?;
    let platform = store
        .get_phone_model(&id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Phone model {id} not found")))?;
    let mut row = match e.override_id.as_deref() {
        Some(oid) => store
            .get_phone_model(oid)
            .await
            .map_err(internal)?
            .unwrap_or_else(|| PhoneModel::override_of(tenant.0, &platform)),
        None => PhoneModel::override_of(tenant.0, &platform),
    };
    row.template_id = template_id;
    row.hidden = req.hidden;
    row.updated_at = SystemTime::now();
    store.put_phone_model(&row).await.map_err(internal)?;
    let e = entry(&state, &tenant.0, &id).await?;
    let n = device_counts(&state, &tenant.0)
        .await?
        .get(&id)
        .copied()
        .unwrap_or(0);
    Ok(Json(PhoneModelView::of(e, n)))
}

/// DELETE /api/v1/phone-models/:id/override — the platform model as the
/// platform has it again.
#[utoipa::path(
    delete,
    path = "/api/v1/phone-models/{id}/override",
    tag = "devices",
    operation_id = "phone_models_delete_override",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_override(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PhoneModelView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::DeviceUpdate, state.deployment_mode)?;
    let e = entry(&state, &tenant.0, &id).await?;
    if let Some(oid) = e.override_id.as_deref() {
        store(&state)?
            .delete_phone_model(oid)
            .await
            .map_err(internal)?;
    }
    let e = entry(&state, &tenant.0, &id).await?;
    let n = device_counts(&state, &tenant.0)
        .await?
        .get(&id)
        .copied()
        .unwrap_or(0);
    Ok(Json(PhoneModelView::of(e, n)))
}

// ---- The platform's catalog ----

async fn platform_model(
    store: &Arc<dyn PhoneModelStore>,
    id: &str,
) -> Result<PhoneModel, ApiError> {
    store
        .get_phone_model(id)
        .await
        .map_err(internal)?
        .filter(|m| m.tenant_id.is_none())
        .ok_or_else(|| ApiError::NotFound(format!("Phone model {id} not found")))
}

/// Checks a platform model's names against the platform's and every
/// tenant's own: a tenant's model may not lose its spelling to one the
/// platform adds later.
async fn check_platform_names(
    store: &Arc<dyn PhoneModelStore>,
    m: &PhoneModel,
) -> Result<(), ApiError> {
    let mut others = store.list_platform_phone_models().await.map_err(internal)?;
    others.extend(
        store
            .list_all_tenant_phone_models()
            .await
            .map_err(internal)?,
    );
    refuse_clash(m, &others)
}

/// A 400 unless `template_id` is a platform template: a platform model is
/// every tenant's, so it names a template every tenant has
/// (`docs/PHONE_MODELS.md` §3.4). A tenant with a copy of it gets the copy.
async fn platform_template(
    state: &ApiState,
    template_id: Option<String>,
) -> Result<Option<String>, ApiError> {
    let Some(id) = template_id else {
        return Ok(None);
    };
    let templates = state
        .storage
        .as_ref()
        .and_then(|s| s.config_template_store())
        .ok_or_else(|| ApiError::Internal("Config template store not configured".to_string()))?;
    let parsed: fcp_core::ConfigTemplateId = id
        .parse()
        .map_err(|e| ApiError::BadRequest(format!("Invalid config template ID: {e}")))?;
    match templates
        .get_config_template(&parsed)
        .await
        .map_err(internal)?
    {
        Some(t) if t.is_platform() => Ok(Some(t.id.to_string())),
        Some(_) => Err(ApiError::BadRequest(format!(
            "template_id: {id} is a tenant's template; a platform model names a platform template"
        ))),
        None => Err(ApiError::BadRequest(format!(
            "template_id: config template {id} not found"
        ))),
    }
}

/// GET /api/v1/system/phone-models — the platform's models.
#[utoipa::path(
    get,
    path = "/api/v1/system/phone-models",
    tag = "devices",
    operation_id = "phone_models_list_platform",
    params(crate::page::PageQuery, CatalogQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PhoneModelView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<crate::page::PageQuery>,
    Query(q): Query<CatalogQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let vendor = blank(q.vendor).map(|v| vendor_of(&v)).transpose()?;
    let store = store(&state)?;
    let mut views = Vec::new();
    for m in store.list_platform_phone_models().await.map_err(internal)? {
        if vendor.is_some_and(|v| m.vendor != v) {
            continue;
        }
        let n = store
            .count_devices_with_phone_model(&m.id)
            .await
            .map_err(internal)?;
        views.push(PhoneModelView::platform(m, n));
    }
    Ok(Json(crate::page::paginate(
        views,
        &page,
        crate::page::Order::Ascending,
        |v| format!("{}/{}/{}", v.vendor, v.name.to_lowercase(), v.id),
    )?))
}

/// GET /api/v1/system/phone-models/:id — one platform model.
#[utoipa::path(
    get,
    path = "/api/v1/system/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_get_platform",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<PhoneModelView>, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    let m = platform_model(store, &id).await?;
    let n = store
        .count_devices_with_phone_model(&id)
        .await
        .map_err(internal)?;
    Ok(Json(PhoneModelView::platform(m, n)))
}

/// POST /api/v1/system/phone-models — a model offered to every tenant.
#[utoipa::path(
    post,
    path = "/api/v1/system/phone-models",
    tag = "devices",
    operation_id = "phone_models_create_platform",
    request_body = PhoneModelRequest,
    responses(
        (status = 201, description = "Created", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<PhoneModelRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let template = platform_template(&state, blank(req.template_id.clone())).await?;
    let store = store(&state)?;
    let mut m = PhoneModel::new(None, PhoneVendor::Generic, "");
    apply(&mut m, req)?;
    m.template_id = template;
    check_platform_names(store, &m).await?;
    store.put_phone_model(&m).await.map_err(internal)?;
    Ok((StatusCode::CREATED, Json(PhoneModelView::platform(m, 0))))
}

/// PUT /api/v1/system/phone-models/:id — replace a platform model; every
/// tenant sees the change at once.
#[utoipa::path(
    put,
    path = "/api/v1/system/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_update_platform",
    params(("id" = String, Path)),
    request_body = PhoneModelRequest,
    responses(
        (status = 200, description = "OK", body = PhoneModelView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<PhoneModelRequest>,
) -> Result<Json<PhoneModelView>, ApiError> {
    require_platform(&identity)?;
    let template = platform_template(&state, blank(req.template_id.clone())).await?;
    let store = store(&state)?;
    let mut m = platform_model(store, &id).await?;
    let vendor = m.vendor;
    apply(&mut m, req)?;
    m.template_id = template;
    let n = store
        .count_devices_with_phone_model(&id)
        .await
        .map_err(internal)?;
    if m.vendor != vendor && n > 0 {
        return Err(ApiError::Conflict(
            "devices are this model: a model in use keeps its vendor".to_string(),
        ));
    }
    check_platform_names(store, &m).await?;
    store.put_phone_model(&m).await.map_err(internal)?;
    Ok(Json(PhoneModelView::platform(m, n)))
}

/// DELETE /api/v1/system/phone-models/:id — a platform model no device of
/// any tenant is, with every tenant's override of it. Marking it
/// discontinued keeps it for the phones that are it.
#[utoipa::path(
    delete,
    path = "/api/v1/system/phone-models/{id}",
    tag = "devices",
    operation_id = "phone_models_delete_platform",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    platform_model(store, &id).await?;
    refuse_in_use(store, &id).await?;
    store.delete_phone_model(&id).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}
