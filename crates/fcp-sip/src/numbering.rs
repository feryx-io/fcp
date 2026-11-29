//! Extensions as a caller reaches them (`docs/LOCATION_DIAL_PLANS.md` L3).
//!
//! In a tenant numbering across the tenant, a number is the tenant's and
//! every lookup is (tenant, number), as it always was. In a tenant numbering
//! by location, a number may repeat across locations, so a lookup takes the
//! location it is made from: the site prefix and a site code name another
//! location's extension, a short number the location's own, else the
//! tenant's own (an extension with no location). A number only another
//! location has is not reached without its site code; a lookup from nowhere
//! (no location known) reaches the tenant's own and site codes.
//!
//! Every path that turns a dialed or stored number into an extension —
//! forwards and find-me, transfers, the flow `Dial` node, BLF, MWI,
//! hoteling, queue login, a device's lines — asks here.

use fcp_core::dial_plan::{LocationDialPlan, Numbering, TenantDialPlan};
use fcp_core::{DynStorage, Extension, LocationId, TenantId, UserId};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

type Held<T> = dashmap::DashMap<TenantId, (Instant, T)>;

static PLANS: LazyLock<Held<TenantDialPlan>> = LazyLock::new(dashmap::DashMap::new);

/// How long a tenant's plans are held before they are read again.
const HOLD: Duration = Duration::from_secs(15);

/// The tenant's dial plan, read at most every 15 s. The default (numbering
/// across the tenant) when there is no store or it cannot be read.
pub async fn tenant_plan(storage: &DynStorage, tenant: &TenantId) -> TenantDialPlan {
    if let Some(held) = PLANS.get(tenant) {
        if held.0.elapsed() < HOLD {
            return held.1.clone();
        }
    }
    let Some(store) = storage.dial_plan_store() else {
        return TenantDialPlan::default();
    };
    match store.get_tenant_dial_plan(tenant).await {
        Ok(plan) => {
            PLANS.insert(*tenant, (Instant::now(), plan.clone()));
            plan
        }
        Err(e) => {
            tracing::warn!(tenant = %tenant, error = %e, "The tenant's dial plan could not be read");
            TenantDialPlan::default()
        }
    }
}

/// Every location's plan in the tenant, read each time: a site code
/// changed is a site code dialed at once.
pub async fn location_plans(
    storage: &DynStorage,
    tenant: &TenantId,
) -> Vec<(LocationId, LocationDialPlan)> {
    let Some(store) = storage.dial_plan_store() else {
        return Vec::new();
    };
    match store.list_location_dial_plans(tenant).await {
        Ok(plans) => plans,
        Err(e) => {
            tracing::warn!(tenant = %tenant, error = %e, "The locations' dial plans could not be read");
            Vec::new()
        }
    }
}

/// Which site serves `location` (L4), as seen from `here` (this node's
/// site, `None` at the cloud): its site, or `None` for the cloud. A
/// location that names nobody is served wherever the call is — `here`.
pub async fn served_by(
    storage: &DynStorage,
    tenant: &TenantId,
    location: Option<&LocationId>,
    here: Option<fcp_core::SiteId>,
) -> Option<fcp_core::SiteId> {
    use fcp_core::dial_plan::ServedBy;
    let Some(location) = location else {
        return here;
    };
    match location_plans(storage, tenant)
        .await
        .into_iter()
        .find(|(id, _)| id == location)
        .and_then(|(_, plan)| plan.served_by)
    {
        Some(ServedBy::Site(site)) => Some(site),
        Some(ServedBy::Cloud) => None,
        None => here,
    }
}

/// Whether the tenant numbers by location.
pub async fn by_location(storage: &DynStorage, tenant: &TenantId) -> bool {
    tenant_plan(storage, tenant).await.numbering == Numbering::Location
}

/// The extension `dialed` reaches from `from` (`None`: from nowhere).
///
/// A tenant numbering across the tenant: (tenant, number), wherever the
/// caller is. By location: a site code and an extension name that
/// location's; otherwise `from`'s own, else the tenant's own.
pub async fn extension_at(
    storage: &DynStorage,
    tenant: &TenantId,
    from: Option<&LocationId>,
    dialed: &str,
) -> Option<Extension> {
    use fcp_core::storage::ExtensionStore;
    let plan = tenant_plan(storage, tenant).await;
    if plan.numbering != Numbering::Location {
        return storage
            .get_extension_by_number(tenant, dialed)
            .await
            .ok()
            .flatten();
    }
    let plans = location_plans(storage, tenant).await;
    if let Some((other, ext)) = fcp_core::dial_plan::by_site_code(dialed, &plan, &plans) {
        return storage
            .get_extension_at(tenant, Some(&other), ext)
            .await
            .ok()
            .flatten()
            .filter(|row| row.location_id == Some(other));
    }
    storage
        .get_extension_at(tenant, from, dialed)
        .await
        .ok()
        .flatten()
}

/// The user `dialed` is from `from`: an extension pointing at a user, else
/// a SIP name of the tenant (unique across it, wherever the user is).
pub async fn user_at(
    storage: &DynStorage,
    tenant: &TenantId,
    from: Option<&LocationId>,
    dialed: &str,
) -> Option<UserId> {
    use fcp_core::storage::CredentialStore;
    if let Some(ext) = extension_at(storage, tenant, from, dialed).await {
        if let fcp_core::ExtensionTarget::User(user_id) = ext.target {
            return Some(user_id);
        }
    }
    match storage.get_user_by_sip_name(dialed, tenant).await {
        Ok(Some(user)) => Some(user.id),
        _ => None,
    }
}

/// Where the person named `name` (a SIP name, or a number from nowhere) is:
/// their own extension's location, else the location they are placed at.
pub async fn location_of(
    storage: &DynStorage,
    tenant: &TenantId,
    name: &str,
) -> Option<LocationId> {
    use fcp_core::storage::CredentialStore;
    match storage.get_user_by_sip_name(name, tenant).await {
        Ok(Some(user)) => placed(storage, &user).await,
        _ => extension_at(storage, tenant, None, name)
            .await
            .and_then(|e| e.location_id),
    }
}

/// Where the user with `id` is: their own extension's location, else the
/// location they are placed at.
pub async fn location_of_user(storage: &DynStorage, id: &UserId) -> Option<LocationId> {
    use fcp_core::storage::CredentialStore;
    let user = storage.get_user_by_id(id).await.ok().flatten()?;
    placed(storage, &user).await
}

async fn placed(storage: &DynStorage, user: &fcp_core::storage::User) -> Option<LocationId> {
    if let Some(number) = user.extension.as_deref().filter(|n| !n.is_empty()) {
        if let Some(at) = own_extension(storage, &user.tenant_id, user, number)
            .await
            .and_then(|e| e.location_id)
        {
            return Some(at);
        }
    }
    user.location_id
}

/// The extension row that is a user's own `number`: the tenant's in a
/// tenant numbering across it; by location, the one at the user's location
/// (else the tenant's own), else wherever it is.
async fn own_extension(
    storage: &DynStorage,
    tenant: &TenantId,
    user: &fcp_core::storage::User,
    number: &str,
) -> Option<Extension> {
    use fcp_core::storage::ExtensionStore;
    let mine = |e: &Extension| e.target == fcp_core::ExtensionTarget::User(user.id);
    if !by_location(storage, tenant).await {
        return storage
            .get_extension_by_number(tenant, number)
            .await
            .ok()
            .flatten();
    }
    if let Some(e) = storage
        .get_extension_at(tenant, user.location_id.as_ref(), number)
        .await
        .ok()
        .flatten()
        .filter(mine)
    {
        return Some(e);
    }
    storage
        .list_extensions(tenant)
        .await
        .ok()?
        .into_iter()
        .find(|e| e.number == number && mine(e))
}

/// A stored target's number made a string that reaches the same extension
/// from anywhere, for a call placed on behalf of the user with `owner`'s
/// forwards or find-me (their location is where the number is read from).
/// A tenant numbering across the tenant: the number itself. By location: a
/// user's SIP name, else the site prefix, its location's site code and the
/// number, else the number (the tenant's own).
pub async fn reachable_from_anywhere(
    storage: &DynStorage,
    tenant: &TenantId,
    owner: Option<&UserId>,
    number: &str,
) -> String {
    if !by_location(storage, tenant).await {
        return number.to_string();
    }
    let from = match owner {
        Some(owner) => location_of_user(storage, owner).await,
        None => None,
    };
    reachable_from(storage, tenant, from.as_ref(), number).await
}

/// `number` as dialed from `from`, made a string that reaches the same
/// extension from anywhere (see [`reachable_from_anywhere`]).
pub async fn reachable_from(
    storage: &DynStorage,
    tenant: &TenantId,
    from: Option<&LocationId>,
    number: &str,
) -> String {
    use fcp_core::storage::CredentialStore;
    let plan = tenant_plan(storage, tenant).await;
    if plan.numbering != Numbering::Location {
        return number.to_string();
    }
    let Some(ext) = extension_at(storage, tenant, from, number).await else {
        return number.to_string();
    };
    if let fcp_core::ExtensionTarget::User(id) = &ext.target {
        if let Ok(Some(user)) = storage.get_user_by_id(id).await {
            return user.sip_name().to_string();
        }
    }
    let plans = location_plans(storage, tenant).await;
    dial_string(&plan, &plans, None, &ext.number, ext.location_id.as_ref())
        .unwrap_or_else(|| number.to_string())
}

/// The names a person's presence is laid on, lowercased: their SIP name and
/// their extension (and `also`, a number the admin named). Numbering by
/// location a number may repeat across locations, so a location's number
/// is named by its site code form instead (`8` `23` `101`), which a BLF key
/// at any location watches; a tenant-wide number stays as it is.
pub async fn presence_names(
    storage: &DynStorage,
    user: &fcp_core::storage::User,
    also: Option<&str>,
) -> Vec<String> {
    let mut names = vec![user.sip_name().to_lowercase()];
    let numbers: Vec<&str> = [also, user.extension.as_deref()]
        .into_iter()
        .flatten()
        .filter(|n| !n.is_empty())
        .collect();
    let plan = tenant_plan(storage, &user.tenant_id).await;
    let plans = if plan.numbering == Numbering::Location && !numbers.is_empty() {
        location_plans(storage, &user.tenant_id).await
    } else {
        Vec::new()
    };
    for number in numbers {
        let name = if plan.numbering == Numbering::Location {
            match own_extension(storage, &user.tenant_id, user, number).await {
                Some(ext) => {
                    match dial_string(&plan, &plans, None, &ext.number, ext.location_id.as_ref()) {
                        Some(name) => name,
                        None => continue,
                    }
                }
                None => continue,
            }
        } else {
            number.to_string()
        };
        let name = name.to_lowercase();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

pub use fcp_core::dial_plan::dial_string;
