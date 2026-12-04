//! Phone number management API endpoints.

use crate::{auth::AuthIdentity, error::ApiError, state::ApiState};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::permissions::Permission;
use fcp_core::storage::{LineBindingStore, PhoneNumberStore, SiteLocationStore};
use fcp_core::SiteStore;
use fcp_core::{E911Address, LocationId, PhoneNumber, PhoneNumberId, TenantId};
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

/// Phone number response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PhoneNumberResponse {
    pub id: String,
    pub e164: String,
    pub country_code: String,
    pub npa: String,
    pub nxx: String,
    pub line: String,
    pub state: String,
    pub tenant_id: String,

    // Regulatory
    pub e911_address: Option<E911AddressResponse>,
    pub e911_callback: Option<String>,
    pub cnam: Option<String>,
    pub spam_score: Option<f32>,

    // Location
    pub location_id: Option<String>,
    /// The site whose phones answer this number, in a hybrid deployment
    /// (`docs/HYBRID_CONTROL_PLANE.md` §3.6).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
    /// The cloud PSTN provider account it is held on
    /// (`docs/CLOUD_PSTN_PROVIDERS.md` §3.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pstn_account_id: Option<String>,
    /// What the provider says of it: its id there, where it stands, the
    /// price when bought, what it can do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderView>,

    // Carrier metadata
    pub carrier: Option<String>,
    pub lrn: Option<String>,
    pub rate_center: Option<String>,

    // Lifecycle
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub acquired_at: SystemTime,
    #[serde(default, with = "crate::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub activated_at: Option<SystemTime>,

    // Features
    pub recording_enabled: bool,
    pub block_anonymous: bool,
    pub tags: Vec<String>,

    // Audit
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: SystemTime,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: SystemTime,
}

/// Where a provider's number stands, as one plain object: the stored
/// [`fcp_core::phone_number::ProviderDetails`] flattens a tagged enum, which
/// a schema can only say as an `allOf` some generators refuse.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ProviderView {
    /// Twilio's `PN…`, Telnyx's id; none until delivered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_number_id: Option<String>,
    pub state: ProviderStateKind,
    /// The provider's order, while `ordering`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    /// Why the provider would not deliver it, when `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The monthly price shown when it was bought, as the provider wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_cost: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upfront_cost: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// `voice`, `sms`, `mms`, `fax`, as the provider reports them.
    pub capabilities: Vec<String>,
    /// Where the provider's registration of the emergency address stands
    /// (§3.6); none until an address is given. Activation needs
    /// `registered`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emergency: Option<fcp_core::phone_number::EmergencyState>,
    /// Why the provider refused the emergency address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emergency_reason: Option<String>,
    /// The caller name the provider lists for it (Telnyx).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cnam_listed: Option<String>,
}

/// Where a provider's number stands with the provider (§3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStateKind {
    Ordering,
    Active,
    Failed,
    Releasing,
}

impl From<&fcp_core::phone_number::ProviderDetails> for ProviderView {
    fn from(d: &fcp_core::phone_number::ProviderDetails) -> Self {
        use fcp_core::phone_number::ProviderState as S;
        let (state, order_id, reason) = match &d.state {
            S::Ordering { order_id } => (ProviderStateKind::Ordering, Some(order_id.clone()), None),
            S::Active => (ProviderStateKind::Active, None, None),
            S::Failed { reason } => (ProviderStateKind::Failed, None, Some(reason.clone())),
            S::Releasing => (ProviderStateKind::Releasing, None, None),
        };
        Self {
            provider_number_id: d.provider_number_id.clone(),
            state,
            order_id,
            reason,
            monthly_cost: d.monthly_cost.clone(),
            upfront_cost: d.upfront_cost.clone(),
            currency: d.currency.clone(),
            capabilities: d.capabilities.clone(),
            emergency: d.emergency.as_ref().map(|e| e.state),
            emergency_reason: d.emergency.as_ref().and_then(|e| e.reason.clone()),
            cnam_listed: d.cnam_listed.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct E911AddressResponse {
    pub address1: String,
    pub address2: Option<String>,
    pub city: String,
    pub state: String,
    pub postal_code: String,
    pub country: String,
    /// Whether a validator has confirmed this address. Read-only: an
    /// address is validated by `POST …/e911/validate`, never by claiming
    /// it here (`docs/E911_BLOCK_2.md` §7).
    #[serde(default)]
    pub validated: bool,
    #[serde(default, with = "crate::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub validated_at: Option<SystemTime>,
    /// The validator that confirmed it, and the reference it gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_reference: Option<String>,
    /// RFC 5139 civic elements (`house_number`, `street_name`,
    /// `street_suffix`, `unit`, …), beside the lines above
    /// (`docs/E911_BLOCK_2.md` §5.1).
    #[serde(flatten, default)]
    pub civic: fcp_core::phone_number::CivicElements,
}

impl From<E911Address> for E911AddressResponse {
    fn from(addr: E911Address) -> Self {
        Self {
            address1: addr.address1,
            address2: addr.address2,
            city: addr.city,
            state: addr.state,
            postal_code: addr.postal_code,
            country: addr.country,
            validated: addr.validated,
            validated_at: addr.validated_at,
            validated_by: addr.validated_by,
            provider_reference: addr.provider_reference,
            civic: addr.civic,
        }
    }
}

/// An address given to the API arrives unvalidated whatever it claims:
/// only a validator marks one, and the handler carries a previous
/// validation over when the address did not change
/// (`E911Address::carry_validation`).
impl From<E911AddressResponse> for E911Address {
    fn from(resp: E911AddressResponse) -> Self {
        E911Address {
            address1: resp.address1,
            address2: resp.address2,
            city: resp.city,
            state: resp.state,
            postal_code: resp.postal_code,
            country: resp.country,
            validated: false,
            validated_at: None,
            validated_by: None,
            provider_reference: None,
            civic: resp.civic,
        }
    }
}

impl From<PhoneNumber> for PhoneNumberResponse {
    fn from(number: PhoneNumber) -> Self {
        Self {
            id: number.id.to_string(),
            e164: number.e164,
            country_code: number.country_code,
            npa: number.npa,
            nxx: number.nxx,
            line: number.line,
            state: number.state.to_string(),
            tenant_id: number.tenant_id.to_string(),
            e911_address: number.e911_address.map(|a| a.into()),
            e911_callback: number.e911_callback,
            cnam: number.cnam,
            spam_score: number.spam_score,
            location_id: number.location_id.map(|id| id.to_string()),
            site_id: number.site_id.map(|id| id.to_string()),
            pstn_account_id: number.pstn_account_id.clone(),
            provider: number.provider.as_ref().map(ProviderView::from),
            carrier: number.carrier,
            lrn: number.lrn,
            rate_center: number.rate_center,
            acquired_at: number.acquired_at,
            activated_at: number.activated_at,
            recording_enabled: number.recording_enabled,
            block_anonymous: number.block_anonymous,
            tags: number.tags,
            created_at: number.created_at,
            updated_at: number.updated_at,
        }
    }
}

/// Create phone number request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreatePhoneNumberRequest {
    pub e164: String,
    #[serde(default = "default_tenant_id")]
    pub tenant_id: TenantId,
    pub e911_address: Option<E911AddressResponse>,
    pub e911_callback: Option<String>,
    pub cnam: Option<String>,
    pub carrier: Option<String>,
    pub tags: Option<Vec<String>>,
    pub location_id: Option<String>,
    /// The site whose phones answer this number; empty to answer it here.
    pub site_id: Option<String>,
}

fn default_tenant_id() -> TenantId {
    TenantId::nil()
}

fn ensure_phone_number_in_tenant(
    number: PhoneNumber,
    tenant_id: &TenantId,
    id: &PhoneNumberId,
) -> Result<PhoneNumber, ApiError> {
    if &number.tenant_id == tenant_id {
        Ok(number)
    } else {
        Err(ApiError::NotFound(format!("Phone number {} not found", id)))
    }
}

/// Update phone number request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdatePhoneNumberRequest {
    pub state: Option<String>,
    pub e911_address: Option<E911AddressResponse>,
    pub e911_callback: Option<String>,
    pub cnam: Option<String>,
    pub recording_enabled: Option<bool>,
    pub block_anonymous: Option<bool>,
    pub allow_list: Option<Vec<String>>,
    pub block_list: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub location_id: Option<String>,
    /// The site whose phones answer this number; empty to answer it here.
    pub site_id: Option<String>,
}

/// The site a number is answered at, checked to be the tenant's; an empty
/// value is none (`docs/HYBRID_CONTROL_PLANE.md` §3.6).
async fn site_for_number(
    storage: &fcp_core::DynStorage,
    tenant: &crate::auth::TenantContext,
    site: &str,
) -> Result<Option<fcp_core::SiteId>, ApiError> {
    let site = site.trim();
    if site.is_empty() {
        return Ok(None);
    }
    let site_id = fcp_core::SiteId::from_str(site)
        .map_err(|e| ApiError::BadRequest(format!("Invalid site_id: {e}")))?;
    let found = storage
        .get_site(&site_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get site: {e}")))?
        .ok_or_else(|| ApiError::BadRequest(format!("Site {site_id} not found")))?;
    if found.tenant_id != tenant.0 {
        return Err(ApiError::BadRequest(format!(
            "Site {site_id} is not in the authenticated tenant"
        )));
    }
    Ok(Some(site_id))
}

/// List phone numbers.
#[utoipa::path(
    get,
    path = "/api/v1/phone-numbers",
    tag = "phone_numbers",
    operation_id = "phone_numbers_list_phone_numbers",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PhoneNumberResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_phone_numbers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberRead,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let tenant_id = tenant.0;

    let numbers = storage
        .list_phone_numbers(&tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list phone numbers: {}", e)))?;

    let response: Vec<PhoneNumberResponse> = numbers.into_iter().map(|n| n.into()).collect();

    info!("Listed {} phone numbers", response.len());
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.e164, r.id),
    )?))
}

/// Get phone number by ID.
#[utoipa::path(
    get,
    path = "/api/v1/phone-numbers/{id}",
    tag = "phone_numbers",
    operation_id = "phone_numbers_get_phone_number",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneNumberResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PhoneNumberResponse>, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberRead,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    let number = storage
        .get_phone_number(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get phone number: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Phone number {} not found", id)))
        .and_then(|number| ensure_phone_number_in_tenant(number, &tenant.0, &id))?;

    Ok(Json(number.into()))
}

/// Create phone number.
#[utoipa::path(
    post,
    path = "/api/v1/phone-numbers",
    tag = "phone_numbers",
    operation_id = "phone_numbers_create_phone_number",
    request_body = CreatePhoneNumberRequest,
    responses(
        (status = 201, description = "OK", body = PhoneNumberResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<CreatePhoneNumberRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberCreate,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    // Parse and validate E.164
    let mut number = PhoneNumber::new(req.e164.clone(), tenant.0)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number: {}", e)))?;

    // Set optional fields
    if let Some(e911) = req.e911_address {
        number.e911_address = Some(e911.into());
    }
    number.e911_callback = req.e911_callback;

    if let Some(cnam) = req.cnam {
        number
            .set_cnam(cnam)
            .map_err(|e| ApiError::BadRequest(format!("Invalid CNAM: {}", e)))?;
    }

    number.carrier = req.carrier;
    if let Some(tags) = req.tags {
        number.tags = tags;
    }
    if let Some(ref loc_id) = req.location_id {
        if !loc_id.is_empty() {
            let location_id = LocationId::from_str(loc_id)
                .map_err(|e| ApiError::BadRequest(format!("Invalid location_id: {}", e)))?;
            let location = storage
                .get_location(&location_id)
                .await
                .map_err(|e| ApiError::Internal(format!("Failed to get location: {}", e)))?
                .ok_or_else(|| {
                    ApiError::BadRequest(format!("Location {} not found", location_id))
                })?;
            if location.tenant_id != tenant.0 {
                return Err(ApiError::BadRequest(format!(
                    "Location {} is not in the authenticated tenant",
                    location_id
                )));
            }
            number.location_id = Some(location_id);
        }
    }
    if let Some(ref site) = req.site_id {
        number.site_id = site_for_number(storage, &tenant, site).await?;
    }

    // Store the phone number
    storage
        .put_phone_number(number.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create phone number: {}", e)))?;

    info!("Created phone number {} ({})", number.id, number.e164);

    Ok((StatusCode::CREATED, Json(PhoneNumberResponse::from(number))))
}

/// Update phone number.
#[utoipa::path(
    patch,
    path = "/api/v1/phone-numbers/{id}",
    tag = "phone_numbers",
    operation_id = "phone_numbers_update_phone_number",
    params(("id" = String, Path)),
    request_body = UpdatePhoneNumberRequest,
    responses(
        (status = 200, description = "OK", body = PhoneNumberResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<UpdatePhoneNumberRequest>,
) -> Result<Json<PhoneNumberResponse>, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberUpdate,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    // Get existing number
    let mut number = storage
        .get_phone_number(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get phone number: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Phone number {} not found", id)))
        .and_then(|number| ensure_phone_number_in_tenant(number, &tenant.0, &id))?;

    // Update fields if provided
    // NOTE: State transitions are NOT allowed via PATCH to prevent bypassing lifecycle validation.
    // Use dedicated lifecycle endpoints instead:
    // - POST /phone-numbers/:id/activate - transitions to Active (requires E911 data)
    // Other state transitions (quarantine, ported, etc.) should also use dedicated endpoints with proper validation.
    if req.state.is_some() {
        return Err(ApiError::BadRequest(
            "State cannot be set directly via PATCH. Use lifecycle endpoints like POST /phone-numbers/:id/activate instead.".to_string()
        ));
    }

    if let Some(e911) = req.e911_address {
        // Editing the address clears its validation; re-sending the same
        // address keeps it (`docs/E911_BLOCK_2.md` §7).
        let mut address: fcp_core::E911Address = e911.into();
        address.carry_validation(number.e911_address.as_ref());
        number.e911_address = Some(address);
    }
    if req.e911_callback.is_some() {
        number.e911_callback = req.e911_callback;
    }
    let cnam_changed = req.cnam.is_some();
    if let Some(cnam) = req.cnam {
        number
            .set_cnam(cnam)
            .map_err(|e| ApiError::BadRequest(format!("Invalid CNAM: {}", e)))?;
    }
    if let Some(enabled) = req.recording_enabled {
        number.recording_enabled = enabled;
    }
    if let Some(enabled) = req.block_anonymous {
        number.block_anonymous = enabled;
    }
    if req.allow_list.is_some() {
        number.allow_list = req.allow_list.unwrap_or_default();
    }
    if req.block_list.is_some() {
        number.block_list = req.block_list.unwrap_or_default();
    }
    if req.tags.is_some() {
        number.tags = req.tags.unwrap_or_default();
    }
    if let Some(ref loc_id) = req.location_id {
        if loc_id.is_empty() {
            number.location_id = None;
        } else {
            let location_id = LocationId::from_str(loc_id)
                .map_err(|e| ApiError::BadRequest(format!("Invalid location_id: {}", e)))?;
            let location = storage
                .get_location(&location_id)
                .await
                .map_err(|e| ApiError::Internal(format!("Failed to get location: {}", e)))?
                .ok_or_else(|| {
                    ApiError::BadRequest(format!("Location {} not found", location_id))
                })?;
            if location.tenant_id != tenant.0 {
                return Err(ApiError::BadRequest(format!(
                    "Location {} is not in the authenticated tenant",
                    location_id
                )));
            }
            number.location_id = Some(location_id);
        }
    }
    if let Some(ref site) = req.site_id {
        number.site_id = site_for_number(storage, &tenant, site).await?;
    }

    // A provider's number: its emergency address registered and its caller
    // name listed with the provider (`docs/CLOUD_PSTN_PROVIDERS.md` §3.6).
    let mut pstn_event = None;
    if number.pstn_account_id.is_some() && number.provider.is_some() {
        let account =
            crate::v1::pstn_numbers::account_of_number(&state, &tenant.0, &number).await?;
        pstn_event =
            crate::pstn_emergency::on_change(&state, &account, &mut number, cnam_changed).await?;
    }

    // Update timestamp
    number.updated_at = std::time::SystemTime::now();

    // Store updated number
    storage
        .put_phone_number(number.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update phone number: {}", e)))?;

    info!("Updated phone number {} ({})", number.id, number.e164);
    if let Some(event) = pstn_event {
        crate::v1::pstn_numbers::publish(&state, event).await;
    }

    Ok(Json(number.into()))
}

/// Delete phone number.
#[utoipa::path(
    delete,
    path = "/api/v1/phone-numbers/{id}",
    tag = "phone_numbers",
    operation_id = "phone_numbers_delete_phone_number",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberDelete,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    let number = storage
        .get_phone_number(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get phone number: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Phone number {} not found", id)))
        .and_then(|number| ensure_phone_number_in_tenant(number, &tenant.0, &id))?;

    // A provider's number is released or detached, not deleted: deleting
    // it would leave it paid for and ringing nowhere. One the provider
    // would not deliver is only dismissed.
    if number.provider.as_ref().is_some_and(|p| {
        !matches!(
            p.state,
            fcp_core::phone_number::ProviderState::Failed { .. }
        )
    }) {
        return Err(ApiError::Conflict(
            "This number is held at a provider: release it there, or detach it from FCP".into(),
        ));
    }

    storage
        .delete_phone_number(&number.id)
        .await
        .map_err(ApiError::storage)?;

    info!("Deleted phone number {}", id);
    Ok(StatusCode::NO_CONTENT)
}

/// Activate phone number.
#[utoipa::path(
    post,
    path = "/api/v1/phone-numbers/{id}/activate",
    tag = "phone_numbers",
    operation_id = "phone_numbers_activate_phone_number",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneNumberResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn activate_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PhoneNumberResponse>, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberUpdate,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    // Get existing number
    let mut number = storage
        .get_phone_number(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get phone number: {}", e)))?
        .ok_or_else(|| ApiError::NotFound(format!("Phone number {} not found", id)))
        .and_then(|number| ensure_phone_number_in_tenant(number, &tenant.0, &id))?;

    // Activate the number
    number
        .activate()
        .map_err(|e| ApiError::BadRequest(format!("Failed to activate phone number: {}", e)))?;

    // Update timestamp
    number.updated_at = std::time::SystemTime::now();

    // Store updated number
    storage
        .put_phone_number(number.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update phone number: {}", e)))?;

    info!("Activated phone number {} ({})", number.id, number.e164);

    Ok(Json(number.into()))
}

// ============================================================================
// DID Inventory / Pool Number Endpoints
// ============================================================================

/// Query parameters for searching available pool phone numbers.
#[derive(Debug, Deserialize, utoipa::ToSchema, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchAvailableQuery {
    pub area_code: Option<String>,
    pub pattern: Option<String>,
    pub rate_center: Option<String>,
    pub limit: Option<usize>,
}

/// Search available pool phone numbers.
/// GET /phone-numbers/available?area_code=518&pattern=*7034&limit=20
#[utoipa::path(
    get,
    path = "/api/v1/phone-numbers/available",
    tag = "phone_numbers",
    operation_id = "phone_numbers_search_available_numbers",
    params(SearchAvailableQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PhoneNumberResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn search_available_numbers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(params): Query<SearchAvailableQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberRead,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let query = fcp_core::storage::AvailableNumberQuery {
        area_code: params.area_code,
        pattern: params.pattern,
        rate_center: params.rate_center,
        region: None,
        limit: params.limit.unwrap_or(50),
    };

    let numbers = storage
        .search_available_numbers(query)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    // A search, not a collection: the numbers the store offers, up to the
    // limit asked, and no next page.
    let response: Vec<PhoneNumberResponse> = numbers.into_iter().map(Into::into).collect();
    Ok(Json(crate::page::Page::new(response, None, None)))
}

/// Purchase (assign) a pool phone number to the caller's tenant.
/// POST /phone-numbers/:id/purchase
#[utoipa::path(
    post,
    path = "/api/v1/phone-numbers/{id}/purchase",
    tag = "phone_numbers",
    operation_id = "phone_numbers_purchase_phone_number",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PhoneNumberResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn purchase_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PhoneNumberResponse>, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberCreate,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    let acquired_at = SystemTime::now();
    let number = match storage
        .purchase_available_phone_number(&id, &tenant.0, acquired_at)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        Some(number) => number,
        None => {
            let existing = storage
                .get_phone_number(&id)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;
            if existing.is_none() {
                return Err(ApiError::NotFound("Phone number not found".into()));
            }
            return Err(ApiError::Conflict(
                "Phone number is not available for purchase".into(),
            ));
        }
    };

    info!(
        number = %number.e164,
        tenant = %number.tenant_id,
        "Phone number purchased"
    );
    Ok(Json(number.into()))
}

/// Release a phone number back to the pool; a cloud PSTN provider's
/// number back to the provider (`docs/CLOUD_PSTN_PROVIDERS.md` §3.4), with
/// the number typed back as `confirm` and `pstn_manage`.
/// POST /phone-numbers/:id/release
#[utoipa::path(
    post,
    path = "/api/v1/phone-numbers/{id}/release",
    tag = "phone_numbers",
    operation_id = "phone_numbers_release_phone_number",
    params(("id" = String, Path)),
    request_body(content = Option<crate::v1::pstn_numbers::ReleaseNumber>),
    responses(
        (status = 200, description = "Released"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn release_phone_number(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    body: Option<Json<crate::v1::pstn_numbers::ReleaseNumber>>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(
        &identity,
        Permission::PhoneNumberDelete,
        state.deployment_mode,
    )?;
    let storage = require_storage!(state);

    let id = PhoneNumberId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {}", e)))?;

    let mut number = storage
        .get_phone_number(&id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Phone number not found".into()))?;

    // Verify the number belongs to the caller's tenant
    if number.tenant_id != tenant.0 {
        return Err(ApiError::NotFound("Phone number not found".into()));
    }

    // A number still answering a line goes back only once its line is
    // gone: its binding, the per-number settings on it and the mailbox
    // under it are the tenant's, and would route the next owner's calls
    // to this tenant's people.
    if storage
        .get_line_binding_by_phone_number(&number.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .is_some()
    {
        return Err(ApiError::Conflict(
            "Phone number is bound to a line; delete its line binding first".into(),
        ));
    }

    // A provider's number goes back to the provider, not to the pool.
    if number.pstn_account_id.is_some() {
        crate::auth::check_permission(&identity, Permission::PstnManage, state.deployment_mode)?;
        crate::v1::pstn_numbers::release(
            &state,
            &tenant.0,
            number,
            body.as_ref().and_then(|b| b.confirm.as_deref()),
        )
        .await?;
        return Ok(StatusCode::OK);
    }

    // What the tenant set on the number goes with the tenant; what the
    // carrier says about it stays with the number.
    number.tenant_id = TenantId::nil();
    number.state = fcp_core::NumberState::Available;
    number.e911_address = None;
    number.e911_callback = None;
    number.cnam = None;
    number.activated_at = None;
    number.recording_enabled = false;
    number.block_anonymous = false;
    number.allow_list.clear();
    number.block_list.clear();
    number.tags.clear();
    number.location_id = None;
    number.site_id = None;
    number.updated_at = SystemTime::now();

    storage
        .put_phone_number(number.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!(number = %number.e164, "Phone number released to pool");
    Ok(StatusCode::OK)
}
