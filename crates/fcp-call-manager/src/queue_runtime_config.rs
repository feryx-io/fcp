use anyhow::{bail, Context, Result};
use fcp_core::storage::{QueueConfigStore, TenantStore};
use fcp_core::{DynStorage, TenantId};
use fcp_queue::queue_manager::TenantQueueDefinition;
use fcp_queue::{QueueConfig, QueueKey, QueueSystemConfig};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn validate_extension_uniqueness(
    definitions: impl Iterator<Item = TenantQueueDefinition>,
) -> Result<Vec<TenantQueueDefinition>> {
    let mut seen = HashSet::new();
    let mut collected = Vec::new();
    for definition in definitions {
        let extension_key = (definition.tenant_id, definition.config.extension.clone());
        if !seen.insert(extension_key) {
            bail!(
                "duplicate queue extension '{}' configured inside tenant '{}'",
                definition.config.extension,
                definition.tenant_id
            );
        }
        collected.push(definition);
    }
    Ok(collected)
}

/// Build the effective queue runtime configuration by merging file-backed queue
/// config with database-backed queue-config records from every tenant.
///
/// A queue is its name within its tenant (`fcp_queue::QueueKey`), so two
/// tenants may each have a `sales` (docs/TENANT_SCOPE.md §4b). A database
/// record in the default tenant replaces the TOML queue of the same name.
/// The configuration returned keeps the TOML's queues; the definitions are
/// every tenant's.
pub async fn build_effective_queue_runtime(
    base_config: &QueueSystemConfig,
    storage: &Arc<DynStorage>,
    default_tenant_id: TenantId,
) -> Result<(QueueSystemConfig, Vec<TenantQueueDefinition>)> {
    let mut definitions_by_key = file_definitions(base_config, default_tenant_id);

    // Collect tenant IDs: at minimum the default, plus every tenant in the
    // store. Using a HashSet avoids loading the default tenant twice if it
    // also appears in the store.
    let mut tenant_ids = HashSet::from([default_tenant_id]);
    for tenant in storage
        .list_tenants()
        .await
        .context("failed to list tenants for queue runtime configuration")?
    {
        tenant_ids.insert(tenant.id);
    }

    // Load DB-backed queue configs for every tenant.
    for tenant_id in tenant_ids {
        let records = storage
            .list_queue_configs(&tenant_id)
            .await
            .with_context(|| format!("failed to list queue configs for tenant '{}'", tenant_id))?;

        for record in records {
            let definition = TenantQueueDefinition {
                name: record.name.clone(),
                tenant_id: record.tenant_id,
                config: QueueConfig::from_record(&record),
            };
            definitions_by_key.insert(definition.key(), definition);
        }
    }

    let definitions = validate_extension_uniqueness(definitions_by_key.into_values())?;
    Ok((base_config.clone(), definitions))
}

/// The file's queues (always the default tenant's), keyed.
fn file_definitions(
    base_config: &QueueSystemConfig,
    default_tenant_id: TenantId,
) -> HashMap<QueueKey, TenantQueueDefinition> {
    let mut definitions_by_key = HashMap::new();
    for (name, config) in &base_config.queues {
        let definition = TenantQueueDefinition {
            name: name.clone(),
            tenant_id: default_tenant_id,
            config: config.clone(),
        };
        definitions_by_key.insert(definition.key(), definition);
    }
    definitions_by_key
}

/// The file's queues alone: what a node runs while its database cannot be
/// read at start, until the next sync takes the database's
/// (`docs/CONFIGURATION_IN_DATABASE.md` C9d2, the lazy store).
pub fn file_queue_runtime(
    base_config: &QueueSystemConfig,
    default_tenant_id: TenantId,
) -> Result<(QueueSystemConfig, Vec<TenantQueueDefinition>)> {
    let definitions = validate_extension_uniqueness(
        file_definitions(base_config, default_tenant_id).into_values(),
    )?;
    Ok((base_config.clone(), definitions))
}

/// The queue settings `settings` has (the store's, live), with the queues
/// to run beside the database's. A node taking its settings from the admin
/// has them in `settings`: its file's until they moved to `queue_configs`
/// at its first start, none after — what the file still declares is drift
/// (`docs/CONFIGURATION_IN_DATABASE.md` C9b). A node on its file alone
/// (`from_file`) reads its file's queues again, so a reload takes an edit;
/// a file that no longer reads leaves the queues as they were.
pub fn with_file_queues(
    settings: &QueueSystemConfig,
    config_path: Option<&std::path::Path>,
    from_file: bool,
) -> QueueSystemConfig {
    let mut queue = settings.clone();
    if !from_file {
        return queue;
    }
    match crate::config::read_file(config_path) {
        Ok((_, Some(text))) => {
            match fcp_core::config::parse_toml::<crate::config::CallManagerConfig>(&text) {
                Ok(file) => queue.queues = file.queue.queues,
                Err(e) => tracing::warn!(error = %e, "The file's queues not read again"),
            }
        }
        Ok((_, None)) => queue.queues.clear(),
        Err(e) => tracing::warn!(error = %e, "The file's queues not read again"),
    }
    queue
}

/// Bring the running queues up to date with the database: a queue made,
/// changed or removed on the admin API is answered, changed or drained
/// here, and each new one starts distributing. Run at an interval and on
/// SIGHUP (`docs/DEEP_TESTING.md` D8: a queue made on the API was never
/// answered until the node was signalled). The names of new queues.
pub async fn sync_from_store(
    queue_manager: &fcp_queue::QueueManager,
    queue_handler: Option<&crate::queue_handler::QueueCallHandler>,
    base_config: &QueueSystemConfig,
    storage: &Arc<DynStorage>,
    default_tenant_id: TenantId,
) -> Result<Vec<QueueKey>> {
    let (effective, definitions) =
        build_effective_queue_runtime(base_config, storage, default_tenant_id).await?;
    let new_queues = queue_manager.sync_queue_definitions(definitions, effective)?;
    if let Some(handler) = queue_handler {
        for name in &new_queues {
            tracing::info!(queue = %name, "Spawning distribution loop for new queue");
            handler.spawn_distribution_loop_for(name.clone());
        }
    }
    Ok(new_queues)
}
