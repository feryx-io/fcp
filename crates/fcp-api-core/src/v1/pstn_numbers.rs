//! Numbers from cloud PSTN providers (`docs/CLOUD_PSTN_PROVIDERS.md` §3.4,
//! P3a): searched for at the provider with what buying each needs and its
//! price, and bought onto the account's connection — at once on Twilio, by
//! an order on Telnyx that the order sweep follows.
//!
//! A tenant buys on its own accounts, or on a platform account offered to
//! it with `may_buy`, up to the offer's `max_numbers`. Buying spends money
//! the moment it is asked for, so it needs `pstn_manage` (Q7), and the
//! audit row names each number and the price shown when it was bought.

use crate::auth::TenantContext;
use crate::error::ApiError;
use crate::page::Page;
use crate::pstn::{
    provider, Bought, Candidate, ConnectionRef, NumberKind, NumberSearch, NumberState, OrderState,
    Purchase,
};
use crate::pstn_connection::provider_error;
use crate::state::ApiState;
use crate::v1::phone_numbers::PhoneNumberResponse;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use fcp_core::phone_number::{ProviderDetails, ProviderState};
use fcp_core::pstn::{PstnAccount, PstnAccountStore, PstnOffer};
use fcp_core::storage::PhoneNumberStore;
use fcp_core::{NumberState as LineState, PhoneNumber, TenantId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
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
    ApiError::Internal(e.to_string())
}

/// Say what happened to a provider's number (`pstn.*`, §4).
pub(crate) async fn publish(state: &ApiState, event: fcp_events::PstnEvent) {
    state
        .publish_event(fcp_events::PlatformEvent::Pstn(event))
        .await;
}

/// The event for a number whose provider state just settled: bought when
/// active, failed when the provider would not deliver it.
async fn announce_settled(state: &ApiState, n: &PhoneNumber) {
    let (Some(account_id), Some(p)) = (n.pstn_account_id.clone(), n.provider.as_ref()) else {
        return;
    };
    let timestamp = SystemTime::now();
    let event = match &p.state {
        ProviderState::Active => fcp_events::PstnEvent::NumberBought {
            tenant_id: n.tenant_id,
            account_id,
            phone_number: n.e164.clone(),
            monthly_cost: p.monthly_cost.clone(),
            currency: p.currency.clone(),
            timestamp,
        },
        ProviderState::Failed { reason } => fcp_events::PstnEvent::NumberFailed {
            tenant_id: n.tenant_id,
            account_id,
            phone_number: n.e164.clone(),
            reason: reason.clone(),
            timestamp,
        },
        _ => return,
    };
    publish(state, event).await;
}

/// The account `id` as `tenant` may use it: its own, or the platform's
/// offered to it, with the offer. Anything else is not found.
pub(crate) async fn usable_account(
    state: &ApiState,
    tenant: &TenantId,
    id: &str,
) -> Result<(PstnAccount, Option<PstnOffer>), ApiError> {
    let store = store(state)?;
    let not_found = || ApiError::NotFound(format!("No provider account {id}"));
    let account = store
        .get_pstn_account(id)
        .await
        .map_err(internal)?
        .ok_or_else(not_found)?;
    if account.tenant_id.as_ref() == Some(tenant) {
        return Ok((account, None));
    }
    if account.is_platform() {
        if let Some(offer) = store
            .pstn_offers_for_tenant(tenant)
            .await
            .map_err(internal)?
            .into_iter()
            .find(|o| o.account_id == id)
        {
            return Ok((account, Some(offer)));
        }
    }
    Err(not_found())
}

/// The account a tenant's number is held on: the tenant's own, or the
/// platform's, which put it there by a purchase or an import. Another
/// tenant's account is never this tenant's number's.
pub(crate) async fn account_of_number(
    state: &ApiState,
    tenant: &TenantId,
    number: &PhoneNumber,
) -> Result<PstnAccount, ApiError> {
    let id = number.pstn_account_id.as_deref().unwrap_or_default();
    store(state)?
        .get_pstn_account(id)
        .await
        .map_err(internal)?
        .filter(|a| a.is_platform() || a.tenant_id.as_ref() == Some(tenant))
        .ok_or_else(|| ApiError::NotFound(format!("No provider account {id}")))
}

/// What to search for (§3.4).
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// The account to search on: the tenant's own, or the platform's
    /// offered to it.
    pub account_id: String,
    /// ISO 3166 alpha-2; `US` when unset.
    pub country: Option<String>,
    /// `local` (the default), `toll_free` or `mobile`.
    pub kind: Option<NumberKind>,
    pub area_code: Option<String>,
    /// Digits the number contains.
    pub contains: Option<String>,
    pub locality: Option<String>,
    /// How many candidates, 1–50; 20 when unset.
    pub limit: Option<usize>,
}

/// GET /pstn/numbers/search — numbers for sale on an account, each with
/// what buying it needs and its price.
#[utoipa::path(
    get,
    path = "/api/v1/pstn/numbers/search",
    tag = "pstn",
    operation_id = "pstn_search_numbers",
    params(SearchQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<Candidate>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn search_numbers(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Page<Candidate>>, ApiError> {
    let (account, _) = usable_account(&state, &tenant.0, &q.account_id).await?;
    let country = q
        .country
        .as_deref()
        .unwrap_or("US")
        .trim()
        .to_ascii_uppercase();
    if country.len() != 2 || !country.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(ApiError::BadRequest(format!(
            "{country} is not a two-letter country code"
        )));
    }
    let digits_only = |name: &str, v: &Option<String>| match v.as_deref().map(str::trim) {
        Some(d) if !d.is_empty() && !d.chars().all(|c| c.is_ascii_digit()) => {
            Err(ApiError::BadRequest(format!("{name} is digits only")))
        }
        _ => Ok(v
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(String::from)),
    };
    let search = NumberSearch {
        country,
        kind: q.kind.unwrap_or(NumberKind::Local),
        area_code: digits_only("area_code", &q.area_code)?,
        contains: digits_only("contains", &q.contains)?,
        locality: q
            .locality
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty()),
        limit: q.limit.unwrap_or(20).clamp(1, 50),
    };
    let found = provider(&state.pstn.providers, &account.credentials)
        .search(&search)
        .await
        .map_err(provider_error)?;
    let total = found.len() as u64;
    Ok(Json(Page::new(found, None, Some(total))))
}

/// One number to buy, with the price the buyer was shown.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NumberToBuy {
    /// E.164, as the search gave it.
    pub phone_number: String,
    #[serde(default)]
    pub monthly_cost: Option<String>,
    #[serde(default)]
    pub upfront_cost: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
}

/// A purchase.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BuyNumbers {
    pub account_id: String,
    pub numbers: Vec<NumberToBuy>,
    /// The provider's address for numbers that need one, already there.
    #[serde(default)]
    pub address_id: Option<String>,
    /// A regulatory bundle or requirement group already approved at the
    /// provider (Q5).
    #[serde(default)]
    pub bundle_id: Option<String>,
}

/// A purchase's outcome: each number as FCP now has it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BoughtNumbers {
    /// The order to follow, when the provider delivers later (Telnyx).
    pub order_id: Option<String>,
    pub numbers: Vec<PhoneNumberResponse>,
}

/// The most numbers one request may buy.
const MAX_PER_PURCHASE: usize = 50;

/// A number as E.164 with its `+`, or why not.
fn e164(n: &str) -> Result<String, ApiError> {
    // As a person types it back: spaces, dashes, dots and brackets go.
    let digits: String = n
        .trim()
        .trim_start_matches('+')
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')'))
        .collect();
    if (8..=15).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit()) {
        Ok(format!("+{digits}"))
    } else {
        Err(ApiError::BadRequest(format!("{n} is not an E.164 number")))
    }
}

/// POST /pstn/numbers — buy numbers on an account onto its connection.
#[utoipa::path(
    post,
    path = "/api/v1/pstn/numbers",
    tag = "pstn",
    operation_id = "pstn_buy_numbers",
    request_body = BuyNumbers,
    responses(
        (status = 201, description = "Bought or ordered", body = BoughtNumbers),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn buy_numbers(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Json(req): Json<BuyNumbers>,
) -> Result<impl IntoResponse, ApiError> {
    let tenant = tenant.0;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Numbers are not stored here".into()))?;
    let (account, offer) = usable_account(&state, &tenant, &req.account_id).await?;
    if offer.as_ref().is_some_and(|o| !o.may_buy) {
        return Err(ApiError::Forbidden(
            "The platform does not let this tenant buy numbers on that account".into(),
        ));
    }
    if req.numbers.is_empty() {
        return Err(ApiError::BadRequest("numbers is empty".into()));
    }
    if req.numbers.len() > MAX_PER_PURCHASE {
        return Err(ApiError::BadRequest(format!(
            "At most {MAX_PER_PURCHASE} numbers a purchase"
        )));
    }
    let mut wanted: BTreeMap<String, NumberToBuy> = BTreeMap::new();
    for n in &req.numbers {
        let key = e164(&n.phone_number)?;
        if wanted.insert(key.clone(), n.clone()).is_some() {
            return Err(ApiError::BadRequest(format!("{key} is named twice")));
        }
    }
    // A purchase of the tenant's on this account that failed (the provider
    // down, or refusing) is tried again in its place rather than standing
    // in the way (`docs/DEEP_TESTING_2.md` D5).
    let mut retried: BTreeMap<String, PhoneNumber> = BTreeMap::new();
    for n in wanted.keys() {
        if let Some(existing) = storage
            .get_phone_number_by_e164(n)
            .await
            .map_err(internal)?
        {
            let failed_here = existing.tenant_id == tenant
                && existing.pstn_account_id.as_deref() == Some(account.id.as_str())
                && matches!(
                    existing.provider.as_ref().map(|p| &p.state),
                    Some(ProviderState::Failed { .. })
                );
            if !failed_here {
                return Err(ApiError::Conflict(format!("{n} is in FCP already")));
            }
            retried.insert(n.clone(), existing);
        }
    }

    // The connection the numbers ring on.
    let pstn = store(&state)?;
    let connection = pstn
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            ApiError::Conflict(
                "The account has no connection; make it first, so its numbers ring here".into(),
            )
        })?;

    // A platform account holds no more of the tenant's numbers than it was
    // offered (§3.1); a failed purchase does not count.
    if let Some(max) = offer.as_ref().and_then(|o| o.max_numbers) {
        let held = pstn
            .list_pstn_numbers(&account.id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|n| n.tenant_id == tenant)
            .filter(|n| {
                !matches!(
                    n.provider.as_ref().map(|p| &p.state),
                    Some(ProviderState::Failed { .. })
                )
            })
            .count();
        if held + wanted.len() > max as usize {
            return Err(ApiError::Conflict(format!(
                "The tenant may hold {max} numbers on this account and holds {held}"
            )));
        }
    }

    let purchase = Purchase {
        numbers: wanted.keys().cloned().collect(),
        connection: Some(ConnectionRef {
            ids: connection.refs.clone(),
        }),
        address_id: req.address_id.clone().filter(|a| !a.trim().is_empty()),
        bundle_id: req.bundle_id.clone().filter(|b| !b.trim().is_empty()),
        reference: Some(tenant.to_string()),
    };
    let outcome = provider(&state.pstn.providers, &account.credentials)
        .buy(&purchase)
        .await
        .map_err(provider_error)?;

    let mut kept = Vec::new();
    for Bought {
        phone_number,
        state: bought,
    } in outcome.numbers
    {
        let shown = wanted.get(&phone_number);
        let mut number = PhoneNumber::new(phone_number.clone(), tenant)
            .map_err(|e| ApiError::Internal(format!("{phone_number}: {e}")))?;
        if let Some(before) = retried.get(&phone_number) {
            number.id = before.id;
        }
        number.carrier = Some(account.provider.display_name().to_string());
        number.pstn_account_id = Some(account.id.clone());
        let (provider_number_id, provider_state, line_state) = match bought {
            NumberState::Active { id } => (Some(id), ProviderState::Active, LineState::Unassigned),
            NumberState::Ordering => (
                None,
                ProviderState::Ordering {
                    order_id: outcome.order_id.clone().unwrap_or_default(),
                },
                LineState::Reserved,
            ),
            NumberState::Failed { reason } => {
                (None, ProviderState::Failed { reason }, LineState::Reserved)
            }
        };
        number.state = line_state;
        number.provider = Some(ProviderDetails {
            provider_number_id,
            state: provider_state,
            monthly_cost: shown.and_then(|s| s.monthly_cost.clone()),
            upfront_cost: shown.and_then(|s| s.upfront_cost.clone()),
            currency: shown.and_then(|s| s.currency.clone()),
            capabilities: vec!["voice".to_string()],
            emergency: None,
            cnam_listed: None,
        });
        storage
            .put_phone_number(number.clone())
            .await
            .map_err(internal)?;
        tracing::info!(
            number = %number.e164,
            account = %account.id,
            tenant = %tenant,
            state = ?number.provider.as_ref().map(|p| &p.state),
            "PSTN number bought"
        );
        announce_settled(&state, &number).await;
        kept.push(number);
    }

    let detail = serde_json::json!({
        "account_id": account.id,
        "provider": account.provider.as_str(),
        "order_id": outcome.order_id,
        "numbers": kept.iter().map(|n| serde_json::json!({
            "phone_number": n.e164,
            "state": n.provider.as_ref().map(|p| &p.state),
            "monthly_cost": n.provider.as_ref().and_then(|p| p.monthly_cost.clone()),
            "upfront_cost": n.provider.as_ref().and_then(|p| p.upfront_cost.clone()),
            "currency": n.provider.as_ref().and_then(|p| p.currency.clone()),
        })).collect::<Vec<_>>(),
    });
    let mut response = (
        StatusCode::CREATED,
        Json(BoughtNumbers {
            order_id: outcome.order_id,
            numbers: kept.into_iter().map(PhoneNumberResponse::from).collect(),
        }),
    )
        .into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(detail));
    Ok(response)
}

/// A number an account holds, beside what FCP knows of it (§3.4).
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct HeldNumber {
    pub phone_number: String,
    /// The provider's id for it.
    pub provider_number_id: String,
    /// `here` (FCP has it, on this account), `elsewhere` (FCP has it,
    /// typed in or on another account) or `new`.
    pub in_fcp: String,
    /// Whether it rings on the account's connection now.
    pub on_connection: bool,
    /// Where it rings instead (another trunk or connection, an app or URL):
    /// importing it takes it from there, so the import must confirm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rings_elsewhere: Option<String>,
}

/// The provider's id of the account's connection, which numbers attach to.
fn connection_target(connection: &fcp_core::pstn::PstnConnection) -> Option<String> {
    connection
        .refs
        .get("trunk_sid")
        .or_else(|| connection.refs.get("connection_id"))
        .cloned()
}

/// Every number the account holds, beside what FCP knows of each.
pub(crate) async fn held_numbers(
    state: &ApiState,
    account: &PstnAccount,
) -> Result<Vec<HeldNumber>, ApiError> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Numbers are not stored here".into()))?;
    let on = store(state)?
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
        .as_ref()
        .and_then(connection_target);
    let numbers = provider(&state.pstn.providers, &account.credentials)
        .list_numbers()
        .await
        .map_err(provider_error)?;
    let mut held = Vec::with_capacity(numbers.len());
    for n in numbers {
        let in_fcp = match storage
            .get_phone_number_by_e164(&n.phone_number)
            .await
            .map_err(internal)?
        {
            Some(f) if f.pstn_account_id.as_deref() == Some(account.id.as_str()) => "here",
            Some(_) => "elsewhere",
            None => "new",
        };
        let on_connection = on.is_some() && n.attached_to == on;
        let rings_elsewhere = if on_connection {
            None
        } else {
            n.attached_to.clone().or(n.rings_elsewhere.clone())
        };
        held.push(HeldNumber {
            phone_number: n.phone_number,
            provider_number_id: n.id,
            in_fcp: in_fcp.to_string(),
            on_connection,
            rings_elsewhere,
        });
    }
    held.sort_by(|a, b| a.phone_number.cmp(&b.phone_number));
    Ok(held)
}

/// One number to import, and on a platform account whose tenant it is.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NumberToImport {
    pub phone_number: String,
    /// The tenant it goes to: required on the platform's routes, the
    /// caller's own on a tenant's.
    #[serde(default)]
    pub tenant_id: Option<String>,
}

/// An import.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ImportNumbers {
    pub numbers: Vec<NumberToImport>,
    /// Take numbers that ring somewhere else now onto the connection; they
    /// stop ringing there.
    #[serde(default)]
    pub confirm_moves: bool,
}

/// Bring numbers the account holds into FCP, each into its tenant, and
/// put them on the connection.
pub(crate) async fn import(
    state: &ApiState,
    account: &PstnAccount,
    numbers: Vec<(String, TenantId)>,
    confirm_moves: bool,
) -> Result<Vec<PhoneNumber>, ApiError> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Numbers are not stored here".into()))?;
    if numbers.is_empty() {
        return Err(ApiError::BadRequest("numbers is empty".into()));
    }
    let connection = store(state)?
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            ApiError::Conflict(
                "The account has no connection; make it first, so its numbers ring here".into(),
            )
        })?;
    let held: BTreeMap<String, HeldNumber> = held_numbers(state, account)
        .await?
        .into_iter()
        .map(|h| (h.phone_number.clone(), h))
        .collect();
    let mut chosen = Vec::new();
    let mut moving = Vec::new();
    for (n, tenant) in numbers {
        let n = e164(&n)?;
        let h = held
            .get(&n)
            .ok_or_else(|| ApiError::NotFound(format!("{n} is not on the account")))?;
        if h.in_fcp != "new" {
            return Err(ApiError::Conflict(format!("{n} is in FCP already")));
        }
        if let Some(elsewhere) = &h.rings_elsewhere {
            moving.push(format!("{n} ({elsewhere})"));
        }
        chosen.push((h.clone(), tenant));
    }
    if !moving.is_empty() && !confirm_moves {
        return Err(ApiError::Conflict(format!(
            "These ring somewhere else now and would stop: {}. Send confirm_moves to take them",
            moving.join(", ")
        )));
    }
    let p = provider(&state.pstn.providers, &account.credentials);
    let refs = ConnectionRef {
        ids: connection.refs.clone(),
    };
    let mut kept = Vec::new();
    for (h, tenant) in chosen {
        if !h.on_connection {
            p.attach(&h.provider_number_id, &refs)
                .await
                .map_err(provider_error)?;
        }
        let mut number = PhoneNumber::new(h.phone_number.clone(), tenant)
            .map_err(|e| ApiError::Internal(format!("{}: {e}", h.phone_number)))?;
        number.carrier = Some(account.provider.display_name().to_string());
        number.state = LineState::Unassigned;
        number.pstn_account_id = Some(account.id.clone());
        number.provider = Some(ProviderDetails {
            provider_number_id: Some(h.provider_number_id.clone()),
            state: ProviderState::Active,
            monthly_cost: None,
            upfront_cost: None,
            currency: None,
            capabilities: vec!["voice".to_string()],
            emergency: None,
            cnam_listed: None,
        });
        storage
            .put_phone_number(number.clone())
            .await
            .map_err(internal)?;
        tracing::info!(number = %number.e164, account = %account.id, tenant = %tenant, moved = h.rings_elsewhere.is_some(), "PSTN number imported");
        kept.push(number);
    }
    crate::pstn_connection::refresh_owned_numbers(state, account).await;
    Ok(kept)
}

/// What a release asks for: the number typed back.
#[derive(Debug, Clone, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReleaseNumber {
    /// The number, typed back: a release cannot be undone, and the
    /// provider may give the number to someone else at once.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// Give a provider's number back to the provider and forget it (§3.4).
pub(crate) async fn release(
    state: &ApiState,
    tenant: &TenantId,
    number: PhoneNumber,
    confirm: Option<&str>,
) -> Result<(), ApiError> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Numbers are not stored here".into()))?;
    let account = account_of_number(state, tenant, &number).await?;
    let typed = confirm.map(e164).transpose().ok().flatten();
    if typed.as_deref() != Some(number.e164.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "Type the number back as confirm to release it: a release cannot be undone, and {} may give {} to someone else at once",
            account.provider.display_name(),
            number.e164
        )));
    }
    let provider_number_id = number
        .provider
        .as_ref()
        .and_then(|p| p.provider_number_id.clone());
    if let Some(provider_number_id) = &provider_number_id {
        let mut releasing = number.clone();
        if let Some(p) = releasing.provider.as_mut() {
            p.state = ProviderState::Releasing;
        }
        releasing.updated_at = SystemTime::now();
        storage
            .put_phone_number(releasing)
            .await
            .map_err(internal)?;
        provider(&state.pstn.providers, &account.credentials)
            .release(provider_number_id)
            .await
            .map_err(provider_error)?;
    }
    storage
        .delete_phone_number(&number.id)
        .await
        .map_err(internal)?;
    tracing::info!(number = %number.e164, account = %account.id, "PSTN number released");
    publish(
        state,
        fcp_events::PstnEvent::NumberReleased {
            tenant_id: number.tenant_id,
            account_id: account.id.clone(),
            phone_number: number.e164.clone(),
            timestamp: SystemTime::now(),
        },
    )
    .await;
    crate::pstn_connection::refresh_owned_numbers(state, &account).await;
    Ok(())
}

/// POST /phone-numbers/{id}/detach — forget a provider's number in FCP
/// and leave it at the provider, still on the account (§3.4).
#[utoipa::path(
    post,
    path = "/api/v1/phone-numbers/{id}/detach",
    tag = "pstn",
    operation_id = "pstn_detach_number",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Detached"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn detach_number(
    State(state): State<ApiState>,
    tenant: TenantContext,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<StatusCode, ApiError> {
    use fcp_core::storage::LineBindingStore;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Numbers are not stored here".into()))?;
    let id: fcp_core::PhoneNumberId = id
        .parse()
        .map_err(|e| ApiError::BadRequest(format!("Invalid phone number ID: {e}")))?;
    let number = storage
        .get_phone_number(&id)
        .await
        .map_err(internal)?
        .filter(|n| n.tenant_id == tenant.0)
        .ok_or_else(|| ApiError::NotFound("Phone number not found".into()))?;
    let Some(account_id) = number.pstn_account_id.clone() else {
        return Err(ApiError::BadRequest(
            "This number is held at no provider; delete it instead".into(),
        ));
    };
    account_of_number(&state, &tenant.0, &number).await?;
    if storage
        .get_line_binding_by_phone_number(&number.id)
        .await
        .map_err(internal)?
        .is_some()
    {
        return Err(ApiError::Conflict(
            "Phone number is bound to a line; delete its line binding first".into(),
        ));
    }
    storage
        .delete_phone_number(&number.id)
        .await
        .map_err(internal)?;
    tracing::info!(number = %number.e164, account = %account_id, "PSTN number detached from FCP");
    Ok(StatusCode::NO_CONTENT)
}

/// How often numbers on order are followed while any are (Q10).
pub const ORDER_SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Follow every number on order, and every emergency registration the
/// provider has not finished, every 30 seconds, one admin replica at a
/// time.
/// `state` as each change of the settings makes it (`docs/LIVE_SETTINGS.md`
/// L4): the providers' settings are read at each pass.
pub fn spawn_order_sweep(state: fcp_core::live::Slot<ApiState>) {
    tokio::spawn(async move {
        let current = state;
        let mut tick = tokio::time::interval(ORDER_SWEEP_EVERY);
        loop {
            tick.tick().await;
            let state = current.get();
            let Some(storage) = state.storage.clone() else {
                continue;
            };
            use fcp_core::storage::CdrStore;
            let lock = match storage.try_maintenance_lock("fcp:pstn-orders").await {
                Ok(Some(lock)) => lock,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "PSTN order sweep: could not take the lock");
                    continue;
                }
            };
            sweep_orders(&state).await;
            crate::pstn_emergency::sweep_emergency(&state).await;
            lock.release().await;
        }
    });
}

/// One pass of the order sweep: each order on which numbers wait is asked
/// where it stands, and its numbers are made active or failed. How many
/// numbers it settled.
pub async fn sweep_orders(state: &ApiState) -> usize {
    let (Ok(pstn), Some(storage)) = (store(state), state.storage.as_ref()) else {
        return 0;
    };
    let waiting = match pstn.list_ordering_numbers().await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(error = %e, "PSTN order sweep: could not list numbers on order");
            return 0;
        }
    };
    // By account and order.
    let mut orders: BTreeMap<(String, String), Vec<PhoneNumber>> = BTreeMap::new();
    for n in waiting {
        let (Some(account), Some(ProviderState::Ordering { order_id })) = (
            n.pstn_account_id.clone(),
            n.provider.as_ref().map(|p| p.state.clone()),
        ) else {
            continue;
        };
        orders.entry((account, order_id)).or_default().push(n);
    }
    let mut settled = 0;
    for ((account_id, order_id), numbers) in orders {
        let Ok(Some(account)) = pstn.get_pstn_account(&account_id).await else {
            continue;
        };
        let status = match provider(&state.pstn.providers, &account.credentials)
            .order_status(&order_id)
            .await
        {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(account = %account_id, order = %order_id, error = %e, "PSTN order sweep: could not ask where an order stands");
                continue;
            }
        };
        let by_number: BTreeMap<&str, &NumberState> = status
            .numbers
            .iter()
            .map(|b| (b.phone_number.as_str(), &b.state))
            .collect();
        let accounted: BTreeSet<&str> = by_number.keys().copied().collect();
        for mut n in numbers {
            let next = match by_number.get(n.e164.as_str()) {
                Some(NumberState::Active { id }) => Some((Some(id.clone()), ProviderState::Active)),
                Some(NumberState::Failed { reason }) => Some((
                    None,
                    ProviderState::Failed {
                        reason: reason.clone(),
                    },
                )),
                Some(NumberState::Ordering) => None,
                None if status.state == OrderState::Failure
                    || (status.state == OrderState::Success && !accounted.is_empty()) =>
                {
                    Some((
                        None,
                        ProviderState::Failed {
                            reason: "The provider's order did not deliver it".into(),
                        },
                    ))
                }
                None => None,
            };
            let Some((provider_number_id, provider_state)) = next else {
                continue;
            };
            let active = provider_state == ProviderState::Active;
            if let Some(p) = n.provider.as_mut() {
                p.provider_number_id = provider_number_id.or(p.provider_number_id.take());
                p.state = provider_state;
            }
            if active {
                n.state = LineState::Unassigned;
            }
            n.updated_at = SystemTime::now();
            match storage.put_phone_number(n.clone()).await {
                Ok(()) => {
                    settled += 1;
                    announce_settled(state, &n).await;
                    tracing::info!(number = %n.e164, order = %order_id, active, "PSTN order settled for a number");
                }
                Err(e) => {
                    tracing::warn!(number = %n.e164, error = %e, "PSTN order sweep: could not keep a number")
                }
            }
        }
    }
    settled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_e164() {
        assert_eq!(e164("15125550100").unwrap(), "+15125550100");
        assert_eq!(e164(" +15125550100").unwrap(), "+15125550100");
        assert_eq!(e164("+1 (512) 555-0100").unwrap(), "+15125550100");
        assert!(e164("+1512").is_err());
        assert!(e164("+1512555O100").is_err());
    }
}
