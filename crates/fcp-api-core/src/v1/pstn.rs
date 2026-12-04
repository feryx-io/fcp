//! Cloud PSTN provider accounts (`docs/CLOUD_PSTN_PROVIDERS.md` §3.1, §4,
//! P1): the platform's accounts and the tenants each is offered to, a
//! tenant's own accounts, and a check of an account's credentials; and each
//! account's connection (§3.2, P2), made, looked at, repaired and removed
//! as both halves at once (`crate::pstn_connection`).
//! Credentials are written, never read back; leaving them out of an update
//! keeps the ones there are.

use crate::auth::{AuthIdentity, TenantContext};
use crate::error::ApiError;
use crate::page::{paginate, Order, Page, PageQuery};
use crate::pstn::{provider, PstnAccountInfo, PstnError};
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use fcp_core::pstn::{
    validate_name, NameTaken, PstnAccount, PstnAccountSettings, PstnAccountStatus,
    PstnAccountStore, PstnConnection, PstnCredentials, PstnOffer, PstnProviderKind,
};
use fcp_core::{TenantId, TenantStore};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

fn store(state: &ApiState) -> Result<&Arc<dyn PstnAccountStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.pstn_account_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Provider accounts are not stored here".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    match e.downcast_ref::<NameTaken>() {
        Some(taken) => ApiError::Conflict(taken.to_string()),
        None => ApiError::Internal(e.to_string()),
    }
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

/// The terms a platform account is offered to a tenant on.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnOfferTerms {
    /// The tenant may buy numbers from it.
    pub may_buy: bool,
    /// How many numbers the tenant may hold on it; none is no limit.
    pub max_numbers: Option<u32>,
}

/// An account as the API shows it: never its credentials.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnAccountView {
    pub id: String,
    /// The tenant that pays; none is the platform's.
    pub tenant_id: Option<String>,
    pub provider: PstnProviderKind,
    pub name: String,
    /// What names the account without opening it: Twilio's account SID
    /// (and API key SID). Not shown to a tenant for the platform's.
    pub account_ref: Option<String>,
    /// Not shown to a tenant for the platform's accounts.
    pub settings: Option<PstnAccountSettings>,
    pub status: PstnAccountStatus,
    /// Why it is failing or unchecked, in the provider's words.
    pub status_reason: Option<String>,
    pub checked_at: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// For a tenant, a platform account offered to it, and on what terms.
    pub offer: Option<PstnOfferTerms>,
}

fn view(a: PstnAccount) -> PstnAccountView {
    PstnAccountView {
        id: a.id,
        tenant_id: a.tenant_id.map(|t| t.to_string()),
        provider: a.provider,
        name: a.name,
        account_ref: a.credentials.public_ref(),
        settings: Some(a.settings),
        status: a.status,
        status_reason: a.status_reason,
        checked_at: a.checked_at.map(crate::time::format_system_time),
        created_by: a.created_by,
        created_at: crate::time::format_system_time(a.created_at),
        updated_at: crate::time::format_system_time(a.updated_at),
        offer: None,
    }
}

/// A platform account as a tenant it is offered to sees it.
fn offered_view(a: PstnAccount, offer: &PstnOffer) -> PstnAccountView {
    PstnAccountView {
        account_ref: None,
        settings: None,
        created_by: None,
        offer: Some(PstnOfferTerms {
            may_buy: offer.may_buy,
            max_numbers: offer.max_numbers,
        }),
        ..view(a)
    }
}

/// An account's credentials as written: for Twilio the account SID with
/// its Auth Token, or with an API key SID and its secret; for Telnyx an
/// API key.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
pub struct PstnCredentialsInput {
    #[serde(default)]
    pub account_sid: Option<String>,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub api_key_sid: Option<String>,
    #[serde(default)]
    pub api_key_secret: Option<String>,
    /// Telnyx's API v2 key.
    #[serde(default)]
    pub api_key: Option<String>,
}

fn given(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl PstnCredentialsInput {
    fn credentials(self, provider: PstnProviderKind) -> Result<PstnCredentials, ApiError> {
        let bad = |m: &str| ApiError::BadRequest(m.to_string());
        let credentials = match provider {
            PstnProviderKind::Twilio => {
                if given(self.api_key.clone()).is_some() {
                    return Err(bad("A Twilio account takes an account SID, not an api_key"));
                }
                let account_sid = given(self.account_sid)
                    .ok_or_else(|| bad("A Twilio account needs its account SID"))?;
                match given(self.api_key_sid) {
                    Some(key) => PstnCredentials::Twilio {
                        account_sid,
                        api_key_sid: Some(key),
                        secret: given(self.api_key_secret)
                            .ok_or_else(|| bad("An API key needs its secret"))?,
                    },
                    None => PstnCredentials::Twilio {
                        account_sid,
                        api_key_sid: None,
                        secret: given(self.auth_token).ok_or_else(|| {
                            bad("A Twilio account needs its Auth Token, or an API key and secret")
                        })?,
                    },
                }
            }
            PstnProviderKind::Telnyx => {
                if self.account_sid.is_some()
                    || self.auth_token.is_some()
                    || self.api_key_sid.is_some()
                    || self.api_key_secret.is_some()
                {
                    return Err(bad("A Telnyx account takes an api_key alone"));
                }
                PstnCredentials::Telnyx {
                    api_key: given(self.api_key)
                        .ok_or_else(|| bad("A Telnyx account needs its API key"))?,
                }
            }
        };
        credentials.validate().map_err(ApiError::BadRequest)?;
        Ok(credentials)
    }
}

/// An account to make or change.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct PstnAccountInput {
    /// Required to make one; cannot be changed.
    #[serde(default)]
    pub provider: Option<PstnProviderKind>,
    pub name: String,
    /// Required to make one; left out of a change, the kept ones stay.
    #[serde(default)]
    pub credentials: Option<PstnCredentialsInput>,
    /// Left out, the defaults (US and CA) or what is kept.
    #[serde(default)]
    pub settings: Option<PstnAccountSettings>,
}

/// What a check came to.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnCheckResult {
    pub account: PstnAccountView,
    /// What the provider said of the account, when it answered.
    pub info: Option<PstnAccountInfo>,
    /// The account's connection, looked at again, when it has one and the
    /// credentials work.
    pub connection: Option<PstnConnectionView>,
}

/// An account's connection (§3.2): the provider's objects, FCP's trunk,
/// and what differs from what they should be.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnConnectionView {
    pub account_id: String,
    /// The provider's name for it (`fcp-<id>`), and Twilio's trunk domain.
    pub name: String,
    /// FCP's trunk; none once it is gone, which a repair makes again.
    pub trunk_id: Option<String>,
    /// The provider's objects by id (`trunk_sid`, `credential_list_sid`;
    /// `connection_id`, `outbound_voice_profile_id`).
    pub provider_ids: BTreeMap<String, String>,
    /// Each difference the last look found; empty when it matched.
    pub drift: Vec<String>,
    #[serde(with = "crate::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub checked_at: Option<SystemTime>,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: SystemTime,
}

fn connection_view(account: &PstnAccount, c: PstnConnection) -> PstnConnectionView {
    PstnConnectionView {
        account_id: c.account_id,
        name: crate::pstn_connection::connection_name(account),
        trunk_id: c.trunk_id.map(|t| t.to_string()),
        provider_ids: c.refs,
        drift: c.drift,
        checked_at: c.checked_at,
        created_at: c.created_at,
    }
}

/// Ask the provider about the credentials: what it says, or why not. A
/// refusal of the credentials themselves is `Failing`; a provider that
/// could not be asked leaves them `Unchecked`.
async fn ask(
    state: &ApiState,
    credentials: &PstnCredentials,
) -> (PstnAccountStatus, Option<String>, Option<PstnAccountInfo>) {
    match provider(&state.pstn.providers, credentials).check().await {
        Ok(info) => (PstnAccountStatus::Ok, None, Some(info)),
        Err(e @ PstnError { .. }) if e.refused_credentials() => {
            (PstnAccountStatus::Failing, Some(e.message), None)
        }
        Err(e) => (PstnAccountStatus::Unchecked, Some(e.message), None),
    }
}

/// Make an account for `owner` (none: the platform's), checked first: the
/// provider refusing the credentials refuses it.
async fn make(
    state: &ApiState,
    owner: Option<TenantId>,
    input: PstnAccountInput,
    by: &str,
) -> Result<PstnAccountView, ApiError> {
    let provider_kind = input
        .provider
        .ok_or_else(|| ApiError::BadRequest("provider is required (twilio, telnyx)".into()))?;
    let name = validate_name(&input.name).map_err(ApiError::BadRequest)?;
    let credentials = input
        .credentials
        .ok_or_else(|| ApiError::BadRequest("credentials are required".into()))?
        .credentials(provider_kind)?;
    let settings = input
        .settings
        .unwrap_or_default()
        .normalized()
        .map_err(ApiError::BadRequest)?;
    let (status, reason, _) = ask(state, &credentials).await;
    if status == PstnAccountStatus::Failing {
        return Err(ApiError::BadRequest(
            reason.unwrap_or_else(|| "The provider refused the credentials".into()),
        ));
    }
    let now = SystemTime::now();
    let account = PstnAccount {
        id: PstnAccount::new_id(),
        tenant_id: owner,
        provider: provider_kind,
        name,
        credentials,
        settings,
        status,
        status_reason: reason,
        checked_at: Some(now),
        created_by: Some(by.to_string()),
        created_at: now,
        updated_at: now,
    };
    let store = store(state)?;
    store.put_pstn_account(&account).await.map_err(internal)?;
    tracing::info!(
        account = %account.id,
        provider = %account.provider,
        tenant = ?owner.map(|t| t.to_string()),
        by,
        "PSTN provider account made"
    );
    kept(state, &account.id).await.map(view)
}

/// Change an account: its name, settings, and credentials when given
/// (checked first, as when made).
async fn change(
    state: &ApiState,
    mut account: PstnAccount,
    input: PstnAccountInput,
    by: &str,
) -> Result<PstnAccountView, ApiError> {
    if input.provider.is_some_and(|p| p != account.provider) {
        return Err(ApiError::BadRequest(format!(
            "An account's provider cannot be changed; it is {}",
            account.provider
        )));
    }
    account.name = validate_name(&input.name).map_err(ApiError::BadRequest)?;
    if let Some(settings) = input.settings {
        account.settings = settings.normalized().map_err(ApiError::BadRequest)?;
    }
    if let Some(credentials) = input.credentials {
        account.credentials = credentials.credentials(account.provider)?;
        let (status, reason, _) = ask(state, &account.credentials).await;
        if status == PstnAccountStatus::Failing {
            return Err(ApiError::BadRequest(
                reason.unwrap_or_else(|| "The provider refused the credentials".into()),
            ));
        }
        account.status = status;
        account.status_reason = reason;
        account.checked_at = Some(SystemTime::now());
    }
    store(state)?
        .put_pstn_account(&account)
        .await
        .map_err(internal)?;
    tracing::info!(account = %account.id, by, "PSTN provider account changed");
    kept(state, &account.id).await.map(view)
}

/// An account is removed only once its connection is: the provider's
/// half would otherwise be left behind, ringing nowhere.
async fn no_connection(state: &ApiState, id: &str) -> Result<(), ApiError> {
    // Numbers first: they go before the connection can.
    let held = store(state)?
        .list_pstn_numbers(id)
        .await
        .map_err(internal)?
        .len();
    if held > 0 {
        return Err(ApiError::Conflict(format!(
            "FCP has {held} of the account's numbers; release or detach them first"
        )));
    }
    if store(state)?
        .get_pstn_connection(id)
        .await
        .map_err(internal)?
        .is_some()
    {
        return Err(ApiError::Conflict(
            "The account has a connection; remove it first".into(),
        ));
    }
    Ok(())
}

async fn kept(state: &ApiState, id: &str) -> Result<PstnAccount, ApiError> {
    store(state)?
        .get_pstn_account(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("No provider account {id}")))
}

/// The platform's account `id`.
async fn platform_account(state: &ApiState, id: &str) -> Result<PstnAccount, ApiError> {
    let account = kept(state, id).await?;
    if !account.is_platform() {
        return Err(ApiError::NotFound(format!(
            "No platform provider account {id}"
        )));
    }
    Ok(account)
}

/// The tenant's own account `id`.
async fn own_account(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<PstnAccount, ApiError> {
    let account = kept(state, id).await?;
    if account.tenant_id.as_ref() != Some(tenant) {
        return Err(ApiError::NotFound(format!("No provider account {id}")));
    }
    Ok(account)
}

async fn check(state: &ApiState, account: PstnAccount) -> Result<PstnCheckResult, ApiError> {
    let (status, reason, info) = ask(state, &account.credentials).await;
    store(state)?
        .set_pstn_account_status(&account.id, status, reason.as_deref())
        .await
        .map_err(internal)?;
    if status == PstnAccountStatus::Failing && account.status != PstnAccountStatus::Failing {
        crate::v1::pstn_numbers::publish(
            state,
            fcp_events::PstnEvent::AccountFailing {
                tenant_id: account.tenant_id,
                account_id: account.id.clone(),
                reason: reason.clone().unwrap_or_default(),
                timestamp: SystemTime::now(),
            },
        )
        .await;
    }
    if status != account.status {
        tracing::info!(
            account = %account.id,
            from = account.status.as_str(),
            to = status.as_str(),
            reason = reason.as_deref().unwrap_or(""),
            "PSTN provider account checked"
        );
    }
    // The connection is looked at too, once the credentials let FCP in.
    let connection = match store(state)?
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
    {
        Some(c) if status == PstnAccountStatus::Ok => {
            let drift = crate::pstn_connection::look(state, &account, &c).await?;
            Some(connection_view(
                &account,
                PstnConnection {
                    drift,
                    checked_at: Some(SystemTime::now()),
                    ..c
                },
            ))
        }
        Some(c) => Some(connection_view(&account, c)),
        None => None,
    };
    Ok(PstnCheckResult {
        account: view(kept(state, &account.id).await?),
        info,
        connection,
    })
}

// ───────────────────────── The platform's ─────────────────────────

/// GET /system/pstn/accounts — the platform's accounts.
#[utoipa::path(
    get,
    path = "/api/v1/system/pstn/accounts",
    tag = "pstn",
    operation_id = "pstn_list_platform_accounts",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PstnAccountView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform_accounts(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<PstnAccountView>>, ApiError> {
    require_platform(&identity)?;
    let views: Vec<PstnAccountView> = store(&state)?
        .list_pstn_accounts(None)
        .await
        .map_err(internal)?
        .into_iter()
        .map(view)
        .collect();
    Ok(Json(paginate(views, &page, Order::Ascending, |v| {
        format!("{}\u{0}{}", v.name.to_lowercase(), v.id)
    })?))
}

/// POST /system/pstn/accounts — connect a platform account.
#[utoipa::path(
    post,
    path = "/api/v1/system/pstn/accounts",
    tag = "pstn",
    operation_id = "pstn_create_platform_account",
    request_body = PstnAccountInput,
    responses(
        (status = 201, description = "Made", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(input): Json<PstnAccountInput>,
) -> Result<(StatusCode, Json<PstnAccountView>), ApiError> {
    require_platform(&identity)?;
    let made = make(&state, None, input, &identity.actor()).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// GET /system/pstn/accounts/{id} — one of the platform's accounts.
#[utoipa::path(
    get,
    path = "/api/v1/system/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_get_platform_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<PstnAccountView>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(view(platform_account(&state, &id).await?)))
}

/// PUT /system/pstn/accounts/{id} — change one of the platform's accounts.
#[utoipa::path(
    put,
    path = "/api/v1/system/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_put_platform_account",
    params(("id" = String, Path, description = "The account")),
    request_body = PstnAccountInput,
    responses(
        (status = 200, description = "OK", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_platform_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(input): Json<PstnAccountInput>,
) -> Result<Json<PstnAccountView>, ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    Ok(Json(
        change(&state, account, input, &identity.actor()).await?,
    ))
}

/// DELETE /system/pstn/accounts/{id} — forget one of the platform's
/// accounts, and every offer of it.
#[utoipa::path(
    delete,
    path = "/api/v1/system/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_delete_platform_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    platform_account(&state, &id).await?;
    no_connection(&state, &id).await?;
    store(&state)?
        .delete_pstn_account(&id)
        .await
        .map_err(internal)?;
    tracing::info!(account = %id, by = %identity.actor(), "PSTN provider account removed");
    Ok(StatusCode::NO_CONTENT)
}

/// POST /system/pstn/accounts/{id}/check — ask the provider whether the
/// platform account's credentials work.
#[utoipa::path(
    post,
    path = "/api/v1/system/pstn/accounts/{id}/check",
    tag = "pstn",
    operation_id = "pstn_check_platform_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnCheckResult),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn check_platform_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<PstnCheckResult>, ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    Ok(Json(check(&state, account).await?))
}

/// A tenant a platform account is offered to.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnOfferView {
    pub account_id: String,
    pub tenant_id: String,
    pub may_buy: bool,
    pub max_numbers: Option<u32>,
    pub updated_at: String,
}

impl From<PstnOffer> for PstnOfferView {
    fn from(o: PstnOffer) -> Self {
        Self {
            account_id: o.account_id,
            tenant_id: o.tenant_id.to_string(),
            may_buy: o.may_buy,
            max_numbers: o.max_numbers,
            updated_at: crate::time::format_system_time(o.updated_at),
        }
    }
}

/// The terms to offer a platform account on.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct PstnOfferInput {
    /// The tenant may buy numbers from it (default true).
    #[serde(default = "yes")]
    pub may_buy: bool,
    /// How many numbers it may hold there; none is no limit.
    #[serde(default)]
    pub max_numbers: Option<u32>,
}

fn yes() -> bool {
    true
}

/// GET /system/pstn/accounts/{id}/tenants — who a platform account is
/// offered to.
#[utoipa::path(
    get,
    path = "/api/v1/system/pstn/accounts/{id}/tenants",
    tag = "pstn",
    operation_id = "pstn_list_offers",
    params(("id" = String, Path, description = "The account"), PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PstnOfferView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_offers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<PstnOfferView>>, ApiError> {
    require_platform(&identity)?;
    platform_account(&state, &id).await?;
    let views: Vec<PstnOfferView> = store(&state)?
        .list_pstn_offers(&id)
        .await
        .map_err(internal)?
        .into_iter()
        .map(PstnOfferView::from)
        .collect();
    Ok(Json(paginate(views, &page, Order::Ascending, |v| {
        v.tenant_id.clone()
    })?))
}

fn tenant_of(text: &str) -> Result<TenantId, ApiError> {
    text.parse()
        .map_err(|_| ApiError::BadRequest(format!("{text} is not a tenant id")))
}

/// PUT /system/pstn/accounts/{id}/tenants/{tenant} — offer a platform
/// account to a tenant, or change the terms.
#[utoipa::path(
    put,
    path = "/api/v1/system/pstn/accounts/{id}/tenants/{tenant}",
    tag = "pstn",
    operation_id = "pstn_put_offer",
    params(
        ("id" = String, Path, description = "The account"),
        ("tenant" = String, Path, description = "The tenant"),
    ),
    request_body = PstnOfferInput,
    responses(
        (status = 200, description = "OK", body = PstnOfferView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_offer(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path((id, tenant)): Path<(String, String)>,
    Json(input): Json<PstnOfferInput>,
) -> Result<Json<PstnOfferView>, ApiError> {
    require_platform(&identity)?;
    platform_account(&state, &id).await?;
    let tenant = tenant_of(&tenant)?;
    let exists = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::Internal("Storage not configured".into()))?
        .get_tenant(&tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .is_some();
    if !exists {
        return Err(ApiError::NotFound(format!("No tenant {tenant}")));
    }
    let store = store(&state)?;
    store
        .put_pstn_offer(&PstnOffer {
            account_id: id.clone(),
            tenant_id: tenant,
            may_buy: input.may_buy,
            max_numbers: input.max_numbers,
            updated_at: SystemTime::now(),
        })
        .await
        .map_err(internal)?;
    tracing::info!(account = %id, tenant = %tenant, may_buy = input.may_buy,
        max_numbers = ?input.max_numbers, by = %identity.actor(), "PSTN provider account offered");
    let offer = store
        .list_pstn_offers(&id)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|o| o.tenant_id == tenant)
        .ok_or_else(|| ApiError::Internal("The offer was not kept".into()))?;
    Ok(Json(offer.into()))
}

/// DELETE /system/pstn/accounts/{id}/tenants/{tenant} — withdraw a
/// platform account from a tenant.
#[utoipa::path(
    delete,
    path = "/api/v1/system/pstn/accounts/{id}/tenants/{tenant}",
    tag = "pstn",
    operation_id = "pstn_delete_offer",
    params(
        ("id" = String, Path, description = "The account"),
        ("tenant" = String, Path, description = "The tenant"),
    ),
    responses(
        (status = 204, description = "Withdrawn"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_offer(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path((id, tenant)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    platform_account(&state, &id).await?;
    let tenant = tenant_of(&tenant)?;
    if !store(&state)?
        .delete_pstn_offer(&id, &tenant)
        .await
        .map_err(internal)?
    {
        return Err(ApiError::NotFound(format!(
            "The account is not offered to {tenant}"
        )));
    }
    tracing::info!(account = %id, tenant = %tenant, by = %identity.actor(), "PSTN provider account withdrawn");
    Ok(StatusCode::NO_CONTENT)
}

// ───────────────────────── A tenant's ─────────────────────────

/// The tenant's own accounts, then the platform's offered to it.
async fn tenant_views(
    state: &ApiState,
    tenant: &TenantId,
) -> Result<Vec<PstnAccountView>, ApiError> {
    let store = store(state)?;
    let mut views: Vec<PstnAccountView> = store
        .list_pstn_accounts(Some(tenant))
        .await
        .map_err(internal)?
        .into_iter()
        .map(view)
        .collect();
    for offer in store
        .pstn_offers_for_tenant(tenant)
        .await
        .map_err(internal)?
    {
        if let Some(account) = store
            .get_pstn_account(&offer.account_id)
            .await
            .map_err(internal)?
            .filter(PstnAccount::is_platform)
        {
            views.push(offered_view(account, &offer));
        }
    }
    Ok(views)
}

/// GET /pstn/accounts — the tenant's own accounts, and the platform's
/// offered to it (read-only, with their terms).
#[utoipa::path(
    get,
    path = "/api/v1/pstn/accounts",
    tag = "pstn",
    operation_id = "pstn_list_accounts",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PstnAccountView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_accounts(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<PstnAccountView>>, ApiError> {
    let views = tenant_views(&state, &tenant.0).await?;
    // The tenant's own first, then the platform's; by name within each.
    Ok(Json(paginate(views, &page, Order::Ascending, |v| {
        format!(
            "{}\u{0}{}\u{0}{}",
            u8::from(v.offer.is_some()),
            v.name.to_lowercase(),
            v.id
        )
    })?))
}

/// POST /pstn/accounts — connect the tenant's own account.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/accounts",
    tag = "pstn",
    operation_id = "pstn_create_account",
    request_body = PstnAccountInput,
    responses(
        (status = 201, description = "Made", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Json(input): Json<PstnAccountInput>,
) -> Result<(StatusCode, Json<PstnAccountView>), ApiError> {
    let made = make(&state, Some(tenant.0), input, &identity.actor()).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// GET /pstn/accounts/{id} — one of the tenant's accounts, or a platform
/// account offered to it.
#[utoipa::path(
    get,
    path = "/api/v1/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_get_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_account(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PstnAccountView>, ApiError> {
    tenant_views(&state, &tenant.0)
        .await?
        .into_iter()
        .find(|v| v.id == id)
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("No provider account {id}")))
}

/// Refuse a change to a platform account through the tenant's routes.
async fn not_the_platforms(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<PstnAccount, ApiError> {
    let account = kept(state, id).await?;
    if account.is_platform()
        && store(state)?
            .pstn_offers_for_tenant(tenant)
            .await
            .map_err(internal)?
            .iter()
            .any(|o| o.account_id == id)
    {
        return Err(ApiError::Forbidden(
            "The platform's account is the platform administrator's to change".into(),
        ));
    }
    own_account(state, tenant, id).await
}

/// PUT /pstn/accounts/{id} — change one of the tenant's own accounts.
#[utoipa::path(
    put,
    path = "/api/v1/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_put_account",
    params(("id" = String, Path, description = "The account")),
    request_body = PstnAccountInput,
    responses(
        (status = 200, description = "OK", body = PstnAccountView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
    Json(input): Json<PstnAccountInput>,
) -> Result<Json<PstnAccountView>, ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    Ok(Json(
        change(&state, account, input, &identity.actor()).await?,
    ))
}

/// DELETE /pstn/accounts/{id} — forget one of the tenant's own accounts.
#[utoipa::path(
    delete,
    path = "/api/v1/pstn/accounts/{id}",
    tag = "pstn",
    operation_id = "pstn_delete_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_account(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    not_the_platforms(&state, &tenant.0, &id).await?;
    no_connection(&state, &id).await?;
    store(&state)?
        .delete_pstn_account(&id)
        .await
        .map_err(internal)?;
    tracing::info!(account = %id, tenant = %tenant.0, by = %identity.actor(), "PSTN provider account removed");
    Ok(StatusCode::NO_CONTENT)
}

/// POST /pstn/accounts/{id}/check — ask the provider whether one of the
/// tenant's own accounts' credentials work.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/accounts/{id}/check",
    tag = "pstn",
    operation_id = "pstn_check_account",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnCheckResult),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn check_account(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PstnCheckResult>, ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    Ok(Json(check(&state, account).await?))
}

// ───────────────────────── Connections ─────────────────────────

/// The account's connection, or 404.
async fn connection_of(
    state: &ApiState,
    account: &PstnAccount,
) -> Result<PstnConnection, ApiError> {
    store(state)?
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            ApiError::NotFound(format!("Provider account {} has no connection", account.id))
        })
}

/// GET /system/pstn/accounts/{id}/connection — the platform account's connection, as last looked at.
#[utoipa::path(
    get,
    path = "/api/v1/system/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_get_platform_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<PstnConnectionView>, ApiError> {
    let _ = &identity;
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let c = connection_of(&state, &account).await?;
    Ok(Json(connection_view(&account, c)))
}

/// POST /system/pstn/accounts/{id}/connection — make the platform account's connection: the
/// provider's trunk to FCP's edge and FCP's trunk to the provider.
#[utoipa::path(
    post,
    path = "/api/v1/system/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_make_platform_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 201, description = "Made", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn make_platform_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<PstnConnectionView>), ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let c = crate::pstn_connection::make(&state, &account).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection made by request");
    Ok((StatusCode::CREATED, Json(connection_view(&account, c))))
}

/// POST /system/pstn/accounts/{id}/connection/repair — put both halves of the platform account's
/// connection back as they should be.
#[utoipa::path(
    post,
    path = "/api/v1/system/pstn/accounts/{id}/connection/repair",
    tag = "pstn",
    operation_id = "pstn_repair_platform_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn repair_platform_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<PstnConnectionView>, ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let c = connection_of(&state, &account).await?;
    let repaired = crate::pstn_connection::repair(&state, &account, &c).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection repaired by request");
    Ok(Json(connection_view(&account, repaired)))
}

/// DELETE /system/pstn/accounts/{id}/connection — remove both halves of the platform account's
/// connection; refused while numbers are on it.
#[utoipa::path(
    delete,
    path = "/api/v1/system/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_remove_platform_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 204, description = "Removed"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn remove_platform_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let c = connection_of(&state, &account).await?;
    crate::pstn_connection::remove(&state, &account, &c).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection removed by request");
    Ok(StatusCode::NO_CONTENT)
}

/// GET /pstn/accounts/{id}/connection — one of the tenant's own accounts' connection, as last looked at.
#[utoipa::path(
    get,
    path = "/api/v1/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_get_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PstnConnectionView>, ApiError> {
    let _ = &identity;
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let c = connection_of(&state, &account).await?;
    Ok(Json(connection_view(&account, c)))
}

/// POST /pstn/accounts/{id}/connection — make one of the tenant's own accounts' connection: the
/// provider's trunk to FCP's edge and FCP's trunk to the provider.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_make_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 201, description = "Made", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn make_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<PstnConnectionView>), ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let c = crate::pstn_connection::make(&state, &account).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection made by request");
    Ok((StatusCode::CREATED, Json(connection_view(&account, c))))
}

/// POST /pstn/accounts/{id}/connection/repair — put both halves of one of the tenant's own accounts'
/// connection back as they should be.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/accounts/{id}/connection/repair",
    tag = "pstn",
    operation_id = "pstn_repair_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = PstnConnectionView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn repair_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<Json<PstnConnectionView>, ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let c = connection_of(&state, &account).await?;
    let repaired = crate::pstn_connection::repair(&state, &account, &c).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection repaired by request");
    Ok(Json(connection_view(&account, repaired)))
}

/// DELETE /pstn/accounts/{id}/connection — remove both halves of one of the tenant's own accounts'
/// connection; refused while numbers are on it.
#[utoipa::path(
    delete,
    path = "/api/v1/pstn/accounts/{id}/connection",
    tag = "pstn",
    operation_id = "pstn_remove_connection",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 204, description = "Removed"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn remove_connection(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let c = connection_of(&state, &account).await?;
    crate::pstn_connection::remove(&state, &account, &c).await?;
    tracing::info!(account = %account.id, by = %identity.actor(), "PSTN connection removed by request");
    Ok(StatusCode::NO_CONTENT)
}

// ───────────────────────── Numbers an account holds ─────────────────────────

/// The numbers an import made, as the phone numbers API shows them.
type Imported = Page<crate::v1::phone_numbers::PhoneNumberResponse>;

fn imported(kept: Vec<fcp_core::PhoneNumber>) -> Imported {
    let total = kept.len() as u64;
    Page::new(
        kept.into_iter().map(Into::into).collect(),
        None,
        Some(total),
    )
}

/// GET /system/pstn/accounts/{id}/numbers — every number the platform
/// account holds, beside what FCP knows of each.
#[utoipa::path(
    get,
    path = "/api/v1/system/pstn/accounts/{id}/numbers",
    tag = "pstn",
    operation_id = "pstn_list_platform_account_numbers",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<crate::v1::pstn_numbers::HeldNumber>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform_account_numbers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<Page<crate::v1::pstn_numbers::HeldNumber>>, ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let held = crate::v1::pstn_numbers::held_numbers(&state, &account).await?;
    let total = held.len() as u64;
    Ok(Json(Page::new(held, None, Some(total))))
}

/// POST /system/pstn/accounts/{id}/numbers/import — bring numbers the
/// platform account holds into the tenants named, on its connection.
#[utoipa::path(
    post,
    path = "/api/v1/system/pstn/accounts/{id}/numbers/import",
    tag = "pstn",
    operation_id = "pstn_import_platform_account_numbers",
    params(("id" = String, Path, description = "The account")),
    request_body = crate::v1::pstn_numbers::ImportNumbers,
    responses(
        (status = 201, description = "Imported", body = crate::page::Page<crate::v1::phone_numbers::PhoneNumberResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn import_platform_account_numbers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<crate::v1::pstn_numbers::ImportNumbers>,
) -> Result<(StatusCode, Json<Imported>), ApiError> {
    require_platform(&identity)?;
    let account = platform_account(&state, &id).await?;
    let tenants = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Tenants are not stored here".into()))?;
    let mut numbers = Vec::new();
    for n in req.numbers {
        let tenant = n.tenant_id.as_deref().ok_or_else(|| {
            ApiError::BadRequest(format!(
                "{} names no tenant_id: a platform account's numbers go to a tenant each",
                n.phone_number
            ))
        })?;
        let tenant = tenant_of(tenant)?;
        if tenants
            .get_tenant(&tenant)
            .await
            .map_err(internal)?
            .is_none()
        {
            return Err(ApiError::BadRequest(format!("No tenant {tenant}")));
        }
        numbers.push((n.phone_number, tenant));
    }
    let kept =
        crate::v1::pstn_numbers::import(&state, &account, numbers, req.confirm_moves).await?;
    Ok((StatusCode::CREATED, Json(imported(kept))))
}

/// GET /pstn/accounts/{id}/numbers — every number one of the tenant's own
/// accounts holds, beside what FCP knows of each.
#[utoipa::path(
    get,
    path = "/api/v1/pstn/accounts/{id}/numbers",
    tag = "pstn",
    operation_id = "pstn_list_account_numbers",
    params(("id" = String, Path, description = "The account")),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<crate::v1::pstn_numbers::HeldNumber>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_account_numbers(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Path(id): Path<String>,
) -> Result<Json<Page<crate::v1::pstn_numbers::HeldNumber>>, ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let held = crate::v1::pstn_numbers::held_numbers(&state, &account).await?;
    let total = held.len() as u64;
    Ok(Json(Page::new(held, None, Some(total))))
}

/// POST /pstn/accounts/{id}/numbers/import — bring numbers one of the
/// tenant's own accounts holds into the tenant, on its connection.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/accounts/{id}/numbers/import",
    tag = "pstn",
    operation_id = "pstn_import_account_numbers",
    params(("id" = String, Path, description = "The account")),
    request_body = crate::v1::pstn_numbers::ImportNumbers,
    responses(
        (status = 201, description = "Imported", body = crate::page::Page<crate::v1::phone_numbers::PhoneNumberResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn import_account_numbers(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Path(id): Path<String>,
    Json(req): Json<crate::v1::pstn_numbers::ImportNumbers>,
) -> Result<(StatusCode, Json<Imported>), ApiError> {
    let account = not_the_platforms(&state, &tenant.0, &id).await?;
    let numbers = req
        .numbers
        .into_iter()
        .map(|n| (n.phone_number, tenant.0))
        .collect();
    let kept =
        crate::v1::pstn_numbers::import(&state, &account, numbers, req.confirm_moves).await?;
    Ok((StatusCode::CREATED, Json(imported(kept))))
}
