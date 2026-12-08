//! One tenant's dialable numbers, checked in one place
//! (`docs/LOCATION_DIAL_PLANS.md` L0): an extension, a parking lot's park
//! number and slots, a queue's number, a hunt group's number and a meeting
//! room's number are all dialed the same way, so none may take another's.

use crate::error::ApiError;
use fcp_core::storage::{ConferenceStore, ExtensionStore, QueueConfigStore};
use fcp_core::{ExtensionTarget, MeetingId, QueueConfigId, TenantId, UserId};

/// What is asking, so it is not counted against itself.
pub(crate) enum Owner<'a> {
    /// A new extension: any extension with the number is a clash.
    NewExtension,
    /// A user's own extension: the one that dials them is theirs.
    User(&'a UserId),
    /// A parking lot, by id.
    Lot(&'a str),
    /// A queue, by id when it exists.
    Queue(Option<&'a QueueConfigId>),
    /// A meeting, by id when it exists.
    Meeting(Option<&'a MeetingId>),
    /// A hunt group, by id when it exists (C9c).
    HuntGroup(Option<&'a str>),
}

/// The first of `numbers` that something else in the tenant already
/// answers, described ("1001 is an extension"); `None` when all are free.
pub(crate) async fn taken(
    storage: &fcp_core::DynStorage,
    tenant: &TenantId,
    numbers: &[String],
    owner: Owner<'_>,
) -> Result<Option<String>, ApiError> {
    taken_at(storage, tenant, numbers, owner, None).await
}

/// [`taken`] for numbers at `location`: in a tenant numbering by location
/// (`docs/LOCATION_DIAL_PLANS.md` L2) another location's extension is no
/// clash, but one with no location (the tenant's own), a lot, a queue, a
/// meeting room, a site code's start or 0 is.
pub(crate) async fn taken_at(
    storage: &fcp_core::DynStorage,
    tenant: &TenantId,
    numbers: &[String],
    owner: Owner<'_>,
    location: Option<&fcp_core::LocationId>,
) -> Result<Option<String>, ApiError> {
    if numbers.is_empty() {
        return Ok(None);
    }
    let internal = |e: anyhow::Error| ApiError::Internal(e.to_string());
    let has = |n: &str| numbers.iter().any(|m| m == n);
    let plan = match storage.dial_plan_store() {
        Some(store) => store.get_tenant_dial_plan(tenant).await.map_err(internal)?,
        None => Default::default(),
    };
    let by_location = plan.numbering == fcp_core::dial_plan::Numbering::Location;
    if let Some(n) = numbers.iter().find(|n| {
        n.as_str() == "0"
            || (by_location
                && plan
                    .site_prefix
                    .as_deref()
                    .is_some_and(|p| n.starts_with(p)))
    }) {
        return Ok(Some(if n == "0" {
            "0 is the operator".to_string()
        } else {
            format!("{n} starts with the site prefix, which dials another location")
        }));
    }

    for ext in storage.list_extensions(tenant).await.map_err(internal)? {
        if !has(&ext.number) {
            continue;
        }
        if by_location {
            if let (Some(here), Some(theirs)) = (location, ext.location_id.as_ref()) {
                if here != theirs {
                    continue;
                }
            }
        }
        if let Owner::User(user) = owner {
            if ext.target == ExtensionTarget::User(*user) {
                continue;
            }
        }
        return Ok(Some(format!("{} is an extension", ext.number)));
    }
    if let Some(lots) = storage.parking_lot_store() {
        for lot in lots.list_parking_lots(tenant).await.map_err(internal)? {
            if matches!(owner, Owner::Lot(id) if id == lot.id) {
                continue;
            }
            if let Some(n) = lot.numbers().find(|n| has(n)) {
                return Ok(Some(format!("{n} is in the parking lot {:?}", lot.name)));
            }
        }
    }
    for queue in storage.list_queue_configs(tenant).await.map_err(internal)? {
        if matches!(owner, Owner::Queue(Some(id)) if *id == queue.id) {
            continue;
        }
        if has(&queue.extension) {
            return Ok(Some(format!(
                "{} is the queue {:?}'s number",
                queue.extension, queue.name
            )));
        }
    }
    if let Some(groups) = storage.pbx_group_store() {
        for group in groups.list_hunt_groups(tenant).await.map_err(internal)? {
            if matches!(owner, Owner::HuntGroup(Some(id)) if id == group.id) {
                continue;
            }
            if has(&group.extension) {
                return Ok(Some(format!(
                    "{} is the hunt group {:?}'s number",
                    group.extension, group.name
                )));
            }
        }
    }
    for meeting in storage.list_meetings(tenant).await.map_err(internal)? {
        if matches!(owner, Owner::Meeting(Some(id)) if *id == meeting.id) {
            continue;
        }
        if has(&meeting.room_number) {
            return Ok(Some(format!(
                "{} is the meeting room {:?}",
                meeting.room_number, meeting.name
            )));
        }
    }
    Ok(None)
}

/// [`taken_at`] as a 409.
pub(crate) async fn ensure_free_at(
    storage: &fcp_core::DynStorage,
    tenant: &TenantId,
    numbers: &[String],
    owner: Owner<'_>,
    location: Option<&fcp_core::LocationId>,
) -> Result<(), ApiError> {
    match taken_at(storage, tenant, numbers, owner, location).await? {
        Some(why) => Err(ApiError::Conflict(format!("{why} already"))),
        None => Ok(()),
    }
}

/// [`taken`] as a 409.
pub(crate) async fn ensure_free(
    storage: &fcp_core::DynStorage,
    tenant: &TenantId,
    numbers: &[String],
    owner: Owner<'_>,
) -> Result<(), ApiError> {
    match taken(storage, tenant, numbers, owner).await? {
        Some(why) => Err(ApiError::Conflict(format!("{why} already"))),
        None => Ok(()),
    }
}
