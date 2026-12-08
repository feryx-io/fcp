//! The hunt and pickup groups this node runs
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9c): every tenant's from the
//! `hunt_groups` and `pickup_groups` tables, beside what its settings still
//! hold of `[pbx.hunt_groups]` and `[pbx.pickup_groups]` — the file's until
//! they moved to the tables at its first start, none after (what the file
//! still declares is drift). A stored group wins over a file one of the same
//! tenant and number, or tenant and name. Read again every
//! `[pbx] groups_sync_secs`, and at once when the settings change.

use fcp_core::{DynStorage, TenantId};
use fcp_pbx::config::{HuntGroupConfig, PickupGroupConfig};
use fcp_pbx::{Groups, PbxConfig, PbxHandler};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

/// The groups to run: `file`'s, with every tenant's stored ones over them.
pub async fn load(
    storage: &Arc<DynStorage>,
    file: &PbxConfig,
    default_tenant: TenantId,
) -> anyhow::Result<Groups> {
    let mut groups = Groups::from_file(file, default_tenant);
    let Some(store) = storage.pbx_group_store() else {
        return Ok(groups);
    };
    let mut tenants: Vec<TenantId> = fcp_core::storage::TenantStore::list_tenants(storage.as_ref())
        .await?
        .into_iter()
        .map(|t| t.id)
        .collect();
    if !tenants.contains(&default_tenant) {
        tenants.push(default_tenant);
    }
    for tenant in tenants {
        for record in store.list_hunt_groups(&tenant).await? {
            groups
                .hunt
                .retain(|(t, ext, _)| !(*t == tenant && *ext == record.extension));
            if record.enabled {
                groups.hunt.push((
                    tenant,
                    record.extension.clone(),
                    HuntGroupConfig::from_record(&record),
                ));
            }
        }
        for record in store.list_pickup_groups(&tenant).await? {
            groups
                .pickup
                .retain(|(t, name, _)| !(*t == tenant && name.eq_ignore_ascii_case(&record.name)));
            groups.pickup.push((
                tenant,
                record.name.clone(),
                PickupGroupConfig::from_record(&record),
            ));
        }
    }
    Ok(groups)
}

/// Keep `pbx` running the groups as they are.
pub fn spawn(
    pbx: Arc<PbxHandler>,
    storage: Arc<DynStorage>,
    mut settings: fcp_settings::client::Settings<PbxConfig>,
    default_tenant: TenantId,
) {
    tokio::spawn(async move {
        loop {
            let file = settings.get();
            match load(&storage, &file, default_tenant).await {
                Ok(groups) => pbx.set_groups(groups),
                Err(e) => warn!(error = %e, "Hunt and pickup groups not brought up to date"),
            }
            let every = Duration::from_secs(file.groups_sync_secs.max(1));
            tokio::select! {
                _ = tokio::time::sleep(every) => {}
                _ = settings.changed() => {}
            }
        }
    });
}
