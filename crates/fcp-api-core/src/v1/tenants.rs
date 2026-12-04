//! API endpoints for tenant management

use crate::auth::AuthIdentity;
use crate::{error::ApiError, state::ApiState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::{CredentialStore, Tenant, TenantId, TenantStatus, TenantStore};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::time::SystemTime;

/// Require a platform-level admin identity for tenant lifecycle operations.
///
/// Tenant CRUD (create/delete) is strictly a super_admin / static-token
/// operation. Tenant admins may view and update their own tenant, but must
/// never be able to create sibling tenants or delete a tenant — that would
/// let a tenant-scoped admin operate outside their scope.
fn require_platform(identity: Option<&AuthIdentity>) -> Result<(), ApiError> {
    if let Some(id) = identity {
        if !id.is_platform_admin() {
            return Err(ApiError::Forbidden(
                "Platform admin access required".to_string(),
            ));
        }
    }
    Ok(())
}

/// Require that the caller can see the given tenant.
///
/// Platform admins see every tenant. Any other identity (tenant_admin,
/// telecom_admin, ...) may only act on their own tenant. Callers without
/// an identity at all (auth disabled in dev) are allowed through.
fn require_tenant_access(
    identity: Option<&AuthIdentity>,
    target: &TenantId,
) -> Result<(), ApiError> {
    let Some(id) = identity else { return Ok(()) };
    if id.is_platform_admin() {
        return Ok(());
    }
    match id.tenant_id() {
        Some(own) if own == target => Ok(()),
        _ => Err(ApiError::Forbidden(
            "Cannot access resources in another tenant".to_string(),
        )),
    }
}

/// Helper macro to get storage or return error.
macro_rules! require_storage {
    ($state:expr) => {
        $state.storage.as_ref().ok_or_else(|| {
            ApiError::NotFound("Tenant management requires registrar to be enabled".to_string())
        })?
    };
}

/// Response for tenant API calls
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TenantResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub max_users: Option<u32>,
    pub max_phone_numbers: Option<u32>,
    pub max_concurrent_calls: Option<u32>,
    pub billing_id: Option<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
    #[serde(default, with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub trial_expires_at: Option<u64>,
    pub metadata: Option<String>,
    /// SIP domains claimed by this tenant. See `Tenant::sip_domains`.
    pub sip_domains: Vec<String>,
    /// Whether this tenant's calls may leave on the platform's trunks when
    /// it has none of its own that can take them (`docs/TENANT_TRUNKS.md`).
    pub platform_trunk_fallback: bool,
    /// Country, timezone and number-range overrides
    /// (`docs/ENTERPRISE_CALLING.md` §3.7).
    pub calling: fcp_core::TenantCalling,
    /// Email domains whose people are this tenant's
    /// (`docs/IDENTITY_AND_DEVICES.md` phase 2).
    pub login_domains: Vec<String>,
    /// How the tenant's people may sign in.
    pub sign_in: fcp_core::TenantSignIn,
    /// What happens to a deleted user (`docs/USERS.md` §4).
    pub offboarding: fcp_core::TenantOffboarding,
    /// What the tenant's people see of each other (`/me/directory`).
    pub directory: fcp_core::TenantDirectory,
    /// Whether its users may name their own lines.
    pub lines: fcp_core::tenant::TenantLines,
    /// Whether its people's apps may capture calls, and how captures are
    /// kept.
    pub diagnostics: fcp_core::tenant::TenantDiagnostics,
    /// Whether its people's calls may carry video, and what a phone may
    /// send (`docs/SOFTPHONE_VIDEO.md` §2.7).
    pub video: fcp_core::tenant::TenantVideo,
    /// How the tenant's phones fetch their configuration
    /// (`docs/PROVISIONING.md` §3).
    pub provisioning: fcp_core::provisioning::TenantProvisioning,
}

impl From<Tenant> for TenantResponse {
    fn from(tenant: Tenant) -> Self {
        Self {
            id: tenant.id.to_string(),
            name: tenant.name,
            description: tenant.description,
            status: tenant.status.to_string().to_lowercase(),
            contact_email: tenant.contact_email,
            contact_phone: tenant.contact_phone,
            max_users: tenant.max_users,
            max_phone_numbers: tenant.max_phone_numbers,
            max_concurrent_calls: tenant.max_concurrent_calls,
            billing_id: tenant.billing_id,
            created_at: tenant
                .created_at
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            updated_at: tenant
                .updated_at
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            trial_expires_at: tenant.trial_expires_at.and_then(|t| {
                t.duration_since(SystemTime::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs())
            }),
            metadata: tenant.metadata,
            sip_domains: tenant.sip_domains,
            platform_trunk_fallback: tenant.platform_trunk_fallback,
            calling: tenant.calling,
            login_domains: tenant.login_domains,
            sign_in: tenant.sign_in,
            offboarding: tenant.offboarding,
            provisioning: tenant.provisioning,
            directory: tenant.directory,
            lines: tenant.lines,
            diagnostics: tenant.diagnostics,
            video: tenant.video,
        }
    }
}

/// Request to create a new tenant
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateTenantRequest {
    pub name: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub max_users: Option<u32>,
    pub max_phone_numbers: Option<u32>,
    pub max_concurrent_calls: Option<u32>,
    pub billing_id: Option<String>,
    #[serde(default, with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub trial_expires_at: Option<u64>,
    pub metadata: Option<String>,
    /// SIP domains to claim on behalf of the new tenant.
    #[serde(default)]
    pub sip_domains: Vec<String>,
    /// Whether the platform's trunks may carry this tenant's calls when it
    /// has none of its own that can (`docs/TENANT_TRUNKS.md` §5). True
    /// unless said otherwise.
    #[serde(default)]
    pub platform_trunk_fallback: Option<bool>,
    /// How the tenant dials and keeps time.
    #[serde(default)]
    pub calling: Option<fcp_core::TenantCalling>,
    /// Email domains whose people are this tenant's.
    #[serde(default)]
    pub login_domains: Vec<String>,
    /// How the tenant's people may sign in.
    #[serde(default)]
    pub sign_in: Option<fcp_core::TenantSignIn>,
    /// The grace period before a deleted user is purged (a new tenant has
    /// no users to name as a meetings owner).
    #[serde(default)]
    pub offboarding: Option<fcp_core::TenantOffboarding>,
    /// What the tenant's people see of each other; unset, they see the
    /// directory.
    #[serde(default)]
    pub directory: Option<fcp_core::TenantDirectory>,
    /// Whether its users may name their own lines; unset, they may not.
    #[serde(default)]
    pub lines: Option<fcp_core::tenant::TenantLines>,
    /// Captures from its people's apps; unset, none may be taken.
    #[serde(default)]
    pub diagnostics: Option<fcp_core::tenant::TenantDiagnostics>,
    /// Video on its calls; unset, calls carry it.
    #[serde(default)]
    pub video: Option<fcp_core::tenant::TenantVideo>,
    /// How the tenant's phones fetch their configuration.
    #[serde(default)]
    pub provisioning: Option<fcp_core::provisioning::TenantProvisioning>,
}

/// Request to update a tenant
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateTenantRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub max_users: Option<u32>,
    pub max_phone_numbers: Option<u32>,
    pub max_concurrent_calls: Option<u32>,
    pub billing_id: Option<String>,
    #[serde(default, with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub trial_expires_at: Option<u64>,
    pub metadata: Option<String>,
    /// Full replacement for the tenant's SIP domain list. Use `None` to
    /// leave the list alone; use `Some(vec![])` to clear it.
    pub sip_domains: Option<Vec<String>>,
    /// Whether the platform's trunks may carry this tenant's calls.
    pub platform_trunk_fallback: Option<bool>,
    /// Replaces the tenant's calling defaults whole when given.
    pub calling: Option<fcp_core::TenantCalling>,
    /// Replaces the tenant's login domains whole. A platform admin's to
    /// set: a domain decides where a person's sign-in goes.
    pub login_domains: Option<Vec<String>>,
    /// Replaces how the tenant's people may sign in.
    pub sign_in: Option<fcp_core::TenantSignIn>,
    /// Replaces what happens to a deleted user.
    pub offboarding: Option<fcp_core::TenantOffboarding>,
    /// Replaces what the tenant's people see of each other.
    #[serde(default)]
    pub directory: Option<fcp_core::TenantDirectory>,
    /// Replaces whether its users may name their own lines.
    #[serde(default)]
    pub lines: Option<fcp_core::tenant::TenantLines>,
    /// Replaces its word on captures.
    #[serde(default)]
    pub diagnostics: Option<fcp_core::tenant::TenantDiagnostics>,
    /// Replaces its word on video.
    #[serde(default)]
    pub video: Option<fcp_core::tenant::TenantVideo>,
    /// Replaces how the tenant's phones fetch their configuration.
    pub provisioning: Option<fcp_core::provisioning::TenantProvisioning>,
}

/// A tenant's offboarding as stored: the grace period within bounds, and
/// a meetings owner who is one of the tenant's users, not deprovisioned.
async fn normalize_offboarding(
    storage: &fcp_core::DynStorage,
    tenant_id: Option<&TenantId>,
    mut offboarding: fcp_core::TenantOffboarding,
) -> Result<fcp_core::TenantOffboarding, ApiError> {
    if offboarding.grace_days > fcp_core::tenant::MAX_GRACE_DAYS {
        return Err(ApiError::BadRequest(format!(
            "offboarding.grace_days must be at most {}",
            fcp_core::tenant::MAX_GRACE_DAYS
        )));
    }
    offboarding.meetings_owner = offboarding
        .meetings_owner
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());
    if let Some(owner) = &offboarding.meetings_owner {
        let user = match tenant_id {
            Some(tenant_id) => storage.get_user_in_tenant(owner, tenant_id).await?,
            None => None,
        };
        if !user.is_some_and(|u| !u.is_deprovisioned()) {
            return Err(ApiError::BadRequest(format!(
                "offboarding.meetings_owner: '{owner}' is not one of the tenant's users"
            )));
        }
    }
    Ok(offboarding)
}

/// A tenant's calling defaults as stored: the country upper-cased, blanks
/// cleared, the hold music a prompt of the tenant or `none`, and the whole
/// validated.
async fn normalize_calling(
    state: &ApiState,
    tenant: &fcp_core::TenantId,
    mut calling: fcp_core::TenantCalling,
) -> Result<fcp_core::TenantCalling, ApiError> {
    calling.hold_music = match calling.hold_music.take() {
        Some(given) => super::calling::hold_music_choice(state, tenant, &given).await?,
        None => None,
    };
    calling.country = calling
        .country
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty());
    calling.timezone = calling
        .timezone
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    calling.main_number = calling
        .main_number
        .map(|n| n.trim().replace([' ', '-', '(', ')'], ""))
        .filter(|n| !n.is_empty());
    calling.validate().map_err(ApiError::BadRequest)?;
    // The main number is one of the tenant's own.
    if let (Some(n), Some(storage)) = (&calling.main_number, state.storage.as_ref()) {
        use fcp_core::storage::PhoneNumberStore;
        let own = storage
            .get_phone_number_by_e164(n)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .is_some_and(|p| &p.tenant_id == tenant);
        if !own {
            return Err(ApiError::BadRequest(format!(
                "main_number {n} is not one of the tenant's numbers"
            )));
        }
    }
    Ok(calling)
}

/// Normalize and validate a list of user-supplied SIP domains.
///
/// Returns a deduplicated, lowercased, trimmed list. Rejects entries that
/// are numeric IP literals, `localhost`, or contain characters that clearly
/// can't appear in a hostname — these belong on the compatibility fallback
/// path, not in the allowlist.
fn normalize_sip_domains(input: &[String]) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = Vec::with_capacity(input.len());
    for raw in input {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        // Reject host literals — the resolver handles IP/localhost via
        // the compatibility fallback and listing them here would shadow
        // the real allowlist semantics.
        if lower == "localhost" || lower.parse::<std::net::IpAddr>().is_ok() {
            return Err(ApiError::BadRequest(format!(
                "'{}' is a host literal and cannot be added to sip_domains. \
                 IP-addressed devices are handled by the server's default tenant fallback.",
                raw
            )));
        }

        // Very light syntactic check: no whitespace, no SIP separators.
        if lower
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '@' | ':' | '/' | '<' | '>' | ',' | ';'))
        {
            return Err(ApiError::BadRequest(format!(
                "'{}' is not a valid SIP domain (whitespace or SIP separator characters are not allowed)",
                raw
            )));
        }

        if !out.contains(&lower) {
            out.push(lower);
        }
    }
    Ok(out)
}

/// Login domains as stored: normalized, without duplicates.
fn normalize_login_domains(input: &[String]) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = Vec::new();
    for raw in input.iter().filter(|d| !d.trim().is_empty()) {
        let domain = fcp_core::normalize_login_domain(raw).map_err(ApiError::BadRequest)?;
        if !out.contains(&domain) {
            out.push(domain);
        }
    }
    Ok(out)
}

/// No other tenant claims any of `domains` as a login domain.
async fn ensure_login_domains_unique<S: fcp_core::TenantStore + ?Sized>(
    storage: &S,
    domains: &[String],
    exclude: Option<&TenantId>,
) -> Result<(), ApiError> {
    for d in domains {
        if let Some(existing) = storage.get_tenant_by_login_domain(d).await? {
            if exclude != Some(&existing.id) {
                return Err(ApiError::Conflict(format!(
                    "Login domain '{}' is already claimed by tenant '{}'",
                    d, existing.name
                )));
            }
        }
    }
    Ok(())
}

/// A sign-in policy the tenant's people can live with: a password is the
/// only way in until the tenant has an identity provider, so it cannot be
/// taken from them before then.
/// Passwords can be kept from a tenant's people only once they have an
/// identity provider to sign in with instead (`docs/IDENTITY_AND_DEVICES.md`
/// phase 3); a platform super admin is never shut out either way.
fn check_sign_in(sign_in: &fcp_core::TenantSignIn, has_provider: bool) -> Result<(), ApiError> {
    if sign_in.password_login != fcp_core::PasswordLogin::Allowed && !has_provider {
        return Err(ApiError::BadRequest(
            "password_login can be restricted once the tenant has an enabled identity provider to sign in with; it has none".to_string(),
        ));
    }
    Ok(())
}

/// Ensure no other tenant already claims any of `domains`. Pass the
/// tenant id being updated (or `None` for creates) to exclude self-matches.
async fn ensure_sip_domains_unique<S: fcp_core::TenantStore + ?Sized>(
    storage: &S,
    domains: &[String],
    exclude: Option<&TenantId>,
) -> Result<(), ApiError> {
    for d in domains {
        if let Some(existing) = storage.get_tenant_by_sip_domain(d).await? {
            if exclude != Some(&existing.id) {
                return Err(ApiError::Conflict(format!(
                    "SIP domain '{}' is already claimed by tenant '{}'",
                    d, existing.name
                )));
            }
        }
    }
    Ok(())
}

/// List all tenants
///
/// Platform admins see every tenant. Tenant-scoped identities (including
/// the new tenant_admin role) only see their own tenant so they can render
/// their own tenant card in the admin UI without learning about siblings.
#[utoipa::path(
    get,
    path = "/api/v1/tenants",
    tag = "tenants",
    operation_id = "tenants_list_tenants",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<TenantResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_tenants(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<Json<crate::page::Page<TenantResponse>>, ApiError> {
    let storage = require_storage!(state);
    let identity_ref = identity.as_ref().map(|ext| &ext.0);

    let tenants = if identity_ref.is_none_or(|id| id.is_platform_admin()) {
        storage.list_tenants().await?
    } else {
        // Tenant-scoped identities can only see themselves.
        match identity_ref.and_then(|id| id.tenant_id()) {
            Some(own) => match storage.get_tenant(own).await? {
                Some(t) => vec![t],
                None => vec![],
            },
            None => vec![],
        }
    };

    let response: Vec<TenantResponse> = tenants.into_iter().map(|t| t.into()).collect();
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name, r.id),
    )?))
}

/// Get a specific tenant by ID
///
/// Tenant-scoped identities may only load their own tenant.
#[utoipa::path(
    get,
    path = "/api/v1/tenants/{id}",
    tag = "tenants",
    operation_id = "tenants_get_tenant",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = TenantResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_tenant(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    Path(id): Path<String>,
) -> Result<Json<TenantResponse>, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = TenantId::from_str(&id)
        .map_err(|_| ApiError::BadRequest("Invalid tenant ID format".to_string()))?;
    require_tenant_access(identity.as_ref().map(|ext| &ext.0), &tenant_id)?;
    let tenant = stored_or_default(storage.get_tenant(&tenant_id).await?, &tenant_id)
        .ok_or_else(|| ApiError::NotFound(format!("Tenant {} not found", id)))?;
    Ok(Json(tenant.into()))
}

/// A tenant as stored; the default tenant, which has no row until
/// something is set on it, as it is by default.
fn stored_or_default(found: Option<Tenant>, id: &TenantId) -> Option<Tenant> {
    found.or_else(|| (*id == TenantId::nil()).then(Tenant::default_tenant))
}

/// Create a new tenant (platform admin only)
#[utoipa::path(
    post,
    path = "/api/v1/tenants",
    tag = "tenants",
    operation_id = "tenants_create_tenant",
    request_body = CreateTenantRequest,
    responses(
        (status = 201, description = "OK", body = TenantResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_tenant(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    Json(req): Json<CreateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(identity.as_ref().map(|ext| &ext.0))?;
    let storage = require_storage!(state);

    // Check if tenant name already exists
    if storage.get_tenant_by_name(&req.name).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "Tenant with name '{}' already exists",
            req.name
        )));
    }

    // Normalize and uniqueness-check any SIP domains the create provided.
    let sip_domains = normalize_sip_domains(&req.sip_domains)?;
    ensure_sip_domains_unique(storage.as_ref(), &sip_domains, None).await?;
    let login_domains = normalize_login_domains(&req.login_domains)?;
    ensure_login_domains_unique(storage.as_ref(), &login_domains, None).await?;
    let sign_in = req.sign_in.clone().unwrap_or_default();
    // A new tenant has no identity provider yet.
    check_sign_in(&sign_in, false)?;
    let offboarding =
        normalize_offboarding(storage, None, req.offboarding.clone().unwrap_or_default()).await?;

    let now = SystemTime::now();
    let status = if let Some(status_str) = &req.status {
        match status_str.to_lowercase().as_str() {
            "active" => TenantStatus::Active,
            "suspended" => TenantStatus::Suspended,
            "trial" => TenantStatus::Trial,
            "closed" => TenantStatus::Closed,
            _ => {
                return Err(ApiError::BadRequest(format!(
                    "Invalid status '{}'. Must be one of: active, suspended, trial, closed",
                    status_str
                )))
            }
        }
    } else {
        TenantStatus::Active
    };

    let trial_expires_at = req
        .trial_expires_at
        .map(|secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs));

    // A new tenant has no prompts yet: its hold music is `none` or unset.
    let id = TenantId::new();
    let calling = normalize_calling(&state, &id, req.calling.clone().unwrap_or_default()).await?;
    let tenant = Tenant {
        id,
        name: req.name,
        description: req.description,
        status,
        contact_email: req.contact_email,
        contact_phone: req.contact_phone,
        max_users: req.max_users,
        max_phone_numbers: req.max_phone_numbers,
        max_concurrent_calls: req.max_concurrent_calls,
        billing_id: req.billing_id,
        created_at: now,
        updated_at: now,
        trial_expires_at,
        metadata: req.metadata,
        sip_domains,
        platform_trunk_fallback: req.platform_trunk_fallback.unwrap_or(true),
        calling,
        login_domains,
        sign_in,
        offboarding,
        directory: req.directory.clone().unwrap_or_default(),
        lines: req.lines.clone().unwrap_or_default(),
        diagnostics: checked_diagnostics(req.diagnostics.clone().unwrap_or_default())?,
        video: checked_video(req.video.clone().unwrap_or_default())?,
        voicemail_pin: None,
        provisioning: req
            .provisioning
            .clone()
            .unwrap_or_default()
            .normalized()
            .map_err(|e| ApiError::BadRequest(format!("provisioning: {e}")))?,
    };

    storage.put_tenant(tenant.clone()).await?;

    let response: TenantResponse = tenant.into();
    // The row is the new tenant's: its administrators see it was made.
    Ok((
        StatusCode::CREATED,
        Extension(crate::audit::AuditScope::Tenant(id)),
        Json(response),
    ))
}

/// Update an existing tenant
///
/// Tenant admins may update their own tenant (name, contact info, etc.)
/// but not cross-tenant. Platform admins may update any tenant.
#[utoipa::path(
    put,
    path = "/api/v1/tenants/{id}",
    tag = "tenants",
    operation_id = "tenants_update_tenant",
    params(("id" = String, Path)),
    request_body = UpdateTenantRequest,
    responses(
        (status = 200, description = "OK", body = TenantResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_tenant(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    Path(id): Path<String>,
    Json(req): Json<UpdateTenantRequest>,
) -> Result<Json<TenantResponse>, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = TenantId::from_str(&id)
        .map_err(|_| ApiError::BadRequest("Invalid tenant ID format".to_string()))?;
    require_tenant_access(identity.as_ref().map(|ext| &ext.0), &tenant_id)?;

    // Get existing tenant; the default tenant's row is made by its first
    // update.
    let mut tenant = stored_or_default(storage.get_tenant(&tenant_id).await?, &tenant_id)
        .ok_or_else(|| ApiError::NotFound(format!("Tenant {} not found", id)))?;

    // Update fields if provided
    if let Some(name) = req.name {
        // Check if new name conflicts with another tenant
        if let Some(existing) = storage.get_tenant_by_name(&name).await? {
            if existing.id != tenant.id {
                return Err(ApiError::Conflict(format!(
                    "Tenant with name '{}' already exists",
                    name
                )));
            }
        }
        tenant.name = name;
    }

    if let Some(description) = req.description {
        tenant.description = Some(description);
    }

    if let Some(status_str) = req.status {
        tenant.status = match status_str.to_lowercase().as_str() {
            "active" => TenantStatus::Active,
            "suspended" => TenantStatus::Suspended,
            "trial" => TenantStatus::Trial,
            "closed" => TenantStatus::Closed,
            _ => {
                return Err(ApiError::BadRequest(format!(
                    "Invalid status '{}'. Must be one of: active, suspended, trial, closed",
                    status_str
                )))
            }
        };
    }

    if let Some(contact_email) = req.contact_email {
        tenant.contact_email = Some(contact_email);
    }

    if let Some(contact_phone) = req.contact_phone {
        tenant.contact_phone = Some(contact_phone);
    }

    if let Some(max_users) = req.max_users {
        tenant.max_users = Some(max_users);
    }

    if let Some(max_phone_numbers) = req.max_phone_numbers {
        tenant.max_phone_numbers = Some(max_phone_numbers);
    }

    if let Some(max_concurrent_calls) = req.max_concurrent_calls {
        tenant.max_concurrent_calls = Some(max_concurrent_calls);
    }

    if let Some(billing_id) = req.billing_id {
        tenant.billing_id = Some(billing_id);
    }

    if let Some(trial_expires_at_secs) = req.trial_expires_at {
        tenant.trial_expires_at =
            Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(trial_expires_at_secs));
    }

    if let Some(metadata) = req.metadata {
        tenant.metadata = Some(metadata);
    }

    if let Some(raw_domains) = req.sip_domains {
        let normalized = normalize_sip_domains(&raw_domains)?;
        ensure_sip_domains_unique(storage.as_ref(), &normalized, Some(&tenant.id)).await?;
        tenant.sip_domains = normalized;
    }

    if let Some(raw_domains) = req.login_domains {
        // A domain decides where a person's sign-in goes: the platform's.
        require_platform(identity.as_ref().map(|ext| &ext.0))?;
        let normalized = normalize_login_domains(&raw_domains)?;
        ensure_login_domains_unique(storage.as_ref(), &normalized, Some(&tenant.id)).await?;
        tenant.login_domains = normalized;
    }

    if let Some(sign_in) = req.sign_in {
        let has_provider = match storage.identity_store() {
            Some(store) => store
                .list_identity_providers(&tenant.id)
                .await?
                .iter()
                .any(|p| p.enabled),
            None => false,
        };
        check_sign_in(&sign_in, has_provider)?;
        tenant.sign_in = sign_in;
    }

    let fallback_changed = req
        .platform_trunk_fallback
        .is_some_and(|fallback| fallback != tenant.platform_trunk_fallback);
    if let Some(fallback) = req.platform_trunk_fallback {
        tenant.platform_trunk_fallback = fallback;
    }

    if let Some(calling) = req.calling {
        tenant.calling = normalize_calling(&state, &tenant.id, calling).await?;
    }

    if let Some(offboarding) = req.offboarding {
        tenant.offboarding = normalize_offboarding(storage, Some(&tenant.id), offboarding).await?;
    }
    if let Some(directory) = req.directory {
        tenant.directory = directory;
    }
    if let Some(lines) = req.lines {
        tenant.lines = lines;
    }
    if let Some(diagnostics) = req.diagnostics {
        tenant.diagnostics = checked_diagnostics(diagnostics)?;
    }
    if let Some(video) = req.video {
        tenant.video = checked_video(video)?;
    }

    if let Some(provisioning) = req.provisioning {
        tenant.provisioning = provisioning
            .normalized()
            .map_err(|e| ApiError::BadRequest(format!("provisioning: {e}")))?;
    }

    tenant.updated_at = SystemTime::now();

    storage.put_tenant(tenant.clone()).await?;

    // Whether the platform's trunks may carry this tenant's calls is part of
    // what a node routes by (`docs/TENANT_TRUNKS.md` §4), so a change to it
    // is a trunk change.
    if fallback_changed {
        crate::v1::trunks::announce_trunk_change(&state, "platform_trunk_fallback", tenant.id)
            .await;
    }

    Ok(Json(tenant.into()))
}

/// Delete a tenant (platform admin only). A request, not a statement
/// (`docs/COMPLIANCE_FOLLOWUPS.md` §4): refused with `409` while a legal
/// hold is active; otherwise the tenant is closed and `202` returns the
/// tenant deletion request, which `fcp-admin` runs — every row of the
/// tenant removed, the tenant last. Its progress is at
/// `/compliance/subject-requests/:id` in the tenant.
#[utoipa::path(
    delete,
    path = "/api/v1/tenants/{id}",
    tag = "tenants",
    operation_id = "tenants_delete_tenant",
    params(("id" = String, Path)),
    responses(
        (status = 202, description = "Deletion filed as a subject request", body = crate::v1::compliance::SubjectRequestResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_tenant(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    Path(id): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    use fcp_core::subject_request::{SubjectRequest, SubjectRequestKind, SubjectRequestStatus};

    require_platform(identity.as_ref().map(|ext| &ext.0))?;

    let storage = require_storage!(state);
    let tenant_id = TenantId::from_str(&id)
        .map_err(|_| ApiError::BadRequest("Invalid tenant ID format".to_string()))?;
    // The default tenant is a single-tenant deployment's everything; its row
    // holds only its settings, and deleting the tenant would erase it all.
    if tenant_id == TenantId::nil() {
        return Err(ApiError::BadRequest(
            "The default tenant cannot be deleted".to_string(),
        ));
    }

    let Some(mut tenant) = storage.get_tenant(&tenant_id).await? else {
        return Err(ApiError::NotFound(format!("Tenant {} not found", id)));
    };

    // Without the compliance store there is no worker to hand it to.
    let Some(compliance) = storage.compliance_store() else {
        storage.delete_tenant(&tenant_id).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let holds = compliance
        .list_holds(&tenant_id, false)
        .await
        .map_err(ApiError::storage)?;
    if let Some(hold) = holds.first() {
        return Err(ApiError::Conflict(format!(
            "Tenant {id} is under legal hold {} ({}); release it first",
            hold.id, hold.matter
        )));
    }
    let open = compliance
        .list_subject_requests(&tenant_id, None, 1000)
        .await
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|r| r.kind == SubjectRequestKind::TenantDeletion && r.status.is_open());
    if let Some(request) = open {
        return Ok((
            StatusCode::ACCEPTED,
            Json(super::compliance::SubjectRequestResponse::from(request)),
        )
            .into_response());
    }

    let actor = identity
        .as_ref()
        .map(|Extension(i)| i.actor())
        .unwrap_or_else(|| "anonymous".to_string());
    let mut request = SubjectRequest::received(
        tenant_id,
        SubjectRequestKind::TenantDeletion,
        Vec::new(),
        actor.clone(),
        fcp_core::subject_request::DEFAULT_REQUEST_DAYS,
    );
    request.status = SubjectRequestStatus::Confirmed;
    request.confirmed_at = Some(std::time::SystemTime::now());
    request.confirmed_by = Some(actor);
    compliance
        .create_subject_request(&request)
        .await
        .map_err(ApiError::storage)?;
    tenant.status = fcp_core::tenant::TenantStatus::Closed;
    storage.put_tenant(tenant).await?;
    tracing::info!(tenant_id = %tenant_id, request = %request.id, "Tenant deletion requested");

    Ok((
        StatusCode::ACCEPTED,
        Json(super::compliance::SubjectRequestResponse::from(request)),
    )
        .into_response())
}

/// The tenant's latest deletion request (platform admin only), readable once
/// the tenant is gone.
///
/// GET /api/v1/tenants/:id/deletion
#[utoipa::path(
    get,
    path = "/api/v1/tenants/{id}/deletion",
    tag = "tenants",
    operation_id = "tenants_get_tenant_deletion",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = super::compliance::SubjectRequestResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_tenant_deletion(
    State(state): State<ApiState>,
    identity: Option<Extension<AuthIdentity>>,
    Path(id): Path<String>,
) -> Result<Json<super::compliance::SubjectRequestResponse>, ApiError> {
    use fcp_core::subject_request::SubjectRequestKind;

    require_platform(identity.as_ref().map(|ext| &ext.0))?;
    let storage = require_storage!(state);
    let tenant_id = TenantId::from_str(&id)
        .map_err(|_| ApiError::BadRequest("Invalid tenant ID format".to_string()))?;
    let compliance = storage
        .compliance_store()
        .ok_or_else(|| ApiError::NotFound("No tenant deletion requests here".to_string()))?;
    compliance
        .list_subject_requests(&tenant_id, None, 1000)
        .await
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|r| r.kind == SubjectRequestKind::TenantDeletion)
        .map(|r| Json(super::compliance::SubjectRequestResponse::from(r)))
        .ok_or_else(|| ApiError::NotFound(format!("Tenant {id} has no deletion request")))
}

/// A tenant's video settings, within their bounds.
fn checked_video(
    v: fcp_core::tenant::TenantVideo,
) -> Result<fcp_core::tenant::TenantVideo, ApiError> {
    use fcp_core::tenant::{VIDEO_SEND_HEIGHTS, VIDEO_SEND_KBPS};
    if !VIDEO_SEND_HEIGHTS.contains(&v.max_send_height) {
        return Err(ApiError::BadRequest(format!(
            "video.max_send_height is from {} to {}",
            VIDEO_SEND_HEIGHTS.start(),
            VIDEO_SEND_HEIGHTS.end()
        )));
    }
    if !VIDEO_SEND_KBPS.contains(&v.max_send_kbps) {
        return Err(ApiError::BadRequest(format!(
            "video.max_send_kbps is from {} to {}",
            VIDEO_SEND_KBPS.start(),
            VIDEO_SEND_KBPS.end()
        )));
    }
    Ok(v)
}

/// A tenant's capture settings, within their bounds.
fn checked_diagnostics(
    d: fcp_core::tenant::TenantDiagnostics,
) -> Result<fcp_core::tenant::TenantDiagnostics, ApiError> {
    use fcp_core::tenant::{MAX_CAPTURE_KEEP_DAYS, MAX_CAPTURE_MAX_MB};
    if !(1..=MAX_CAPTURE_MAX_MB).contains(&d.capture_max_mb) {
        return Err(ApiError::BadRequest(format!(
            "diagnostics.capture_max_mb is from 1 to {MAX_CAPTURE_MAX_MB}"
        )));
    }
    if !(1..=MAX_CAPTURE_KEEP_DAYS).contains(&d.capture_keep_days) {
        return Err(ApiError::BadRequest(format!(
            "diagnostics.capture_keep_days is from 1 to {MAX_CAPTURE_KEEP_DAYS}"
        )));
    }
    Ok(d)
}
