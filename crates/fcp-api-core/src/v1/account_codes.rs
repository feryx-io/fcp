//! A tenant's account codes (`docs/CONFIGURATION_IN_DATABASE.md` C9c2):
//! the policy saying which dialed numbers ask for which code, the client
//! matter codes, and the forced authorization codes. An authorization code
//! is a credential: it is written here and never read back — a response
//! names it, never shows it. A call manager reads all three when a call is
//! placed, so a change applies to the next call.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::account_codes::{
    AccountCodePolicy, AccountCodeStore, AuthorizationCode, ClientMatterCode, CodeRule,
};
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

fn store(state: &ApiState) -> Result<&Arc<dyn AccountCodeStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.account_code_store())
        .ok_or_else(|| ApiError::Internal("Account code store not configured".to_string()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn read(identity: &AuthIdentity, state: &ApiState) -> Result<(), ApiError> {
    crate::auth::check_permission(identity, Permission::RoutingRuleRead, state.deployment_mode)
}

fn manage(identity: &AuthIdentity, state: &ApiState) -> Result<(), ApiError> {
    crate::auth::check_permission(
        identity,
        Permission::RoutingRuleManage,
        state.deployment_mode,
    )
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

// ─── The policy ──────────────────────────────────────────────────────────

/// When one kind of code is asked for.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CodeRuleBody {
    /// Asked for at all.
    #[serde(default)]
    pub enabled: bool,
    /// The dialed numbers that ask: `_` then digits, `X` (any digit) and
    /// `N` (2–9); a prefix ending in `*`; or a number exactly.
    #[serde(default)]
    pub required_for: Vec<String>,
    /// How many digits the code has (1–16): the caller keys that many, or
    /// fewer and `#`.
    pub digits: u32,
}

impl From<CodeRule> for CodeRuleBody {
    fn from(r: CodeRule) -> Self {
        Self {
            enabled: r.enabled,
            required_for: r.required_for,
            digits: r.digits,
        }
    }
}

impl From<CodeRuleBody> for CodeRule {
    fn from(r: CodeRuleBody) -> Self {
        Self {
            enabled: r.enabled,
            required_for: r
                .required_for
                .into_iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
            digits: r.digits,
        }
    }
}

/// Which of the tenant's calls ask for which codes.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccountCodePolicyResponse {
    pub tenant_id: String,
    /// Client matter codes: with none listed, any code of `digits` digits
    /// is taken.
    pub cmc: CodeRuleBody,
    /// Forced authorization codes: with none listed, a call that asks for
    /// one is refused.
    pub fac: CodeRuleBody,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<AccountCodePolicy> for AccountCodePolicyResponse {
    fn from(p: AccountCodePolicy) -> Self {
        Self {
            tenant_id: p.tenant_id.to_string(),
            cmc: p.cmc.into(),
            fac: p.fac.into(),
            updated_at: secs(p.updated_at),
        }
    }
}

/// The policy, written whole.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountCodePolicyRequest {
    pub cmc: CodeRuleBody,
    pub fac: CodeRuleBody,
}

async fn policy_of(state: &ApiState, tenant: &TenantId) -> Result<AccountCodePolicy, ApiError> {
    Ok(store(state)?
        .get_account_code_policy(tenant)
        .await
        .map_err(internal)?
        .unwrap_or_else(|| AccountCodePolicy::off(*tenant)))
}

/// GET /api/v1/account-codes/policy — nothing asked for when never set.
#[utoipa::path(
    get,
    path = "/api/v1/account-codes/policy",
    tag = "pbx",
    operation_id = "account_code_policy_get",
    responses(
        (status = 200, description = "OK", body = AccountCodePolicyResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_policy(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
) -> Result<impl IntoResponse, ApiError> {
    read(&identity, &state)?;
    Ok(Json(AccountCodePolicyResponse::from(
        policy_of(&state, &tenant.0).await?,
    )))
}

/// PUT /api/v1/account-codes/policy
#[utoipa::path(
    put,
    path = "/api/v1/account-codes/policy",
    tag = "pbx",
    operation_id = "account_code_policy_put",
    request_body = AccountCodePolicyRequest,
    responses(
        (status = 200, description = "OK", body = AccountCodePolicyResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_policy(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<AccountCodePolicyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let policy = AccountCodePolicy {
        tenant_id: tenant.0,
        cmc: req.cmc.into(),
        fac: req.fac.into(),
        updated_at: SystemTime::now(),
    };
    policy.validate().map_err(ApiError::BadRequest)?;
    store(&state)?
        .put_account_code_policy(&policy)
        .await
        .map_err(internal)?;
    announce(
        &state,
        "account_code_policy",
        &tenant.0.to_string(),
        tenant.0,
    )
    .await;
    Ok(Json(AccountCodePolicyResponse::from(policy)))
}

// ─── Client matter codes ─────────────────────────────────────────────────

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ClientMatterCodeResponse {
    pub id: String,
    pub tenant_id: String,
    pub code: String,
    pub description: Option<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<ClientMatterCode> for ClientMatterCodeResponse {
    fn from(c: ClientMatterCode) -> Self {
        Self {
            id: c.id,
            tenant_id: c.tenant_id.to_string(),
            code: c.code,
            description: c.description,
            created_at: secs(c.created_at),
            updated_at: secs(c.updated_at),
        }
    }
}

/// A client matter code, written whole.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientMatterCodeRequest {
    /// Digits, unique in the tenant.
    pub code: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Why `code` cannot be kept beside the tenant's others.
pub(crate) fn matter_clash(code: &ClientMatterCode, others: &[ClientMatterCode]) -> Option<String> {
    others
        .iter()
        .find(|o| o.id != code.id && o.code == code.code)
        .map(|_| format!("the matter code {} exists already", code.code))
}

async fn save_matter(state: &ApiState, code: &ClientMatterCode) -> Result<(), ApiError> {
    code.validate().map_err(ApiError::BadRequest)?;
    let others = store(state)?
        .list_client_matter_codes(&code.tenant_id)
        .await
        .map_err(internal)?;
    if let Some(why) = matter_clash(code, &others) {
        return Err(ApiError::Conflict(why));
    }
    store(state)?
        .put_client_matter_code(code)
        .await
        .map_err(internal)?;
    announce(state, "client_matter_code", &code.id, code.tenant_id).await;
    Ok(())
}

fn apply_matter(code: &mut ClientMatterCode, req: ClientMatterCodeRequest) {
    code.code = req.code.trim().to_string();
    code.description = req
        .description
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
}

async fn owned_matter(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<ClientMatterCode, ApiError> {
    store(state)?
        .get_client_matter_code(tenant, id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Matter code {id} not found")))
}

/// GET /api/v1/account-codes/matter-codes
#[utoipa::path(
    get,
    path = "/api/v1/account-codes/matter-codes",
    tag = "pbx",
    operation_id = "matter_codes_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<ClientMatterCodeResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_matter_codes(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    read(&identity, &state)?;
    let codes = store(&state)?
        .list_client_matter_codes(&tenant.0)
        .await
        .map_err(internal)?;
    Ok(Json(crate::page::paginate(
        codes
            .into_iter()
            .map(ClientMatterCodeResponse::from)
            .collect::<Vec<_>>(),
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.code, r.id),
    )?))
}

/// GET /api/v1/account-codes/matter-codes/:id
#[utoipa::path(
    get,
    path = "/api/v1/account-codes/matter-codes/{id}",
    tag = "pbx",
    operation_id = "matter_codes_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = ClientMatterCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_matter_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    read(&identity, &state)?;
    Ok(Json(ClientMatterCodeResponse::from(
        owned_matter(&state, &tenant.0, &id).await?,
    )))
}

/// POST /api/v1/account-codes/matter-codes — 409 when the code exists.
#[utoipa::path(
    post,
    path = "/api/v1/account-codes/matter-codes",
    tag = "pbx",
    operation_id = "matter_codes_create",
    request_body = ClientMatterCodeRequest,
    responses(
        (status = 201, description = "OK", body = ClientMatterCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_matter_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<ClientMatterCodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let mut code = ClientMatterCode::new(tenant.0, "");
    apply_matter(&mut code, req);
    save_matter(&state, &code).await?;
    Ok((
        StatusCode::CREATED,
        Json(ClientMatterCodeResponse::from(code)),
    ))
}

/// PUT /api/v1/account-codes/matter-codes/:id
#[utoipa::path(
    put,
    path = "/api/v1/account-codes/matter-codes/{id}",
    tag = "pbx",
    operation_id = "matter_codes_update",
    params(("id" = String, Path)),
    request_body = ClientMatterCodeRequest,
    responses(
        (status = 200, description = "OK", body = ClientMatterCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_matter_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<ClientMatterCodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let mut code = owned_matter(&state, &tenant.0, &id).await?;
    apply_matter(&mut code, req);
    code.updated_at = SystemTime::now();
    save_matter(&state, &code).await?;
    Ok(Json(ClientMatterCodeResponse::from(code)))
}

/// DELETE /api/v1/account-codes/matter-codes/:id
#[utoipa::path(
    delete,
    path = "/api/v1/account-codes/matter-codes/{id}",
    tag = "pbx",
    operation_id = "matter_codes_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_matter_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let code = owned_matter(&state, &tenant.0, &id).await?;
    store(&state)?
        .delete_client_matter_code(&tenant.0, &id)
        .await
        .map_err(internal)?;
    announce(&state, "client_matter_code", &code.id, code.tenant_id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ─── Forced authorization codes ──────────────────────────────────────────

/// An authorization code as the API shows it: never its digits.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AuthorizationCodeResponse {
    pub id: String,
    pub tenant_id: String,
    /// Who or what it is for; kept on the record of each call it placed.
    pub name: String,
    pub enabled: bool,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<AuthorizationCode> for AuthorizationCodeResponse {
    fn from(c: AuthorizationCode) -> Self {
        Self {
            id: c.id,
            tenant_id: c.tenant_id.to_string(),
            name: c.name,
            enabled: c.enabled,
            created_at: secs(c.created_at),
            updated_at: secs(c.updated_at),
        }
    }
}

/// An authorization code, written whole but for `code`, which a `PUT`
/// keeps when it is left out. The digits are taken and never shown.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationCodeRequest {
    pub name: String,
    /// The digits (1–16), unique in the tenant. Required to create.
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

/// Why `code` cannot be kept beside the tenant's others: a name taken, or
/// the same digits. The digits are not named.
pub(crate) fn authorization_clash(
    code: &AuthorizationCode,
    others: &[AuthorizationCode],
) -> Option<String> {
    for o in others.iter().filter(|o| o.id != code.id) {
        if o.name.eq_ignore_ascii_case(&code.name) {
            return Some(format!(
                "an authorization code is called {:?} already",
                o.name
            ));
        }
        if fcp_core::secret::constant_time_eq(o.code.as_bytes(), code.code.as_bytes()) {
            return Some(format!(
                "those digits are the authorization code {:?}'s already",
                o.name
            ));
        }
    }
    None
}

async fn save_authorization(state: &ApiState, code: &AuthorizationCode) -> Result<(), ApiError> {
    code.validate().map_err(ApiError::BadRequest)?;
    let others = store(state)?
        .list_authorization_codes(&code.tenant_id)
        .await
        .map_err(internal)?;
    if let Some(why) = authorization_clash(code, &others) {
        return Err(ApiError::Conflict(why));
    }
    store(state)?
        .put_authorization_code(code)
        .await
        .map_err(internal)?;
    announce(state, "authorization_code", &code.id, code.tenant_id).await;
    Ok(())
}

async fn owned_authorization(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<AuthorizationCode, ApiError> {
    store(state)?
        .get_authorization_code(tenant, id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Authorization code {id} not found")))
}

/// GET /api/v1/account-codes/authorization-codes
#[utoipa::path(
    get,
    path = "/api/v1/account-codes/authorization-codes",
    tag = "pbx",
    operation_id = "authorization_codes_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<AuthorizationCodeResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_authorization_codes(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    read(&identity, &state)?;
    let codes = store(&state)?
        .list_authorization_codes(&tenant.0)
        .await
        .map_err(internal)?;
    Ok(Json(crate::page::paginate(
        codes
            .into_iter()
            .map(AuthorizationCodeResponse::from)
            .collect::<Vec<_>>(),
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name.to_lowercase(), r.id),
    )?))
}

/// GET /api/v1/account-codes/authorization-codes/:id
#[utoipa::path(
    get,
    path = "/api/v1/account-codes/authorization-codes/{id}",
    tag = "pbx",
    operation_id = "authorization_codes_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = AuthorizationCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_authorization_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    read(&identity, &state)?;
    Ok(Json(AuthorizationCodeResponse::from(
        owned_authorization(&state, &tenant.0, &id).await?,
    )))
}

/// POST /api/v1/account-codes/authorization-codes — 409 when its name or
/// its digits are another's.
#[utoipa::path(
    post,
    path = "/api/v1/account-codes/authorization-codes",
    tag = "pbx",
    operation_id = "authorization_codes_create",
    request_body = AuthorizationCodeRequest,
    responses(
        (status = 201, description = "OK", body = AuthorizationCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_authorization_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<AuthorizationCodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let Some(digits) = req.code else {
        return Err(ApiError::BadRequest("code is required".into()));
    };
    let mut code = AuthorizationCode::new(tenant.0, req.name.trim(), digits.trim());
    code.enabled = req.enabled;
    save_authorization(&state, &code).await?;
    Ok((
        StatusCode::CREATED,
        Json(AuthorizationCodeResponse::from(code)),
    ))
}

/// PUT /api/v1/account-codes/authorization-codes/:id — the digits kept
/// when `code` is left out.
#[utoipa::path(
    put,
    path = "/api/v1/account-codes/authorization-codes/{id}",
    tag = "pbx",
    operation_id = "authorization_codes_update",
    params(("id" = String, Path)),
    request_body = AuthorizationCodeRequest,
    responses(
        (status = 200, description = "OK", body = AuthorizationCodeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_authorization_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<AuthorizationCodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let mut code = owned_authorization(&state, &tenant.0, &id).await?;
    code.name = req.name.trim().to_string();
    if let Some(digits) = req.code {
        code.code = digits.trim().to_string();
    }
    code.enabled = req.enabled;
    code.updated_at = SystemTime::now();
    save_authorization(&state, &code).await?;
    Ok(Json(AuthorizationCodeResponse::from(code)))
}

/// DELETE /api/v1/account-codes/authorization-codes/:id
#[utoipa::path(
    delete,
    path = "/api/v1/account-codes/authorization-codes/{id}",
    tag = "pbx",
    operation_id = "authorization_codes_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_authorization_code(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    manage(&identity, &state)?;
    let code = owned_authorization(&state, &tenant.0, &id).await?;
    store(&state)?
        .delete_authorization_code(&tenant.0, &id)
        .await
        .map_err(internal)?;
    announce(&state, "authorization_code", &code.id, code.tenant_id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_response_never_carries_the_digits() {
        let code = AuthorizationCode::new(TenantId::nil(), "Alice", "8675309");
        let shown = serde_json::to_string(&AuthorizationCodeResponse::from(code)).unwrap();
        assert!(!shown.contains("8675309"), "{shown}");
        assert!(!shown.contains("\"code\""), "{shown}");
    }

    #[test]
    fn two_codes_clash_by_name_or_digits() {
        let t = TenantId::nil();
        let a = AuthorizationCode::new(t, "Alice", "1234");
        let b = AuthorizationCode::new(t, "alice", "9999");
        assert!(authorization_clash(&b, std::slice::from_ref(&a)).is_some());
        let c = AuthorizationCode::new(t, "Carol", "1234");
        let why = authorization_clash(&c, std::slice::from_ref(&a)).unwrap();
        assert!(!why.contains("1234"), "{why}");
        let d = AuthorizationCode::new(t, "Dave", "4321");
        assert!(authorization_clash(&d, &[a]).is_none());
    }
}
