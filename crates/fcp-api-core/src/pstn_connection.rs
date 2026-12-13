//! A provider account's connection (`docs/CLOUD_PSTN_PROVIDERS.md` §3.2,
//! P2): the provider's trunk and FCP's, made together, looked at together,
//! repaired together and removed together.
//!
//! - **The provider's half** is made by [`PstnProvider::ensure_connection`]
//!   to FCP's edge (`[pstn] edge_uris`) with generated digest credentials,
//!   TLS and SRTP as `[pstn]` and the account say (Q4), and the account's
//!   countries (Q6).
//! - **FCP's half** is a trunk marked with the account
//!   (`Trunk::pstn_account_id`): the tenant's for a tenant's account, the
//!   platform's (no tenant) for the platform's. It dials the provider's
//!   termination host with the same credentials and takes calls from the
//!   provider's signalling ranges.
//! - **Drift** is every difference between either half and what it should
//!   be, each named. Nothing is changed without a repair.

use crate::error::ApiError;
use crate::pstn::{drift, provider, ConnectionRef, ConnectionSpec, ConnectionState, PstnError};
use crate::state::ApiState;
use fcp_core::pstn::{
    signalling_ranges, PstnAccount, PstnAccountStore, PstnConnection, PstnProviderKind,
};
use fcp_core::transport::TransportType;
use fcp_core::trunk::{SrtpMode, TrunkCredentials, TrunkDirection};
use fcp_core::{TenantId, Trunk, TrunkId, TrunkStore};
use rand::Rng;
use std::sync::Arc;
use std::time::SystemTime;

/// How a provider's failure reaches the caller: a refusal in its words, or
/// a provider that could not be asked.
pub(crate) fn provider_error(e: PstnError) -> ApiError {
    match e.status {
        Some(400..=499) => ApiError::BadRequest(e.message),
        _ => ApiError::ServiceUnavailable(e.message),
    }
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

/// The account's short id: the first twelve of its hex.
fn short_id(account: &PstnAccount) -> String {
    let hex = account.id.trim_start_matches("pstn-");
    hex.chars().take(12).collect()
}

/// The provider's name for the connection, and Twilio's trunk domain:
/// `fcp-<short id>`.
pub fn connection_name(account: &PstnAccount) -> String {
    format!("fcp-{}", short_id(account))
}

/// New digest credentials: a username unique to this making (Twilio keeps
/// a username's first password, so new credentials need a new name) and a
/// password with upper and lower case and digits, which Twilio requires.
fn new_credentials(account: &PstnAccount) -> (String, String) {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    let suffix: String = (0..6)
        .map(|_| char::from(b"0123456789abcdef"[rng.gen_range(0..16)]))
        .collect();
    let short = short_id(account);
    let username = format!("fcp{}{suffix}", short.get(..6).unwrap_or(&short));
    loop {
        let password: String = (0..28)
            .map(|_| char::from(ALPHABET[rng.gen_range(0..ALPHABET.len())]))
            .collect();
        if password.chars().any(|c| c.is_ascii_uppercase())
            && password.chars().any(|c| c.is_ascii_lowercase())
            && password.chars().any(|c| c.is_ascii_digit())
        {
            return (username, password);
        }
    }
}

/// Where the provider's calls come from: `[pstn.ranges]`, else the lists
/// FCP ships.
pub fn ranges(state: &ApiState, kind: PstnProviderKind) -> Vec<String> {
    let configured = match kind {
        PstnProviderKind::Twilio => &state.pstn.ranges.twilio,
        PstnProviderKind::Telnyx => &state.pstn.ranges.telnyx,
    };
    configured
        .clone()
        .unwrap_or_else(|| signalling_ranges(kind))
}

/// The caller IDs the provider accepts on the connection (§3.5): Twilio's
/// are the account's numbers, Telnyx takes any.
async fn owned_numbers(
    account: &PstnAccount,
    p: &dyn crate::pstn::PstnProvider,
) -> Result<Option<Vec<String>>, ApiError> {
    match account.provider {
        PstnProviderKind::Twilio => {
            let mut numbers: Vec<String> = p
                .list_numbers()
                .await
                .map_err(provider_error)?
                .into_iter()
                .map(|n| n.phone_number)
                .collect();
            numbers.sort();
            numbers.dedup();
            Ok(Some(numbers))
        }
        PstnProviderKind::Telnyx => Ok(None),
    }
}

/// What the account's connection should be, with these credentials.
fn spec(
    state: &ApiState,
    account: &PstnAccount,
    username: &str,
    password: &str,
) -> Result<ConnectionSpec, ApiError> {
    if state.pstn.edge_uris.is_empty() {
        return Err(ApiError::Conflict(
            "FCP has no address for providers to send calls to: set [pstn] edge_uris on the admin"
                .into(),
        ));
    }
    Ok(ConnectionSpec {
        name: connection_name(account),
        edge_uris: state.pstn.edge_uris.clone(),
        tls: state.pstn.tls_for(account.settings.tls),
        username: username.to_string(),
        password: password.to_string(),
        allowed_countries: account.settings.allowed_countries.clone(),
    })
}

/// FCP's trunk for the connection: `existing` brought to what it should
/// be, or a new one.
fn trunk_for(
    account: &PstnAccount,
    spec: &ConnectionSpec,
    termination_host: &str,
    ranges: Vec<String>,
    owned_numbers: Option<Vec<String>>,
    existing: Option<Trunk>,
) -> Trunk {
    let mut trunk = existing.unwrap_or_else(|| {
        let mut t = Trunk::new(
            format!("{} {}", account.provider.display_name(), account.name),
            account.tenant_id.unwrap_or_else(TenantId::nil),
        );
        t.id = TrunkId::new();
        t.tenant_id = account.tenant_id;
        t
    });
    trunk.enabled = true;
    trunk.direction = TrunkDirection::Bidirectional;
    trunk.hosts = vec![termination_host.to_string()];
    trunk.transport.protocol = if spec.tls {
        TransportType::Tls
    } else {
        TransportType::Udp
    };
    trunk.transport.port = None;
    trunk.transport.verify_tls = true;
    trunk.credentials = Some(TrunkCredentials {
        username: spec.username.clone(),
        password: spec.password.clone(),
        realm: None,
    });
    trunk.register = false;
    trunk.inbound_sources = ranges;
    trunk.send_e164 = true;
    trunk.srtp.mode = if spec.tls {
        SrtpMode::Required
    } else {
        SrtpMode::Disabled
    };
    trunk.emergency_capable = true;
    trunk.site_id = None;
    trunk.link = None;
    trunk.pstn_account_id = Some(account.id.clone());
    trunk.owned_numbers = owned_numbers;
    if trunk.description.is_none() {
        trunk.description = Some(format!(
            "Made by the {} account's connection; repaired, not edited",
            account.provider.display_name()
        ));
    }
    trunk.updated_at = SystemTime::now();
    trunk
}

/// Every difference between FCP's trunk and what it should be.
fn trunk_drift(expected: &Trunk, have: Option<&Trunk>) -> Vec<String> {
    let Some(have) = have else {
        return vec!["FCP's trunk is gone".to_string()];
    };
    let mut found = Vec::new();
    if !have.enabled {
        found.push("FCP's trunk is disabled".to_string());
    }
    if have.hosts != expected.hosts {
        found.push(format!(
            "FCP's trunk dials {}, not {}",
            have.hosts.join(", "),
            expected.hosts.join(", ")
        ));
    }
    if have.credentials.as_ref().map(|c| &c.username)
        != expected.credentials.as_ref().map(|c| &c.username)
    {
        found.push("FCP's trunk does not have the connection's credentials".to_string());
    }
    let sorted = |v: &[String]| {
        let mut v = v.to_vec();
        v.sort();
        v
    };
    if sorted(&have.inbound_sources) != sorted(&expected.inbound_sources) {
        found.push("FCP's trunk takes calls from other addresses than the provider's".to_string());
    }
    if have.transport.protocol != expected.transport.protocol
        || have.srtp.mode != expected.srtp.mode
    {
        found.push(if expected.transport.protocol == TransportType::Tls {
            "FCP's trunk does not use TLS and SRTP".to_string()
        } else {
            "FCP's trunk asks for TLS and SRTP".to_string()
        });
    }
    found
}

fn store(state: &ApiState) -> Result<&Arc<dyn PstnAccountStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.pstn_account_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Provider accounts are not stored here".into()))
}

async fn trunk_of(state: &ApiState, id: Option<&TrunkId>) -> Result<Option<Trunk>, ApiError> {
    let (Some(storage), Some(id)) = (state.storage.as_ref(), id) else {
        return Ok(None);
    };
    storage.get_trunk(id).await.map_err(internal)
}

async fn keep_trunk(state: &ApiState, trunk: &Trunk) -> Result<(), ApiError> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("Trunks are not stored here".into()))?;
    storage.put_trunk(trunk.clone()).await.map_err(|e| {
        let text = e.to_string();
        if text.contains("duplicate key") || text.contains("unique") {
            ApiError::Conflict(format!(
                "A trunk named {} exists already; rename it, then try again",
                trunk.name
            ))
        } else {
            internal(e)
        }
    })?;
    announce(state, trunk).await;
    Ok(())
}

async fn announce(state: &ApiState, trunk: &Trunk) {
    crate::v1::trunks::announce_trunk_change(
        state,
        &trunk.id.to_string(),
        trunk.tenant_id.unwrap_or_else(TenantId::nil),
    )
    .await;
}

fn refs_of(connection: &PstnConnection) -> ConnectionRef {
    ConnectionRef {
        ids: connection.refs.clone(),
    }
}

/// The provider's half as it is, or why it is not there.
async fn described(
    account: &PstnAccount,
    state: &ApiState,
    refs: &ConnectionRef,
) -> Result<ConnectionState, ApiError> {
    provider(&state.pstn.providers, &account.credentials)
        .describe_connection(refs)
        .await
        .map_err(provider_error)?
        .ok_or_else(|| {
            ApiError::ServiceUnavailable(format!(
                "{} has no connection by the ids it gave",
                account.provider.display_name()
            ))
        })
}

/// Make the account's connection: the provider's half, then FCP's trunk.
/// A trunk that cannot be kept takes the provider's half away again.
pub async fn make(state: &ApiState, account: &PstnAccount) -> Result<PstnConnection, ApiError> {
    let store = store(state)?;
    if store
        .get_pstn_connection(&account.id)
        .await
        .map_err(internal)?
        .is_some()
    {
        return Err(ApiError::Conflict(
            "The account has a connection; repair it instead".into(),
        ));
    }
    let (username, password) = new_credentials(account);
    let spec = spec(state, account, &username, &password)?;
    let p = provider(&state.pstn.providers, &account.credentials);
    let refs = p
        .ensure_connection(&spec, None)
        .await
        .map_err(provider_error)?;
    let made = described(account, state, &refs).await?;
    let owned = owned_numbers(account, p.as_ref()).await?;
    let trunk = trunk_for(
        account,
        &spec,
        &made.termination_host,
        ranges(state, account.provider),
        owned,
        None,
    );
    if let Err(e) = keep_trunk(state, &trunk).await {
        if let Err(undo) = p.remove_connection(&refs).await {
            tracing::warn!(account = %account.id, error = %undo.message, "Could not take back the provider's half of a connection FCP could not finish");
        }
        return Err(e);
    }
    let now = SystemTime::now();
    let connection = PstnConnection {
        account_id: account.id.clone(),
        refs: refs.ids,
        trunk_id: Some(trunk.id.clone()),
        drift: Vec::new(),
        checked_at: Some(now),
        created_at: now,
        updated_at: now,
    };
    store
        .put_pstn_connection(&connection)
        .await
        .map_err(internal)?;
    tracing::info!(
        account = %account.id,
        provider = %account.provider,
        trunk = %trunk.id,
        tls = spec.tls,
        "PSTN connection made"
    );
    Ok(connection)
}

/// Look at both halves and keep what differs; the differences.
pub async fn look(
    state: &ApiState,
    account: &PstnAccount,
    connection: &PstnConnection,
) -> Result<Vec<String>, ApiError> {
    let trunk = trunk_of(state, connection.trunk_id.as_ref()).await?;
    let (username, password) = trunk
        .as_ref()
        .and_then(|t| t.credentials.as_ref())
        .map(|c| (c.username.clone(), c.password.clone()))
        .unwrap_or_default();
    let spec = spec(state, account, &username, &password)?;
    let mut found = Vec::new();
    let refs = refs_of(connection);
    let termination_host = match provider(&state.pstn.providers, &account.credentials)
        .describe_connection(&refs)
        .await
    {
        Ok(Some(have)) => {
            found.extend(drift(&spec, &have));
            Some(have.termination_host)
        }
        Ok(None) => {
            found.push(format!(
                "{}'s half of the connection is gone",
                account.provider.display_name()
            ));
            None
        }
        Err(e) => return Err(provider_error(e)),
    };
    let expected = trunk_for(
        account,
        &spec,
        termination_host
            .as_deref()
            .or_else(|| {
                trunk
                    .as_ref()
                    .and_then(|t| t.hosts.first().map(String::as_str))
            })
            .unwrap_or_default(),
        ranges(state, account.provider),
        trunk.as_ref().and_then(|t| t.owned_numbers.clone()),
        trunk.clone(),
    );
    found.extend(trunk_drift(&expected, trunk.as_ref()));
    // The numbers the provider accepts as caller ID are kept current: not
    // drift, but what the trunk needs to know (§3.5).
    if let Some(mut have) = trunk.filter(|_| account.provider == PstnProviderKind::Twilio) {
        let p = provider(&state.pstn.providers, &account.credentials);
        let owned = owned_numbers(account, p.as_ref()).await?;
        if owned != have.owned_numbers {
            have.owned_numbers = owned;
            have.updated_at = SystemTime::now();
            keep_trunk(state, &have).await?;
        }
    }
    store(state)?
        .set_pstn_connection_drift(&account.id, &found)
        .await
        .map_err(internal)?;
    if found != connection.drift && !found.is_empty() {
        tracing::warn!(account = %account.id, drift = ?found, "A PSTN connection has drifted");
        crate::v1::pstn_numbers::publish(
            state,
            fcp_events::PstnEvent::ConnectionDrifted {
                tenant_id: account.tenant_id,
                account_id: account.id.clone(),
                drift: found.clone(),
                timestamp: SystemTime::now(),
            },
        )
        .await;
    }
    Ok(found)
}

/// Bring a Twilio connection's trunk up to date with the numbers the
/// account holds (§3.5), after numbers were bought, imported or released:
/// a caller ID is checked against them at once, not at the next look. A
/// failure is logged; the next look puts it right.
pub async fn refresh_owned_numbers(state: &ApiState, account: &PstnAccount) {
    if account.provider != PstnProviderKind::Twilio {
        return;
    }
    let Ok(store) = store(state) else {
        return;
    };
    let Ok(Some(connection)) = store.get_pstn_connection(&account.id).await else {
        return;
    };
    let Ok(Some(mut trunk)) = trunk_of(state, connection.trunk_id.as_ref()).await else {
        return;
    };
    let p = provider(&state.pstn.providers, &account.credentials);
    match owned_numbers(account, p.as_ref()).await {
        Ok(owned) if owned != trunk.owned_numbers => {
            trunk.owned_numbers = owned;
            trunk.updated_at = SystemTime::now();
            if let Err(e) = keep_trunk(state, &trunk).await {
                tracing::warn!(account = %account.id, error = ?e, "Could not keep the account's numbers on its trunk");
            }
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(account = %account.id, error = ?e, "Could not read the account's numbers for its trunk")
        }
    }
}

/// Put both halves back as they should be: the provider's objects reused
/// where they are still there, FCP's trunk rewritten (or made again, with
/// new credentials, when it is gone).
pub async fn repair(
    state: &ApiState,
    account: &PstnAccount,
    connection: &PstnConnection,
) -> Result<PstnConnection, ApiError> {
    let trunk = trunk_of(state, connection.trunk_id.as_ref()).await?;
    let (username, password) = trunk
        .as_ref()
        .and_then(|t| t.credentials.clone())
        .filter(|c| !c.username.is_empty() && !c.password.is_empty())
        .map(|c| (c.username, c.password))
        .unwrap_or_else(|| new_credentials(account));
    let spec = spec(state, account, &username, &password)?;
    let p = provider(&state.pstn.providers, &account.credentials);
    let refs = p
        .ensure_connection(&spec, Some(&refs_of(connection)))
        .await
        .map_err(provider_error)?;
    let have = described(account, state, &refs).await?;
    let owned = owned_numbers(account, p.as_ref()).await?;
    let fixed = trunk_for(
        account,
        &spec,
        &have.termination_host,
        ranges(state, account.provider),
        owned,
        trunk,
    );
    keep_trunk(state, &fixed).await?;
    let repaired = PstnConnection {
        refs: refs.ids,
        trunk_id: Some(fixed.id.clone()),
        drift: Vec::new(),
        checked_at: Some(SystemTime::now()),
        ..connection.clone()
    };
    store(state)?
        .put_pstn_connection(&repaired)
        .await
        .map_err(internal)?;
    tracing::info!(account = %account.id, trunk = %fixed.id, "PSTN connection repaired");
    Ok(repaired)
}

/// Remove both halves. Refused while numbers at the provider are on it.
pub async fn remove(
    state: &ApiState,
    account: &PstnAccount,
    connection: &PstnConnection,
) -> Result<(), ApiError> {
    let p = provider(&state.pstn.providers, &account.credentials);
    let refs = refs_of(connection);
    let on_it = refs
        .get("trunk_sid")
        .or_else(|| refs.get("connection_id"))
        .map(str::to_string);
    if let Some(on_it) = on_it {
        let numbers = p.list_numbers().await.map_err(provider_error)?;
        let attached = numbers
            .iter()
            .filter(|n| n.attached_to.as_deref() == Some(on_it.as_str()))
            .count();
        if attached > 0 {
            return Err(ApiError::Conflict(format!(
                "{attached} number{} on this connection; detach or release {} first",
                if attached == 1 { " is" } else { "s are" },
                if attached == 1 { "it" } else { "them" }
            )));
        }
    }
    p.remove_connection(&refs).await.map_err(provider_error)?;
    if let Some(trunk) = trunk_of(state, connection.trunk_id.as_ref()).await? {
        if let Some(storage) = state.storage.as_ref() {
            storage.delete_trunk(&trunk.id).await.map_err(internal)?;
        }
        announce(state, &trunk).await;
    }
    store(state)?
        .delete_pstn_connection(&account.id)
        .await
        .map_err(internal)?;
    tracing::info!(account = %account.id, "PSTN connection removed");
    Ok(())
}

/// How often every connection is looked at (§3.2).
pub const DRIFT_SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

/// Look at every connection whose account's credentials work, once an
/// hour, one admin replica at a time. Differences are kept and shown;
/// nothing is repaired without a request.
/// `state` as each change of the settings makes it (`docs/LIVE_SETTINGS.md`
/// L4): the providers' settings are read at each pass.
pub fn spawn_drift_sweep(state: fcp_core::live::Slot<ApiState>) {
    tokio::spawn(async move {
        let current = state;
        let mut tick = tokio::time::interval(DRIFT_SWEEP_EVERY);
        loop {
            tick.tick().await;
            let state = current.get();
            let Some(storage) = state.storage.clone() else {
                continue;
            };
            use fcp_core::storage::CdrStore;
            let lock = match storage.try_maintenance_lock("fcp:pstn-drift").await {
                Ok(Some(lock)) => lock,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "PSTN drift sweep: could not take the lock");
                    continue;
                }
            };
            sweep_drift(&state).await;
            lock.release().await;
        }
    });
}

/// One pass of the drift sweep; how many connections were looked at.
pub async fn sweep_drift(state: &ApiState) -> usize {
    let Ok(store) = store(state) else {
        return 0;
    };
    let connections = match store.list_pstn_connections().await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "PSTN drift sweep: could not list connections");
            return 0;
        }
    };
    let mut looked = 0;
    for c in connections {
        let account = match store.get_pstn_account(&c.account_id).await {
            Ok(Some(a)) => a,
            _ => continue,
        };
        if account.status == fcp_core::pstn::PstnAccountStatus::Failing {
            continue;
        }
        match look(state, &account, &c).await {
            Ok(_) => looked += 1,
            Err(e) => {
                tracing::warn!(account = %account.id, error = ?e, "PSTN drift sweep: could not look at a connection")
            }
        }
    }
    looked
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcp_core::pstn::{PstnAccountSettings, PstnAccountStatus, PstnCredentials};

    fn account() -> PstnAccount {
        PstnAccount {
            id: "pstn-0123456789abcdef0123456789abcdef".into(),
            tenant_id: None,
            provider: PstnProviderKind::Twilio,
            name: "Main".into(),
            credentials: PstnCredentials::Twilio {
                account_sid: "AC1".into(),
                api_key_sid: None,
                secret: "s".into(),
            },
            settings: PstnAccountSettings::default(),
            status: PstnAccountStatus::Ok,
            status_reason: None,
            checked_at: None,
            created_by: None,
            created_at: SystemTime::now(),
            updated_at: SystemTime::now(),
        }
    }

    #[test]
    fn credentials_are_new_each_time_and_strong() {
        let a = account();
        let (u1, p1) = new_credentials(&a);
        let (u2, _) = new_credentials(&a);
        assert!(u1.starts_with("fcp012345"), "{u1}");
        assert_ne!(u1, u2);
        assert_eq!(p1.len(), 28);
        assert!(p1.chars().any(|c| c.is_ascii_uppercase()));
        assert!(p1.chars().any(|c| c.is_ascii_digit()));
        assert_eq!(connection_name(&a), "fcp-0123456789ab");
    }

    #[test]
    fn a_platform_accounts_trunk_is_the_platforms() {
        let a = account();
        let spec = ConnectionSpec {
            name: connection_name(&a),
            edge_uris: vec!["sip:edge.example.com:5061;transport=tls".into()],
            tls: true,
            username: "fcpu".into(),
            password: "Pw1".into(),
            allowed_countries: vec!["US".into()],
        };
        let t = trunk_for(
            &a,
            &spec,
            "fcp-x.pstn.twilio.com",
            vec!["54.172.60.0/30".into()],
            Some(vec!["+15125550100".into()]),
            None,
        );
        assert_eq!(t.tenant_id, None);
        assert_eq!(t.name, "Twilio Main");
        assert_eq!(t.hosts, ["fcp-x.pstn.twilio.com"]);
        assert_eq!(t.transport.protocol, TransportType::Tls);
        assert_eq!(t.srtp.mode, SrtpMode::Required);
        assert!(t.send_e164 && t.emergency_capable && t.takes_inbound());
        assert_eq!(t.pstn_account_id.as_deref(), Some(a.id.as_str()));
        assert!(trunk_drift(&t, Some(&t)).is_empty());

        let mut off = t.clone();
        off.hosts = vec!["elsewhere".into()];
        off.inbound_sources.clear();
        off.enabled = false;
        assert_eq!(trunk_drift(&t, Some(&off)).len(), 3);
        assert_eq!(trunk_drift(&t, None), ["FCP's trunk is gone"]);
    }
}
