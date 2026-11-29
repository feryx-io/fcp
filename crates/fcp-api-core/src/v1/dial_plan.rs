//! Dial plans (`docs/LOCATION_DIAL_PLANS.md` L1): the tenant's numbering
//! and operator, each location's extension length, operator on 0, site code
//! and outside prefix, and a preview of what a string reaches.

use crate::auth::{AuthIdentity, TenantContext};
use crate::error::ApiError;
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use fcp_core::dial_plan::{
    DialPlanStep, DialPlanStore, LocationDialPlan, Numbering, OperatorFrom, TenantDialPlan,
};
use fcp_core::permissions::Permission;
use fcp_core::storage::{ExtensionStore, SiteLocationStore};
use fcp_core::{CallTarget, LocationId, TenantId};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::sync::Arc;

fn store(state: &ApiState) -> Result<&Arc<dyn DialPlanStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.dial_plan_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Dial plans are not kept here".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn target(name: &str, given: Option<String>) -> Result<Option<CallTarget>, ApiError> {
    let Some(given) = given
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
    else {
        return Ok(None);
    };
    let t = CallTarget::parse(&given).map_err(|e| ApiError::BadRequest(format!("{name}: {e}")))?;
    if matches!(t, CallTarget::Voicemail) {
        return Err(ApiError::BadRequest(format!(
            "{name}: an operator is someone to reach, not voicemail"
        )));
    }
    Ok(Some(t))
}

/// The tenant's dial plan, as the API shows it.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TenantDialPlanView {
    /// `tenant` (unique across the tenant) or `location` (site codes, L2).
    pub numbering: String,
    pub site_prefix: Option<String>,
    /// A call target (`ext:100`, `queue:reception`, `user:<id>`, …).
    pub operator: Option<String>,
    pub default_extension_length: Option<u8>,
}

/// A location's dial plan, as the API shows it.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LocationDialPlanView {
    pub extension_length: Option<u8>,
    pub operator: Option<String>,
    pub site_code: Option<String>,
    pub outside_prefix: Option<String>,
    /// Whose stack serves the location's phones
    /// (`docs/LOCATION_DIAL_PLANS.md` L4): `cloud`, or one of the tenant's
    /// site ids; unset, wherever the call is.
    #[serde(default)]
    pub served_by: Option<String>,
}

/// The tenant's and every location's dial plans.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DialPlansView {
    pub tenant: TenantDialPlanView,
    pub locations: Vec<LocationPlanEntry>,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LocationPlanEntry {
    pub location_id: String,
    pub name: String,
    pub plan: LocationDialPlanView,
}

fn tenant_view(p: TenantDialPlan) -> TenantDialPlanView {
    TenantDialPlanView {
        numbering: match p.numbering {
            Numbering::Tenant => "tenant",
            Numbering::Location => "location",
        }
        .into(),
        site_prefix: p.site_prefix,
        operator: p.operator.as_ref().map(CallTarget::as_string),
        default_extension_length: p.default_extension_length,
    }
}

fn location_view(p: LocationDialPlan) -> LocationDialPlanView {
    LocationDialPlanView {
        extension_length: p.extension_length,
        operator: p.operator.as_ref().map(CallTarget::as_string),
        site_code: p.site_code,
        outside_prefix: p.outside_prefix,
        served_by: p.served_by.map(|s| match s {
            fcp_core::dial_plan::ServedBy::Cloud => "cloud".to_string(),
            fcp_core::dial_plan::ServedBy::Site(site) => site.to_string(),
        }),
    }
}

/// GET /dial-plan — the tenant's plan and every location's.
#[utoipa::path(
    get,
    path = "/api/v1/dial-plan",
    tag = "dial-plan",
    operation_id = "dial_plan_get",
    responses(
        (status = 200, description = "OK", body = DialPlansView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
) -> Result<Json<DialPlansView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::LocationRead, state.deployment_mode)?;
    let store = store(&state)?;
    let storage = state.storage.as_ref().expect("store implies storage");
    let plans = store
        .list_location_dial_plans(&tenant.0)
        .await
        .map_err(internal)?;
    let mut locations = Vec::new();
    for loc in storage
        .list_locations(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        let plan = plans
            .iter()
            .find(|(id, _)| *id == loc.id)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        locations.push(LocationPlanEntry {
            location_id: loc.id.to_string(),
            name: loc.name,
            plan: location_view(plan),
        });
    }
    Ok(Json(DialPlansView {
        tenant: tenant_view(
            store
                .get_tenant_dial_plan(&tenant.0)
                .await
                .map_err(internal)?,
        ),
        locations,
    }))
}

/// PUT /dial-plan — the tenant's plan.
#[utoipa::path(
    put,
    path = "/api/v1/dial-plan",
    tag = "dial-plan",
    operation_id = "dial_plan_put",
    request_body = TenantDialPlanView,
    responses(
        (status = 200, description = "OK", body = TenantDialPlanView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Json(req): Json<TenantDialPlanView>,
) -> Result<Json<TenantDialPlanView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::LocationManage, state.deployment_mode)?;
    let plan = TenantDialPlan {
        numbering: match req.numbering.as_str() {
            "tenant" | "" => Numbering::Tenant,
            "location" => Numbering::Location,
            other => {
                return Err(ApiError::BadRequest(format!(
                    "numbering is tenant or location, not {other:?}"
                )))
            }
        },
        site_prefix: req.site_prefix.filter(|p| !p.is_empty()),
        operator: target("operator", req.operator)?,
        default_extension_length: req.default_extension_length,
    };
    plan.validate().map_err(ApiError::BadRequest)?;
    check_switch(&state, &tenant.0, &plan).await?;
    store(&state)?
        .put_tenant_dial_plan(&tenant.0, &plan)
        .await
        .map_err(internal)?;
    Ok(Json(tenant_view(plan)))
}

/// The mode switch (`docs/LOCATION_DIAL_PLANS.md` L2): to `location`,
/// every location needs a site code, and no extension may start with the
/// site prefix; to `tenant`, no number may be at two locations. Each
/// refusal lists what is in the way.
async fn check_switch(
    state: &ApiState,
    tenant: &TenantId,
    plan: &TenantDialPlan,
) -> Result<(), ApiError> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("No storage".into()))?;
    let extensions = storage
        .list_extensions(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    match plan.numbering {
        Numbering::Location => {
            let plans = store(state)?
                .list_location_dial_plans(tenant)
                .await
                .map_err(internal)?;
            let mut missing = Vec::new();
            for loc in storage
                .list_locations(tenant)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
            {
                let coded = plans
                    .iter()
                    .any(|(id, p)| *id == loc.id && p.site_code.is_some());
                if !coded {
                    missing.push(loc.name);
                }
            }
            if !missing.is_empty() {
                return Err(ApiError::Conflict(format!(
                    "Every location needs a site code first; these have none: {}",
                    missing.join(", ")
                )));
            }
            let prefix = plan.site_prefix.as_deref().unwrap_or_default();
            let clashing: Vec<_> = extensions
                .iter()
                .filter(|e| e.number.starts_with(prefix))
                .map(|e| e.number.clone())
                .collect();
            if !clashing.is_empty() {
                return Err(ApiError::Conflict(format!(
                    "These extensions start with the site prefix {prefix}: {}",
                    clashing.join(", ")
                )));
            }
        }
        Numbering::Tenant => {
            let mut seen = std::collections::HashSet::new();
            let mut twice: Vec<String> = extensions
                .iter()
                .filter(|e| !seen.insert(e.number.as_str()))
                .map(|e| e.number.clone())
                .collect();
            twice.sort();
            twice.dedup();
            if !twice.is_empty() {
                return Err(ApiError::Conflict(format!(
                    "These numbers are at more than one location; renumber them first: {}",
                    twice.join(", ")
                )));
            }
        }
    }
    Ok(())
}

async fn location_of(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<LocationId, ApiError> {
    let id = LocationId::from_str(id)
        .map_err(|_| ApiError::NotFound(format!("Location {id} not found")))?;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("No storage".into()))?;
    match storage
        .get_location(&id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        Some(l) if &l.tenant_id == tenant => Ok(id),
        _ => Err(ApiError::NotFound(format!("Location {id} not found"))),
    }
}

/// The tenant's own site `id`, which may serve a location.
async fn served_by(
    state: &ApiState,
    tenant: &fcp_core::TenantId,
    id: &str,
) -> Result<fcp_core::SiteId, ApiError> {
    use fcp_core::site::SiteStore;
    let site: fcp_core::SiteId = id.parse().map_err(|_| {
        ApiError::BadRequest(format!("served_by: {id} is neither cloud nor a site id"))
    })?;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("no storage".into()))?;
    match storage
        .get_site(&site)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        Some(s) if s.tenant_id == *tenant => Ok(site),
        _ => Err(ApiError::BadRequest(format!(
            "served_by: {id} is not one of the tenant's sites"
        ))),
    }
}

/// PUT /locations/{id}/dial-plan — a location's plan.
#[utoipa::path(
    put,
    path = "/api/v1/locations/{id}/dial-plan",
    tag = "dial-plan",
    operation_id = "dial_plan_put_location",
    params(("id" = String, Path, description = "The location")),
    request_body = LocationDialPlanView,
    responses(
        (status = 200, description = "OK", body = LocationDialPlanView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_location(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
    Json(req): Json<LocationDialPlanView>,
) -> Result<Json<LocationDialPlanView>, ApiError> {
    crate::auth::check_permission(&identity, Permission::LocationManage, state.deployment_mode)?;
    let location = location_of(&state, &tenant.0, &id).await?;
    let blank = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let plan = LocationDialPlan {
        extension_length: req.extension_length,
        operator: target("operator", req.operator)?,
        site_code: blank(req.site_code),
        outside_prefix: blank(req.outside_prefix),
        served_by: match blank(req.served_by) {
            Some(cloud) if cloud == "cloud" => Some(fcp_core::dial_plan::ServedBy::Cloud),
            Some(site) => Some(fcp_core::dial_plan::ServedBy::Site(
                served_by(&state, &tenant.0, &site).await?,
            )),
            None => None,
        },
    };
    plan.validate().map_err(ApiError::BadRequest)?;
    let store = store(&state)?;
    let tenant_plan = store
        .get_tenant_dial_plan(&tenant.0)
        .await
        .map_err(internal)?;
    if tenant_plan.numbering == Numbering::Location && plan.site_code.is_none() {
        return Err(ApiError::BadRequest(
            "site_code: numbering by location needs one for every location".into(),
        ));
    }
    // A site code is the tenant's: no other location's, and none a prefix
    // of another (so 8 23 101 is never also 8 2 3101).
    if let Some(code) = &plan.site_code {
        for (other, p) in store
            .list_location_dial_plans(&tenant.0)
            .await
            .map_err(internal)?
        {
            if other == location {
                continue;
            }
            if let Some(theirs) = &p.site_code {
                if theirs.starts_with(code.as_str()) || code.starts_with(theirs.as_str()) {
                    return Err(ApiError::Conflict(format!(
                        "site code {code} clashes with another location's {theirs}"
                    )));
                }
            }
        }
    }
    store
        .put_location_dial_plan(&tenant.0, &location, &plan)
        .await
        .map_err(internal)?;
    Ok(Json(location_view(plan)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PreviewQuery {
    /// What is dialed.
    pub dial: String,
    /// The caller's location; none for a caller placed nowhere.
    pub from_location: Option<String>,
}

/// What a string reaches by the dial plan.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DialPlanPreview {
    /// `operator`, `outside`, `extension` (numbering by location: the
    /// extension found, by site code or at the caller's location),
    /// `nothing` (numbering by location: no such extension where it was
    /// looked for), or `unchanged` (the call path decides as before: an
    /// extension, a number, a feature code…).
    pub reaches: String,
    /// The operator's target, or the outside number.
    pub target: Option<String>,
    /// Why, in a sentence.
    pub why: String,
}

/// GET /dial-plan/preview — what `dial` reaches for a caller at
/// `from_location`.
#[utoipa::path(
    get,
    path = "/api/v1/dial-plan/preview",
    tag = "dial-plan",
    operation_id = "dial_plan_preview",
    params(PreviewQuery),
    responses(
        (status = 200, description = "OK", body = DialPlanPreview),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn preview(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Query(q): Query<PreviewQuery>,
) -> Result<Json<DialPlanPreview>, ApiError> {
    crate::auth::check_permission(&identity, Permission::LocationRead, state.deployment_mode)?;
    let store = store(&state)?;
    let plan = store
        .get_tenant_dial_plan(&tenant.0)
        .await
        .map_err(internal)?;
    let from = match q.from_location.as_deref().filter(|s| !s.is_empty()) {
        Some(id) => Some(location_of(&state, &tenant.0, id).await?),
        None => None,
    };
    let location = match &from {
        Some(id) => Some(
            store
                .get_location_dial_plan(&tenant.0, id)
                .await
                .map_err(internal)?,
        ),
        None => None,
    };
    let dial = q.dial.trim();
    Ok(Json(
        match fcp_core::dial_plan::resolve(dial, &plan, location.as_ref()) {
            DialPlanStep::Operator { target, from } => DialPlanPreview {
                reaches: "operator".into(),
                target: Some(target.as_string()),
                why: match from {
                    OperatorFrom::Location => "0 rings the caller's location's operator".into(),
                    OperatorFrom::Tenant => {
                        "0 rings the tenant's operator: the caller's location has none".into()
                    }
                },
            },
            DialPlanStep::Outside { number } => DialPlanPreview {
                reaches: "outside".into(),
                target: Some(number),
                why: "the location's outside prefix is stripped and the rest goes out".into(),
            },
            DialPlanStep::Unchanged if plan.numbering == Numbering::Location => {
                by_location_preview(&state, &tenant.0, &plan, from.as_ref(), dial).await?
            }
            DialPlanStep::Unchanged => DialPlanPreview {
                reaches: "unchanged".into(),
                target: None,
                why: "the dial plan says nothing: an extension, a number or a feature code decides"
                    .into(),
            },
        },
    ))
}

/// The preview in `location` numbering: a site code and an extension, the
/// caller's location's extension, else the tenant's own.
async fn by_location_preview(
    state: &ApiState,
    tenant: &TenantId,
    plan: &TenantDialPlan,
    from: Option<&LocationId>,
    dial: &str,
) -> Result<DialPlanPreview, ApiError> {
    let storage = state.storage.as_ref().expect("store implies storage");
    let plans = store(state)?
        .list_location_dial_plans(tenant)
        .await
        .map_err(internal)?;
    let name_of = |id: LocationId| async move {
        storage
            .get_location(&id)
            .await
            .ok()
            .flatten()
            .map(|l| l.name)
            .unwrap_or_else(|| id.to_string())
    };
    let found = |ext: &fcp_core::Extension| match &ext.target {
        fcp_core::ExtensionTarget::User(id) => format!("user:{id}"),
        other => format!("{other:?}"),
    };
    if let Some((other, ext)) = fcp_core::dial_plan::by_site_code(dial, plan, &plans) {
        let row = storage
            .get_extension_at(tenant, Some(&other), ext)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .filter(|r| r.location_id == Some(other));
        let name = name_of(other).await;
        return Ok(match row {
            Some(row) => DialPlanPreview {
                reaches: "extension".into(),
                target: Some(found(&row)),
                why: format!("the site code reaches {name}, and {ext} is its extension"),
            },
            None => DialPlanPreview {
                reaches: "nothing".into(),
                target: None,
                why: format!("the site code reaches {name}, which has no extension {ext}"),
            },
        });
    }
    match storage
        .get_extension_at(tenant, from, dial)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        Some(row) => Ok(DialPlanPreview {
            reaches: "extension".into(),
            target: Some(found(&row)),
            why: match row.location_id {
                Some(id) => format!("{dial} is an extension at {}", name_of(id).await),
                None => format!("{dial} is the tenant's own extension, dialable from anywhere"),
            },
        }),
        None => {
            let elsewhere = storage
                .get_extension_by_number(tenant, dial)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .is_some_and(|e| e.location_id.is_some());
            Ok(if elsewhere {
                DialPlanPreview {
                    reaches: "nothing".into(),
                    target: None,
                    why: format!(
                        "{dial} is another location's extension: dial its site code first"
                    ),
                }
            } else {
                DialPlanPreview {
                    reaches: "unchanged".into(),
                    target: None,
                    why: "no extension here: a number or a feature code decides".into(),
                }
            })
        }
    }
}

/// The length a new extension at `location` (or none) must have, if any.
pub async fn required_length(
    storage: &fcp_core::DynStorage,
    tenant: &TenantId,
    location: Option<&LocationId>,
) -> Result<Option<u8>, ApiError> {
    let Some(store) = storage.dial_plan_store() else {
        return Ok(None);
    };
    if let Some(location) = location {
        let plan = store
            .get_location_dial_plan(tenant, location)
            .await
            .map_err(internal)?;
        if plan.extension_length.is_some() {
            return Ok(plan.extension_length);
        }
    }
    Ok(store
        .get_tenant_dial_plan(tenant)
        .await
        .map_err(internal)?
        .default_extension_length)
}
