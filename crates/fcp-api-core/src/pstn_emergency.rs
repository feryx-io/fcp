//! A provider's number's emergency address and caller name
//! (`docs/CLOUD_PSTN_PROVIDERS.md` §3.6, P4).
//!
//! When a provider's number is given an emergency address, or its address
//! changes, FCP asks the provider to register it. The provider answers
//! later (Twilio's `emergency_address_status`, Telnyx's `emergency_status`),
//! and Twilio changes an address only by clearing the old one first, so the
//! registration is kept on the number (`provider.emergency`) and followed by
//! the sweep that follows orders. A refused address is final until it is
//! edited, and `pstn.emergency_registration_failed` says so. The number
//! cannot be activated until the provider has registered it.

use std::time::SystemTime;

use fcp_core::phone_number::{EmergencyState, ProviderEmergency};
use fcp_core::pstn::PstnAccount;
use fcp_core::storage::{PhoneNumberStore, TenantStore};
use fcp_core::{E911Address, PhoneNumber, TenantId};

use crate::error::ApiError;
use crate::pstn::{provider, EmergencyAddress, EmergencyStatus, PstnError, PstnProvider};
use crate::pstn_connection::provider_error;
use crate::state::ApiState;

/// An ISO 3166 alpha-2 code for the country as an address gives it.
fn country_code(country: &str) -> String {
    let c = country.trim();
    match c.to_ascii_uppercase().as_str() {
        "USA" | "UNITED STATES" | "UNITED STATES OF AMERICA" => "US".into(),
        "CAN" | "CANADA" => "CA".into(),
        "GBR" | "UNITED KINGDOM" => "GB".into(),
        upper => upper.to_string(),
    }
}

/// The address as a provider registers it, under `name` (the tenant's).
pub(crate) fn emergency_address(name: &str, a: &E911Address) -> EmergencyAddress {
    let street = match a.address2.as_deref().map(str::trim) {
        Some(second) if !second.is_empty() => format!("{} {second}", a.address1.trim()),
        _ => a.address1.trim().to_string(),
    };
    EmergencyAddress {
        name: name.to_string(),
        street,
        city: a.city.trim().to_string(),
        region: a.state.trim().to_string(),
        postal_code: a.postal_code.trim().to_string(),
        country: country_code(&a.country),
    }
}

async fn tenant_name(state: &ApiState, tenant: &TenantId) -> String {
    let named = match state.storage.as_ref() {
        Some(s) => s.get_tenant(tenant).await.ok().flatten().map(|t| t.name),
        None => None,
    };
    named.unwrap_or_else(|| "Emergency address".to_string())
}

fn of_status(status: EmergencyStatus) -> (EmergencyState, Option<String>) {
    match status {
        EmergencyStatus::Registering => (EmergencyState::Registering, None),
        EmergencyStatus::Registered => (EmergencyState::Registered, None),
        EmergencyStatus::Unregistering => (EmergencyState::Unregistering, None),
        EmergencyStatus::Unregistered => (EmergencyState::Unregistered, None),
        EmergencyStatus::Failed(reason) => (EmergencyState::Failed, Some(reason)),
    }
}

/// Ask the provider to register `address` for the number, and what that
/// came to. A provider that cleared the old address at once is asked
/// again; one that refused the address has failed it; one that could not
/// be reached leaves it registering, for the sweep to ask again.
async fn ask(
    p: &dyn PstnProvider,
    number_id: &str,
    address: &EmergencyAddress,
    key: String,
) -> ProviderEmergency {
    let mut tries = 0;
    loop {
        tries += 1;
        let outcome = p.register_emergency(number_id, address).await;
        let (state, address_id, reason) = match outcome {
            Ok(reg) => {
                let (state, reason) = of_status(reg.status);
                (state, reg.address_id, reason)
            }
            Err(PstnError {
                status: Some(400..=499),
                message,
            }) => (EmergencyState::Failed, None, Some(message)),
            Err(e) => {
                tracing::warn!(number = %number_id, error = %e.message, "PSTN emergency registration: provider unreachable; the sweep asks again");
                (EmergencyState::Registering, None, None)
            }
        };
        if state == EmergencyState::Unregistered && tries < 2 {
            continue;
        }
        return ProviderEmergency {
            // Asked and answered with nothing held: still to be registered.
            state: if state == EmergencyState::Unregistered {
                EmergencyState::Registering
            } else {
                state
            },
            address_id,
            address_key: Some(key),
            reason,
        };
    }
}

fn failed_event(n: &PhoneNumber, account_id: &str) -> Option<fcp_events::PstnEvent> {
    let e = n.provider.as_ref()?.emergency.as_ref()?;
    (e.state == EmergencyState::Failed).then(|| {
        fcp_events::PstnEvent::EmergencyRegistrationFailed {
            tenant_id: n.tenant_id,
            account_id: account_id.to_string(),
            phone_number: n.e164.clone(),
            reason: e.reason.clone().unwrap_or_default(),
            timestamp: SystemTime::now(),
        }
    })
}

/// What a change to a provider's number needs of its provider, done before
/// the number is kept: its emergency address registered when it is new or
/// edited, and its caller name listed when `cnam_changed`. The event to
/// publish once it is kept, when the provider refused the address.
///
/// A caller name the provider refuses fails the request; an address it
/// refuses is kept as failed, since the rest of the change stands.
pub(crate) async fn on_change(
    state: &ApiState,
    account: &PstnAccount,
    number: &mut PhoneNumber,
    cnam_changed: bool,
) -> Result<Option<fcp_events::PstnEvent>, ApiError> {
    let Some(number_id) = number
        .provider
        .as_ref()
        .and_then(|p| p.provider_number_id.clone())
    else {
        return Ok(None);
    };
    let p = provider(&state.pstn.providers, &account.credentials);
    if cnam_changed {
        let listed = number.provider.as_ref().and_then(|d| d.cnam_listed.clone());
        if listed != number.cnam {
            let took = p
                .set_cnam(&number_id, number.cnam.as_deref())
                .await
                .map_err(provider_error)?;
            if took {
                if let Some(d) = number.provider.as_mut() {
                    d.cnam_listed = number.cnam.clone();
                }
            }
        }
    }
    let Some(address) = number.e911_address.clone() else {
        return Ok(None);
    };
    let key = address.registration_key();
    let current = number.provider.as_ref().and_then(|d| d.emergency.clone());
    if current
        .as_ref()
        .is_some_and(|e| e.address_key.as_deref() == Some(key.as_str()))
    {
        // This address is registered, on its way, or refused already.
        return Ok(None);
    }
    let name = tenant_name(state, &number.tenant_id).await;
    let asked = ask(
        p.as_ref(),
        &number_id,
        &emergency_address(&name, &address),
        key,
    )
    .await;
    tracing::info!(number = %number.e164, state = ?asked.state, "PSTN emergency address asked for");
    if let Some(d) = number.provider.as_mut() {
        d.emergency = Some(asked);
    }
    Ok(failed_event(number, &account.id))
}

/// One pass of the emergency sweep: each number whose registration the
/// provider has not finished is asked about again; one whose old address
/// is now cleared (Twilio), or which never reached the provider, has its
/// address registered. How many numbers changed.
pub async fn sweep_emergency(state: &ApiState) -> usize {
    let Some(storage) = state.storage.as_ref() else {
        return 0;
    };
    let Some(pstn) = storage.pstn_account_store() else {
        return 0;
    };
    let waiting = match pstn.list_emergency_pending_numbers().await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(error = %e, "PSTN emergency sweep: could not list numbers");
            return 0;
        }
    };
    let mut changed = 0;
    for mut n in waiting {
        let (Some(account_id), Some(details)) = (n.pstn_account_id.clone(), n.provider.clone())
        else {
            continue;
        };
        let (Some(number_id), Some(before)) = (details.provider_number_id, details.emergency)
        else {
            continue;
        };
        let Ok(Some(account)) = pstn.get_pstn_account(&account_id).await else {
            continue;
        };
        let p = provider(&state.pstn.providers, &account.credentials);
        let status = match p.emergency_status(&number_id).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(number = %n.e164, error = %e.message, "PSTN emergency sweep: could not ask the provider");
                continue;
            }
        };
        let (now, reason) = of_status(status);
        let after = match now {
            EmergencyState::Unregistered => {
                // Cleared, or never set: register what the number has now.
                let Some(address) = n.e911_address.clone() else {
                    continue;
                };
                let name = tenant_name(state, &n.tenant_id).await;
                ask(
                    p.as_ref(),
                    &number_id,
                    &emergency_address(&name, &address),
                    address.registration_key(),
                )
                .await
            }
            _ => ProviderEmergency {
                state: now,
                reason,
                ..before.clone()
            },
        };
        if after == before {
            continue;
        }
        if let Some(d) = n.provider.as_mut() {
            d.emergency = Some(after);
        }
        n.updated_at = SystemTime::now();
        match storage.put_phone_number(n.clone()).await {
            Ok(()) => {
                changed += 1;
                tracing::info!(number = %n.e164, state = ?n.provider.as_ref().and_then(|d| d.emergency.as_ref()).map(|e| e.state), "PSTN emergency registration moved");
                if let Some(event) = failed_event(&n, &account_id) {
                    crate::v1::pstn_numbers::publish(state, event).await;
                }
            }
            Err(e) => {
                tracing::warn!(number = %n.e164, error = %e, "PSTN emergency sweep: could not keep a number")
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_put_as_the_provider_registers_it() {
        let mut a = E911Address::new(
            "100 Main St".into(),
            "Austin".into(),
            "TX".into(),
            "78701".into(),
            "USA".into(),
        );
        a.address2 = Some(" Suite 4 ".into());
        let e = emergency_address("Acme", &a);
        assert_eq!(e.street, "100 Main St Suite 4");
        assert_eq!(e.country, "US");
        assert_eq!(e.name, "Acme");
        let key = a.registration_key();
        a.city = "  austin ".into();
        assert_eq!(
            a.registration_key(),
            key,
            "case and spacing are not an edit"
        );
        a.postal_code = "78702".into();
        assert_ne!(a.registration_key(), key);
    }
}
