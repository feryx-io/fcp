//! The deployment's SIP realm, as the admin computes digest hashes in it
//! (`docs/SINGLE-NODE-SETUP.md`, `docs/PROVISIONING.md` §5).
//!
//! A user's or a device's `sip_ha1_hash` is `MD5(name:realm:password)`, so
//! it opens only in the realm it was made in: the admin must make it in
//! the realm the deployment's registrars challenge with. The admin takes
//! `[sip] realm` when it is set, else the call managers' realm: the
//! settings store's `registrar.realm` (a platform setting, C5 of
//! `docs/CONFIGURATION_IN_DATABASE.md`), else `fcp.local`. The realm the
//! stored hashes were made in is recorded beside the settings
//! (`sip_hash_realm`). When the realm changes, every hash whose password is kept
//! (for provisioning) is made again in the new one; the rest cannot be,
//! and are named so their passwords can be set again.

use fcp_core::settings::SettingsStore;
use fcp_core::storage::{password::compute_ha1, CredentialStore, DeviceStore, TenantStore};
use fcp_core::DynStorage;
use tracing::{info, warn};

/// The realm before the admin had one of its own: every hash it made was
/// made in it.
pub const DEFAULT_REALM: &str = "fcp.local";

/// Where the realm came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealmSource {
    /// `[sip] realm`.
    Configured,
    /// The call managers' `registrar.realm`, from the settings store.
    CallManagers,
    Default,
}

/// The call managers' realm: the settings store's platform
/// `registrar.realm`, where a call manager reads it since C5 (the old
/// operational configuration's row is in the store since the admin's
/// import of it).
pub async fn call_managers_realm(settings: &dyn SettingsStore) -> Option<String> {
    let rows = settings.list_settings(false).await.ok()?;
    rows.into_iter().find_map(|row| {
        let platform = row.address.layer == fcp_core::settings::Layer::Platform
            && row.address.key == "registrar.realm";
        match (platform, row.value) {
            (true, fcp_core::settings::SettingValue::Value(v)) => v
                .as_str()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(String::from),
            _ => None,
        }
    })
}

/// The realm the admin computes hashes in, and where it came from.
pub async fn resolve(
    configured: Option<&str>,
    settings: Option<&dyn SettingsStore>,
) -> (String, RealmSource) {
    if let Some(realm) = configured.map(str::trim).filter(|r| !r.is_empty()) {
        if let Some(store) = settings {
            if let Some(theirs) = call_managers_realm(store).await {
                if !theirs.eq_ignore_ascii_case(realm) {
                    warn!(
                        admin = realm,
                        call_managers = %theirs,
                        "[sip] realm differs from the call managers' [registrar] realm: \
                         passwords set here will not open there"
                    );
                }
            }
        }
        return (realm.to_string(), RealmSource::Configured);
    }
    if let Some(store) = settings {
        if let Some(theirs) = call_managers_realm(store).await {
            return (theirs, RealmSource::CallManagers);
        }
    }
    (DEFAULT_REALM.to_string(), RealmSource::Default)
}

/// What adopting a new realm did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rehashed {
    pub from: String,
    pub users: u64,
    pub devices: u64,
    /// `user <name> (tenant <id>)` or `device <id>`: a hash with no kept
    /// password, which cannot be made again.
    pub unrecoverable: Vec<String>,
}

/// The realm the stored hashes were made in: the one recorded, else the
/// one the admin always used before it had a setting.
pub async fn recorded_realm(settings: &dyn SettingsStore) -> String {
    settings
        .recorded_sip_realm()
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| DEFAULT_REALM.to_string())
}

/// Make the stored hashes `realm`'s, once: when it differs from the realm
/// they were made in, every user's and device's hash whose password is
/// kept is made again; the rest are named. Recorded either way, so it
/// runs once per change. `None` when nothing changed.
pub async fn adopt(
    storage: &DynStorage,
    settings: &dyn SettingsStore,
    realm: &str,
) -> anyhow::Result<Option<Rehashed>> {
    let from = recorded_realm(settings).await;
    let record = || settings.record_sip_realm(realm);
    if from == realm {
        // Write it down the first time, so a later change knows.
        if settings.recorded_sip_realm().await?.is_none() {
            record().await?;
        }
        return Ok(None);
    }
    let mut done = Rehashed {
        from: from.clone(),
        ..Default::default()
    };
    for mut user in storage.list_users().await? {
        if user.sip_ha1_hash.is_none() {
            continue;
        }
        match user.sip_provisioning_password.clone() {
            Some(password) => {
                user.sip_ha1_hash = Some(compute_ha1(user.sip_name(), realm, &password));
                storage.put_user(user).await?;
                done.users += 1;
            }
            None => done.unrecoverable.push(format!(
                "user {} (tenant {})",
                user.username, user.tenant_id
            )),
        }
    }
    for tenant in storage.list_tenants().await? {
        for mut device in storage.list_devices(&tenant.id).await? {
            let (Some(username), Some(_)) = (device.sip_username.clone(), &device.sip_ha1_hash)
            else {
                continue;
            };
            match device.sip_provisioning_password.clone() {
                Some(password) => {
                    device.sip_ha1_hash = Some(compute_ha1(&username, realm, &password));
                    storage.put_device(device).await?;
                    done.devices += 1;
                }
                None => done.unrecoverable.push(format!("device {}", device.id)),
            }
        }
    }
    record().await?;
    info!(
        from = %from,
        to = realm,
        users = done.users,
        devices = done.devices,
        "The SIP realm changed: digest hashes made again"
    );
    if !done.unrecoverable.is_empty() {
        warn!(
            count = done.unrecoverable.len(),
            accounts = %done.unrecoverable.join(", "),
            "These digest hashes keep no password and stay in the old realm: set their SIP passwords again"
        );
    }
    Ok(Some(done))
}

/// How often [`follow`] looks at the call managers' realm.
pub const FOLLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Follow the realm while the admin runs: `[sip] realm` as `configured`
/// gives it now (`docs/LIVE_SETTINGS.md` L4), else the call managers'. A
/// call manager's first start imports its `registrar.realm` into the
/// settings store, and an operator changes either at System ›
/// Configuration, both while the admin is up, and the call managers take
/// the change without a restart (C5). Each change is adopted (the stored
/// hashes made again, except at a site, whose hashes are the cloud's) and
/// becomes the realm new hashes are made in.
pub fn follow(
    state: crate::ApiState,
    storage: std::sync::Arc<DynStorage>,
    settings: std::sync::Arc<dyn SettingsStore>,
    adopt_hashes: bool,
    configured: Box<dyn Fn() -> Option<String> + Send + Sync>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(FOLLOW_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let realm = match configured()
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
            {
                Some(realm) => realm,
                None => resolve(None, Some(settings.as_ref())).await.0,
            };
            if realm == state.realm() {
                continue;
            }
            if adopt_hashes {
                if let Err(e) = adopt(&storage, settings.as_ref(), &realm).await {
                    warn!(error = %e, realm = %realm, "The stored digest hashes could not be brought into the new SIP realm; tried again");
                    continue;
                }
            }
            info!(from = %state.realm(), to = %realm, "The SIP realm changed: the admin follows it");
            state.set_realm(realm);
        }
    })
}
