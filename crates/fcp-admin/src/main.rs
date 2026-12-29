//! FCP Admin - Management and Administration API
//!
//! This binary provides the Admin API for FCP, focused on management and
//! administration operations. It's designed to run internally (behind an API gateway)
//! and handles CRUD operations for:
//!
//! - Tenant management
//! - User administration
//! - Device provisioning
//! - Extension configuration
//! - Phone number management
//! - System monitoring

use anyhow::{Context, Result};
use clap::Parser;
use fcp_events::{EventBus, InMemoryEventBus};
use fcp_sip::exports::{
    DialogManager, SubscriptionManager, TransactionManager, TransportContext, TransportDispatcher,
};
use fcp_sip::handler::SipMessageHandler;
use fcp_sip::{B2buaConfig, CallManager};
use std::sync::Arc;
use tokio::signal;
use tracing::{info, warn};

/// No-op transport dispatcher for admin API.
///
/// The admin API doesn't do real SIP transport — it only needs the handler
/// for API operations (e.g. hangup calls via BYE). The handler requires a
/// `TransactionManager`, which requires a dispatcher.
struct NoopDispatcher;

#[async_trait::async_trait]
impl TransportDispatcher for NoopDispatcher {
    async fn dispatch(
        &self,
        _ctx: &TransportContext,
        _payload: bytes::Bytes,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

mod api_docs;
mod call_supervision;
mod cli;
mod cluster_api;
mod config;
mod firmware_s3;
mod logs;
mod route_preview;
mod services;
mod sign_in_security;
mod site_files;
mod site_link;
mod snmp_agent;
mod storage;
mod subject_requests;

use cli::Cli;
use config::load_config;

/// Initialize tracing/logging for fcp-admin.
fn init_tracing(config: &config::AdminConfig) -> Result<()> {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    fcp_cluster::logging::init(&config.logging.level, &config.logging.format, true)
}

/// API tokens' request counts in the cluster's Redis
/// (`fcp_api_core::rate_limit`), so every admin node counts together.
struct RedisRateCounter(fcp_storage_redis::RedisStorage);

#[async_trait::async_trait]
impl fcp_api_core::rate_limit::RateCounter for RedisRateCounter {
    async fn hit(&self, key: &str, window: u64) -> anyhow::Result<u64> {
        self.0
            .count_in_window(
                &format!("ratelimit:{key}:{window}"),
                fcp_api_core::rate_limit::WINDOW * 2,
            )
            .await
    }
}

/// `/v1/trunks` reading the views the nodes publish to the cluster.
struct ClusterTrunkReports(fcp_cluster::TrunkRegistry);

#[async_trait::async_trait]
impl fcp_api_core::TrunkNodeReports for ClusterTrunkReports {
    async fn reports(&self) -> Vec<fcp_core::trunk_report::TrunkNodeReport> {
        match self.0.reports().await {
            Ok(reports) => reports,
            Err(e) => {
                warn!(error = %e, "Could not read what the nodes see of their trunks");
                Vec::new()
            }
        }
    }
}

/// `--export-settings`, `--import-settings` and `--reset-setting`, run
/// against the database while the admin is down
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.7, §2.8).
async fn settings_command(cli: &Cli, config: &config::AdminConfig) -> Result<()> {
    use fcp_api_core::v1::settings_import as settings;
    let storage = storage::initialize_storage(&config.storage)
        .await
        .context("Failed to initialize storage backend")?;
    let store = storage.postgres.as_ref();
    let fail =
        |e: fcp_api_core::error::ApiError| -> anyhow::Error { anyhow::anyhow!("{}", e.message()) };
    if let Some(target) = &cli.export_settings {
        let out = settings::export_settings(store, cli.include_secrets)
            .await
            .map_err(fail)?;
        match target {
            Some(path) => {
                write_private(path, &out.toml)?;
                eprintln!(
                    "settings written to {}{}",
                    path.display(),
                    if out.omitted.is_empty() {
                        String::new()
                    } else {
                        format!("; {} secrets left out", out.omitted.len())
                    }
                );
            }
            None => print!("{}", out.toml),
        }
        return Ok(());
    }
    if let Some(path) = &cli.import_settings {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let outcome = settings::run_import(
            store,
            settings::ImportSource::Document {
                text: &text,
                kind: cli.service.as_deref(),
                node: cli.node.as_deref(),
            },
            &settings::ImportOptions {
                dry_run: cli.dry_run,
                confirm_lifelines: cli.confirm_lifelines,
                strict: true,
                actor: "fcp-admin --import-settings".into(),
                request_id: None,
            },
        )
        .await
        .map_err(fail)?;
        println!("{}", serde_json::to_string_pretty(&outcome.view)?);
        return Ok(());
    }
    if let Some(key) = &cli.reset_setting {
        let change = settings::reset_setting(
            store,
            key,
            cli.service.as_deref(),
            cli.node.as_deref(),
            "fcp-admin --reset-setting",
        )
        .await
        .map_err(fail)?;
        println!(
            "removed {} as change {}",
            change
                .entries
                .iter()
                .map(|e| e.address.label())
                .collect::<Vec<_>>()
                .join(", "),
            change.id
        );
    }
    Ok(())
}

/// A file only its owner reads: an export may hold secrets.
fn write_private(path: &std::path::Path, text: &str) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // Parse command-line arguments
    let cli = Cli::parse();
    if !cli.secret_to_file.is_empty() {
        for spec in &cli.secret_to_file {
            write_secret_file(spec)?;
        }
        return Ok(());
    }

    // Load configuration
    let mut config =
        fcp_core::config::check_stage(load_config(cli.config.as_deref()), cli.check_config)?;
    // Secrets from the environment win over the file
    // (`docs/SHIP_AND_OPERATE.md` phase 2).
    if let Some(v) = &cli.database_url {
        config.storage.database_url = v.clone();
    }
    if let Some(v) = &cli.events_auth_token {
        config.events.auth_token = Some(v.clone());
    }
    if let Some(v) = &cli.events_server_url {
        config.events.server_url = Some(v.clone());
    }
    if let Some(v) = &cli.call_manager_auth_token {
        config.call_manager.auth_token = Some(v.clone());
    }
    if let Some(v) = &cli.conference_auth_token {
        config.conference.auth_token = Some(v.clone());
    }
    if let Some(v) = &cli.conference_join_secret {
        config.conference.join_secret = Some(v.clone());
    }
    if let (Some(v), Some(b)) = (&cli.backup_token, config.backup.as_mut()) {
        b.token = Some(v.clone());
    }
    if let (Some(v), Some(tts)) = (&cli.tts_auth_token, config.tts.as_mut()) {
        tts.auth_token = Some(v.clone());
    }
    if let Some(v) = &cli.settings_node_token {
        config.settings.node_token = Some(v.clone());
    }

    // Apply CLI overrides
    if let Some(log_level) = cli.log_level.clone() {
        config.logging.level = log_level;
    }
    if let Some(log_format) = cli.log_format.clone() {
        config.logging.format = log_format;
    }
    if let Some(bind_addr) = cli.bind_addr.clone() {
        config.api.bind_address = bind_addr.parse().context("Invalid bind address format")?;
    }
    if let Some(key) = cli.session_signing_key.clone() {
        config.api.session.signing_key = Some(key);
    }
    if let Some(auth_token) = cli.auth_token.clone() {
        config.api.auth_token = Some(auth_token);
    }
    if cli.provisioning_no_https {
        config.api.provisioning_require_https = false;
    }

    fcp_core::config::check_stage(config::validate_config(&config), cli.check_config)?;

    // The admin's own settings (`docs/CONFIGURATION_IN_DATABASE.md` C8b):
    // its file, the seed it imports at its first start, its pins.
    let config_path = cli.config.clone().or_else(|| {
        let p = std::path::PathBuf::from("fcp-admin.toml");
        p.exists().then_some(p)
    });
    let file_text = match &config_path {
        Some(p) => {
            Some(std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?)
        }
        None => None,
    };
    let settings_mode = admin_settings_mode(&config);
    let node_file = fcp_core::config::check_stage(
        admin_node_file(file_text.as_deref(), config_path.as_deref(), &config),
        cli.check_config,
    )?;
    let pins = admin_pins(&cli, &config, file_text.as_deref(), settings_mode);
    if cli.check_config && node_file.import_text.is_some() {
        fcp_core::config::check_stage(
            check_seeded(&node_file, &pins).context("[settings] import_file with the file"),
            true,
        )?;
    }

    // Initialize tracing/logging
    if cli.check_config {
        println!(
            "{}",
            fcp_core::config::masked_toml(&config).map_err(anyhow::Error::msg)?
        );
        return Ok(());
    }
    if let Some(file) = &cli.recover {
        let identity = std::fs::read_to_string(file)
            .with_context(|| format!("reading the recovery identity {}", file.display()))?;
        return match fcp_storage_postgres::PostgresStorage::recover_key_ring(
            &config.storage.database_url,
            &identity,
        )
        .await
        {
            Ok(report) => {
                println!(
                    "recovered {} keys; {} already under this KEK; unreadable: {:?}",
                    report.rewrapped, report.already_current, report.unreadable
                );
                if report.unreadable.is_empty() {
                    Ok(())
                } else {
                    std::process::exit(1)
                }
            }
            Err(e) => {
                eprintln!("the key ring could not be recovered: {e:#}");
                std::process::exit(1);
            }
        };
    }
    if cli.check_kek {
        return match fcp_storage_postgres::PostgresStorage::check_key_ring(
            &config.storage.database_url,
        )
        .await
        {
            Ok(answer) => {
                println!("{answer}");
                Ok(())
            }
            Err(e) => {
                eprintln!("the key ring cannot be opened: {e:#}");
                std::process::exit(1);
            }
        };
    }
    if cli.export_settings.is_some() || cli.import_settings.is_some() || cli.reset_setting.is_some()
    {
        return settings_command(&cli, &config).await;
    }
    init_tracing(&config).context("Failed to initialize tracing")?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        service = "fcp-admin",
        "Starting FCP Admin API"
    );

    // Initialize storage backend
    let storage_result = storage::initialize_storage(&config.storage)
        .await
        .context("Failed to initialize storage backend")?;
    let storage = storage_result.dyn_storage;
    let flow_store = storage_result.flow_store;
    let postgres = storage_result.postgres;

    info!("Storage backend initialized successfully");

    // Shared keys' other names folded into theirs (§2.10, C8b): a
    // disagreement is a conflict to settle at System › Configuration.
    if let Some(store) = storage.settings_store() {
        match fcp_api_core::v1::settings_import::fold_shared_keys(
            store.as_ref(),
            "fcp-admin (shared keys)",
        )
        .await
        {
            Ok(Some(view)) => info!(
                folded = view.skipped.len(),
                conflicts = view.conflicts.len(),
                "Settings: shared keys' other names folded into theirs"
            ),
            Ok(None) => {}
            Err(e) => {
                warn!(error = %e, "Settings: shared keys could not be folded; the next start tries again")
            }
        }
    }

    // This admin's own settings from its store (C8b), as every node's from
    // it: its file imported at its first start, the store's values then,
    // the lifelines and restart keys held to its next start.
    let snmp_state_dir;
    let settings = {
        let options = fcp_settings::client::Options {
            kind: "admin",
            node: config.service.node_id.clone(),
            section: config.settings.as_node_section(),
            config_path: config_path.clone(),
            file: node_file,
            pins,
        };
        // The engine's boots are kept beside the last-known-good file
        // (docs/SNMP.md §2.5).
        snmp_state_dir = fcp_settings::client::cache_path(&options)
            .parent()
            .map(std::path::Path::to_path_buf)
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (mode, source): (_, Arc<dyn fcp_settings::client::Source>) =
            match (settings_mode, storage.settings_store()) {
                (mode, Some(store)) => (
                    mode,
                    Arc::new(fcp_api_core::v1::settings_delivery::StoreSource {
                        store: Arc::clone(store),
                        snmp: storage.snmp_store().cloned(),
                    }),
                ),
                (fcp_settings::client::Mode::Delivered, None) => {
                    warn!("Settings: this storage keeps no settings; running on the file alone");
                    (
                        fcp_settings::client::Mode::FileOnly,
                        Arc::new(fcp_settings::client::NoSource),
                    )
                }
                (mode, None) => (mode, Arc::new(fcp_settings::client::NoSource)),
            };
        if mode == fcp_settings::client::Mode::FileOnly {
            info!("Settings: no [settings] node_token; this admin runs on its file alone");
        }
        fcp_settings::client::SettingsClient::start_from(
            options,
            config::validate_config,
            mode,
            source,
        )
        .await?
    };
    let config = {
        let mut c = (*settings.current()).clone();
        overlay(&cli, &mut c);
        c
    };
    // The settings as they are now, with the command line's laid on: what
    // the sweeps and what is made again read (`docs/LIVE_SETTINGS.md` L4).
    let current = settings.section({
        let cli = cli.clone();
        move |c: &config::AdminConfig| {
            let mut c = c.clone();
            overlay(&cli, &mut c);
            c
        }
    });
    // The replica's lag threshold, taken when it changes.
    {
        let postgres = Arc::clone(&postgres);
        let mut lag = settings.section(|c: &config::AdminConfig| c.storage.max_replica_lag_secs);
        tokio::spawn(async move {
            while lag.changed().await.is_ok() {
                postgres.set_max_replica_lag(std::time::Duration::from_secs(*lag.get()));
            }
        });
    }

    // The record table's upkeep: the coming months' partitions and the
    // hourly usage rollups (docs/CDR_PIPELINE.md §8-9).
    fcp_cdr::spawn_maintenance(
        Arc::clone(&storage) as Arc<dyn fcp_core::storage::CdrStore>,
        fcp_cdr::MaintenanceConfig::default(),
    );

    // Sign-in sessions that ended a month ago are deleted, once an hour
    // (docs/IDENTITY_AND_DEVICES.md phase 1).
    if let Some(sessions) = storage.login_session_store().cloned() {
        tokio::spawn(async move {
            let keep = std::time::Duration::from_secs(30 * 86_400);
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                interval.tick().await;
                match sessions.sweep_ended_sessions(keep).await {
                    Ok(0) => {}
                    Ok(n) => info!(sessions = n, "Ended sign-in sessions deleted"),
                    Err(e) => warn!(error = %e, "Sign-in session sweep failed"),
                }
            }
        });
    }

    // Retention sweep: apply every tenant's compliance policy once an hour,
    // then the platform's upkeep (docs/COMPLIANCE_FOLLOWUPS.md §4).
    // Tenants without a policy (or with no retention windows) are skipped.
    // What the cloud asks of sites and their answers
    // (docs/HYBRID_CONTROL_PLANE.md §3.3): files fetched through a site's
    // link, and files the site is asked to remove.
    let site_requests = Arc::new(site_files::SiteRequests::new(Arc::clone(&storage)));
    {
        let sweep_storage = Arc::clone(&storage);
        let actor = format!("fcp-admin:{}", config.service.node_id);
        let site_requests = Arc::clone(&site_requests);
        let current = current.clone();
        tokio::spawn(async move {
            use fcp_core::TenantStore;
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                interval.tick().await;
                // `[retention]` as it is at each pass (L4).
                let config = current.get();
                let tenant_trace_days = config.retention.tenant_trace_days;
                let upkeep = upkeep_of(&config, &site_requests);
                let Some(store) = sweep_storage.compliance_store().cloned() else {
                    continue;
                };
                // One admin replica sweeps at a time.
                let lock = {
                    use fcp_core::storage::CdrStore;
                    match sweep_storage.try_maintenance_lock("fcp:retention").await {
                        Ok(Some(lock)) => lock,
                        Ok(None) => continue,
                        Err(e) => {
                            warn!(error = %e, "Retention sweep: could not take the lock");
                            continue;
                        }
                    }
                };
                let tenants = match sweep_storage.list_tenants().await {
                    Ok(t) => t,
                    Err(e) => {
                        warn!(error = %e, "Retention sweep: failed to list tenants");
                        lock.release().await;
                        continue;
                    }
                };
                // The oldest start time every tenant lets go of: whole months
                // before it can be dropped once their rows are deleted.
                let now = std::time::SystemTime::now();
                let mut partition_cutoff = (!tenants.is_empty()).then_some(now);
                for tenant in tenants {
                    let policy = match store.get_compliance_policy(&tenant.id).await {
                        Ok(p) => p
                            .unwrap_or_else(|| {
                                fcp_core::compliance::CompliancePolicy::defaults(tenant.id)
                            })
                            .with_trace_default(tenant_trace_days),
                        Err(e) => {
                            warn!(tenant_id = %tenant.id, error = %e, "Retention sweep: failed to load policy");
                            continue;
                        }
                    };
                    let policy = match policy {
                        p if p.has_retention() => p,
                        _ => {
                            partition_cutoff = None;
                            continue;
                        }
                    };
                    // A tenant whose policy requires the CDR archive lets
                    // go only of what the archive has confirmed.
                    let cdr_cutoff = match fcp_core::compliance::cdr_retention_cutoff(
                        &*sweep_storage,
                        &policy,
                        now,
                    )
                    .await
                    {
                        Ok((cutoff, _)) => cutoff,
                        Err(e) => {
                            warn!(tenant_id = %tenant.id, error = %e, "Retention sweep: no CDR archive frontier");
                            None
                        }
                    };
                    partition_cutoff = match (partition_cutoff, cdr_cutoff) {
                        (Some(c), Some(t)) => Some(c.min(t)),
                        _ => None,
                    };
                    let report =
                        fcp_core::compliance::run_retention(&sweep_storage, &policy, &actor).await;
                    if report.total_deleted() > 0 || !report.errors.is_empty() {
                        info!(
                            tenant_id = %tenant.id,
                            deleted = report.total_deleted(),
                            errors = ?report.errors,
                            "Retention sweep completed"
                        );
                    }
                    if let Err(e) = store.record_retention_run(&report).await {
                        warn!(tenant_id = %tenant.id, error = %e, "Retention sweep: failed to record run");
                    }
                }
                let upkept =
                    fcp_core::compliance::run_upkeep(&sweep_storage, &upkeep, &actor).await;
                if upkept != fcp_core::compliance::UpkeepReport::default() {
                    info!(report = ?upkept, "Platform upkeep completed");
                }
                if let Some(cutoff) = partition_cutoff {
                    use fcp_core::storage::CdrStore;
                    match sweep_storage.drop_cdr_partitions_before(cutoff).await {
                        Ok(dropped) if !dropped.is_empty() => {
                            info!(partitions = ?dropped, "Retention sweep: dropped CDR partitions")
                        }
                        Ok(_) => {}
                        Err(e) => {
                            warn!(error = %e, "Retention sweep: could not drop CDR partitions")
                        }
                    }
                }
                lock.release().await;
            }
        });
    }

    // Build lightweight SIP components (no real transport).
    // The admin API only needs the component graph for REST API operations
    // (e.g. hangup calls via BYE), not actual SIP traffic.
    let local_bus = Arc::new(InMemoryEventBus::new());
    let event_bus: Arc<dyn EventBus> = local_bus.clone();

    let dispatcher = Arc::new(NoopDispatcher);
    let transaction_manager = Arc::new(TransactionManager::new(
        dispatcher as Arc<dyn TransportDispatcher>,
    ));
    let dialog_manager = Arc::new(DialogManager::new());
    let subscription_manager = Arc::new(SubscriptionManager::new());
    let call_manager = Arc::new(CallManager::with_storage_and_events(
        storage.clone(),
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
    ));

    let local_uri = fcp_sip::exports::SipUri::parse("sip:admin@127.0.0.1").unwrap();
    let handler = Arc::new(
        SipMessageHandler::new(
            transaction_manager,
            dialog_manager.clone(),
            local_uri,
            None,                    // media_profile
            "127.0.0.1".to_string(), // local_addr
            10000,                   // rtp_port
            None,                    // registrar
            None,                    // routing_service
            call_manager.clone(),
            None, // uac (no outbound SIP needed)
            Some(storage.clone()),
            None, // media_manager
            None, // media_config
            None, // flow_handler
            B2buaConfig::default(),
            None,          // outbound_route_provider
            None,          // pbx_handler
            None,          // conference_handler
            None,          // queue_handler
            None,          // presence_handler
            None,          // cluster_parking
            String::new(), // node_id
        )?
        .with_default_tenant_id(config.service.default_tenant_id),
    );

    let api_config = api_config_of(&config);
    // The realm digest hashes are computed in, the registrars' (`[sip]
    // realm`, else the call managers' from the settings store);
    // on a change, the stored hashes made again in it. A site's users carry
    // the cloud's hashes, so a site's admin leaves them be.
    let (realm, realm_source) = fcp_api_core::sip_realm::resolve(
        config.sip.realm.as_deref(),
        storage.settings_store().map(|s| s.as_ref()),
    )
    .await;
    info!(realm = %realm, source = ?realm_source, "SIP realm");
    if let (None, Some(settings)) = (&config.api.managed_by, storage.settings_store()) {
        if let Err(e) = fcp_api_core::sip_realm::adopt(&storage, settings.as_ref(), &realm).await {
            warn!(error = %e, "The stored digest hashes could not be brought into the realm");
        }
    }
    let default_tenant_id = config.service.default_tenant_id;

    info!(node_id = %config.service.node_id, "SIP components initialized (lightweight, no transport)");

    // Clone event_bus for event forwarding, subscribing, and presence listener
    let event_bus_for_forward = Arc::clone(&event_bus);
    let event_bus_for_subscribe: Arc<dyn EventBus> = Arc::clone(&event_bus);
    let event_bus_for_presence: Arc<dyn EventBus> = Arc::clone(&event_bus);

    // Derive events server base URL from ingest URL (strip /ingest suffix)
    let events_server_url = events_base(&config);

    // Create read-only PresenceManager so the admin UI can display presence data.
    // Keep event publishing disabled here: the admin only mirrors presence from
    // cluster events and must not emit those updates back onto its local bus.
    let presence_manager = {
        let presence_config = fcp_presence::PresenceConfig {
            enabled: true,
            ..Default::default()
        };
        // `set_pubsub` takes `&mut self`, but is only called under the `redis` feature.
        #[cfg_attr(not(feature = "redis"), allow(unused_mut))]
        let mut pm = fcp_presence::PresenceManager::new(presence_config, None);

        // Wire up Redis Pub/Sub for cross-node presence sync
        #[cfg(feature = "redis")]
        if let Some(ref redis_url) = config.cluster.redis_url {
            match fcp_presence::redis_pubsub::RedisPresencePubSub::new(
                redis_url,
                Some(config.service.node_id.clone()),
            ) {
                Ok(pubsub) => {
                    info!(
                        node_id = %pubsub.node_id(),
                        "Admin presence Redis Pub/Sub initialized"
                    );
                    pm.set_pubsub(std::sync::Arc::new(pubsub));
                    match pm.run_pubsub_listener().await {
                        Ok(_handle) => info!("Admin presence Redis Pub/Sub listener started"),
                        Err(e) => {
                            warn!(error = %e, "Failed to start admin presence Pub/Sub listener")
                        }
                    }
                }
                Err(e) => warn!(error = %e, "Failed to initialize admin presence Redis Pub/Sub"),
            }
        }

        pm
    };

    // Keep the admin's per-address presence as the call managers tell
    // their phones, from the events the events server sends.
    {
        let pm_clone = presence_manager.clone();
        tokio::spawn(async move {
            run_presence_listener(event_bus_for_presence, pm_clone).await;
        });
        info!("Admin presence event listener started");
    }

    // Spawn trunk health probe background task
    let trunk_health_map = fcp_api_core::trunk_health::new_health_map();
    {
        let storage_for_health = Arc::clone(&storage);
        let health_map_clone = Arc::clone(&trunk_health_map);
        let tenant_id = default_tenant_id;
        tokio::spawn(fcp_api_core::trunk_health::run_trunk_health_probes(
            storage_for_health,
            health_map_clone,
            tenant_id,
        ));
        info!("Trunk health probe task started");
    }

    // The validator behind POST …/e911/validate (`docs/E911_BLOCK_2.md` §7).
    let e911_validator = build_e911_validator(&config.e911.validator, &storage).await?;

    // The link: what sites enroll to and heartbeat at
    // (docs/HYBRID_CONTROL_PLANE.md phase 1), when configured.
    // Firmware images: in a bucket ([api.firmware.s3]) or a directory
    // ([api.firmware] directory); the link serves them to sites too.
    let (firmware_files, capture_bucket) = file_stores(&config)?;
    if let Some(files) = &firmware_files {
        info!(
            location = %fcp_api_core::firmware_files::FirmwareFiles::location(files.as_ref()),
            "Firmware images"
        );
    }
    // The events server's `/ingest`, as `[events]` says now: a site's
    // events and the records the cloud writes for it are announced through
    // it, under the site's name, and so are people's presence and the
    // services' ups and downs; without one they are logged and dropped.
    let ingest = site_files::LiveIngest::default();
    ingest.set(ingest_of(&config));
    // The cloud's processor for the sites' records: rated with the cloud's
    // plans, charged to the tenant, announced as cdr.written.
    let link_processor = {
        let cache = std::time::Duration::from_secs(60);
        let billing = fcp_billing::BillingEngine::new(Arc::clone(&storage)).with_plan_cache(cache);
        Arc::new(
            fcp_cdr::Processor::new(
                Arc::clone(&storage) as Arc<dyn fcp_core::storage::CdrStore>,
                Some(Arc::new(billing)),
            )
            .with_enricher(Arc::new(fcp_cdr::DirectionEnricher::new(
                Arc::clone(&storage) as Arc<dyn fcp_core::storage::PhoneNumberStore>,
                cache,
            )))
            .with_events(Arc::new(ingest.clone()) as Arc<dyn fcp_events::EventPublisher>),
        )
    };
    let cluster_storage = storage.clone();
    let webhook_dispatcher = make_webhooks(&config, &storage);

    // Each person's presence (docs/PRESENCE.md), from the events the
    // events server sends this admin's bus, announced on it and posted to
    // the events server once, for the call managers' phones and tenant
    // webhooks; the copy the events server sends back is let go
    // (`run_events_subscriber`).
    let presence_events: Arc<dyn fcp_events::EventPublisher> = Arc::new(
        fcp_events::LocalAndCluster::new(Arc::clone(&local_bus), Arc::new(ingest.clone())),
    );
    let people_presence =
        fcp_api_core::people_presence::PeoplePresence::new(Arc::clone(&storage), presence_events);
    people_presence.clone().run(Arc::clone(&event_bus));

    // Create API state
    let api_state = fcp_api_core::ApiState::new(
        Some(Arc::clone(&storage)),
        Some(Arc::clone(&flow_store)),
        dialog_manager,
        subscription_manager,
        call_manager,
        handler,
        None, // media_manager (admin doesn't need media)
        event_bus,
        None, // queue_manager (admin doesn't use queues)
        Some(presence_manager),
        realm,
        default_tenant_id,
    )
    .with_people_presence(people_presence)
    .with_tenant_trace_days(config.retention.tenant_trace_days)
    .with_events_server_url(events_server_url.clone())
    .with_events_server_auth_token(config.events.auth_token.clone())
    .with_events_node_id(config.service.node_id.clone())
    .with_conference_server_url(config.conference.server_url.clone())
    .with_conference_server_auth_token(config.conference.auth_token.clone())
    .with_conference_join_secret(config.conference.join_secret.clone())
    .with_conference_gateway_url(config.conference.gateway_url.clone())
    .with_trunk_health(trunk_health_map)
    .with_deployment_mode(config.api.deployment_mode)
    .with_managed_by(config.api.managed_by.clone())
    .with_site_files(Some(
        Arc::clone(&site_requests) as Arc<dyn fcp_api_core::site_files::SiteFiles>
    ))
    .with_e911_validator(e911_validator)
    .with_webhook_dispatcher(Some(Arc::clone(&webhook_dispatcher)));

    // The firmware store, the API's and the link's (docs/PROVISIONING.md §11).
    // What the API sends the events server, so its copy coming back on the
    // events server's stream is let go (`run_events_subscriber`).
    let sent_events = Arc::clone(&api_state.sent_events);
    let api_state = match &firmware_files {
        Some(files) => api_state.with_firmware_files(Arc::clone(files)),
        None => api_state,
    };
    // The captures' store: the bucket, else the directory; this state's
    // too, for the sweep, not only the router's.
    let api_state = match capture_bucket {
        Some(files) => api_state.with_capture_files(files, None),
        None => api_state,
    }
    .with_captures_config(&config.api.captures);

    // The realm follows `[sip] realm` as it changes, else the call
    // managers' as it changes in the settings store (`sip_realm::follow`).
    if let Some(settings_store) = storage.settings_store().cloned() {
        let sip = settings.section(|c: &config::AdminConfig| c.sip.realm.clone());
        fcp_api_core::sip_realm::follow(
            api_state.clone(),
            Arc::clone(&storage),
            settings_store,
            config.api.managed_by.is_none(),
            Box::new(move || (*sip.get()).clone()),
        );
    }

    // Set security policy from config
    let api_state = api_state.with_security_policy(fcp_api_core::SecurityPolicy {
        max_failed_attempts: config.security.max_failed_attempts,
        lockout_duration_secs: config.security.lockout_duration_secs,
        password_expiration_days: config.security.password_expiration_days,
    });

    // Set voicemail greetings directory (default: /tmp/fcp/voicemail/greetings)
    let api_state = if let Some(ref dir) = config.voicemail_greetings_dir {
        api_state.with_voicemail_greetings_dir(std::path::PathBuf::from(dir))
    } else {
        api_state
            .with_voicemail_greetings_dir(std::path::PathBuf::from("/tmp/fcp/voicemail/greetings"))
    };

    // Set profile pictures directory (default: /tmp/fcp/profile-pictures)
    let api_state = if let Some(ref dir) = config.profile_pictures_dir {
        api_state.with_profile_pictures_dir(std::path::PathBuf::from(dir))
    } else {
        api_state.with_profile_pictures_dir(std::path::PathBuf::from("/tmp/fcp/profile-pictures"))
    };

    // Set voicemail recordings directory (default: /tmp/fcp/voicemail/recordings)
    let api_state = if let Some(ref dir) = config.voicemail_recordings_dir {
        api_state.with_voicemail_recordings_dir(std::path::PathBuf::from(dir))
    } else {
        api_state.with_voicemail_recordings_dir(std::path::PathBuf::from(
            "/tmp/fcp/voicemail/recordings",
        ))
    };

    // Set audio prompts directory (default: /tmp/fcp/audio/prompts)
    let api_state = if let Some(ref dir) = config.prompts_dir {
        api_state.with_prompts_dir(std::path::PathBuf::from(dir))
    } else {
        api_state.with_prompts_dir(std::path::PathBuf::from("/tmp/fcp/audio/prompts"))
    };
    let api_state = match config.call_recordings_dir.as_deref() {
        Some(dir) => api_state.with_call_recordings_dir(std::path::PathBuf::from(dir)),
        None => api_state,
    };

    // The backup service's API (docs/SCHEDULED_BACKUPS.md B3a).
    let api_state = match &config.backup {
        Some(b) => api_state.with_backup_service(fcp_api_core::BackupService {
            url: b.url.trim_end_matches('/').to_string(),
            token: b.token.clone().unwrap_or_default(),
        }),
        None => api_state,
    };
    // Speech: prompts synthesized and recognition previewed through the
    // TTS server, or a local engine (`[tts]`).
    let (tts_service, stt_service) = make_speech(&config).await;
    let mut api_state = api_state;
    api_state.tts_service = tts_service.clone();
    api_state.stt_service = stt_service.clone();

    // Subject requests: exports run here, beside retention
    // (docs/COMPLIANCE_FOLLOWUPS.md §6.2).
    if let Some(storage) = api_state.storage.clone() {
        subject_requests::spawn(
            storage,
            current.clone(),
            api_state.clone(),
            Some(Arc::clone(&site_requests)),
        );
    }

    // Deleted users purged when their tenant's grace period ends
    // (docs/USERS.md §4), once an hour.
    fcp_api_core::offboarding::spawn_sweep(
        api_state.clone(),
        format!("fcp-admin:{}", config.service.node_id),
    );

    // Tenants' speech against their caps: 80 % and 100 % said once per cap
    // and month (docs/SPEECH_CAPS.md C2), every minute.
    fcp_api_core::v1::speech::spawn_cap_sweep(api_state.clone());

    // Each PSTN provider connection compared with what it should be, once
    // an hour (docs/CLOUD_PSTN_PROVIDERS.md §3.2), and numbers on order
    // followed every 30 seconds (§3.4): started below, on the state as
    // each change of the settings makes it (L4).

    // App devices nobody signs in as any more removed, once an hour
    // (docs/APP_SIGN_IN.md).
    fcp_api_core::v1::app_auth::spawn_device_sweep(api_state.clone());

    // Apps' captures removed when they expire, and their files, once an
    // hour (docs/CALL_DIAGNOSTICS.md §3).
    fcp_api_core::v1::device_captures::spawn_sweep(api_state.clone());
    // Each tenant's storage, counted hourly (docs/STORAGE_MONITORING.md T3).
    fcp_api_core::v1::storage::spawn_count(api_state.clone());

    // SAML providers' metadata fetched again from its URL once a day, so a
    // rotated certificate is followed (docs/SSO.md §8).
    fcp_api_core::v1::sso::spawn_metadata_refresh(api_state.clone(), &api_config.sso);

    // Initialize cluster reader (optional — only when Redis is configured)
    let mut trunk_reports: Option<std::sync::Arc<dyn fcp_api_core::TrunkNodeReports>> = None;
    let mut rate_counter: Option<std::sync::Arc<dyn fcp_api_core::rate_limit::RateCounter>> = None;
    let mut sign_in_redis: Option<fcp_storage_redis::RedisStorage> = None;
    let cluster_reader = if let Some(ref redis_url) = config.cluster.redis_url {
        match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: redis_url.clone(),
            key_prefix: config.cluster.key_prefix.clone(),
        })
        .await
        {
            Ok(redis_storage) => {
                // The same Redis carries what each node sees of its trunks
                // (`docs/TENANT_TRUNKS.md` §9); this server reads them, and
                // publishes none of its own — it routes no calls.
                trunk_reports = Some(std::sync::Arc::new(ClusterTrunkReports(
                    fcp_cluster::TrunkRegistry::new(redis_storage.clone(), "fcp-admin".to_string()),
                ))
                    as std::sync::Arc<dyn fcp_api_core::TrunkNodeReports>);
                // API tokens' request counts, shared by every admin node
                // on this Redis.
                rate_counter = Some(std::sync::Arc::new(RedisRateCounter(redis_storage.clone())));
                // Sign-in security reaches every node through it
                // (docs/SIGN_IN_SECURITY.md).
                sign_in_redis = Some(redis_storage.clone());
                let reader = fcp_cluster::ClusterReader::new(redis_storage, 15);
                info!(redis_url = %redis_url, "Cluster monitoring enabled via Redis");
                Some(std::sync::Arc::new(reader))
            }
            Err(e) => {
                warn!(error = %e, "Failed to connect to Redis for cluster monitoring — disabled");
                None
            }
        }
    } else {
        info!("Cluster monitoring disabled (no [cluster] redis_url configured)");
        None
    };

    // Say this process is there (`docs/SERVICES.md`).
    let beacon = config.cluster.redis_url.as_ref().map(|url| {
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "admin")
                .http(config.api.bind_address),
        )
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([
            (
                "prompts_dir",
                config.prompts_dir.clone().unwrap_or_default(),
            ),
            (
                "profile_pictures_dir",
                config.profile_pictures_dir.clone().unwrap_or_default(),
            ),
            (
                "voicemail_recordings_dir",
                config.voicemail_recordings_dir.clone().unwrap_or_default(),
            ),
            (
                "voicemail_greetings_dir",
                config.voicemail_greetings_dir.clone().unwrap_or_default(),
            ),
            (
                "call_recordings_dir",
                config.call_recordings_dir.clone().unwrap_or_default(),
            ),
            (
                "compliance.exports_dir",
                config.compliance.exports_dir.clone(),
            ),
        ])
        .check(fcp_cluster::Check::tenants(
            Arc::clone(&storage) as Arc<dyn fcp_core::storage::TenantStore>
        ))
        // What it runs on, and a restart asked of it (C8b).
        .settings(settings.beacon());
        if let Some(events) = &events_server_url {
            beacon = beacon.check(fcp_cluster::Check::health("events", events));
        }
        beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            key_prefix: config.cluster.key_prefix.clone(),
        })
    });

    // The record of every service, kept from the beacons
    // (`docs/SERVICES.md`): up and down said once, on this bus and to the
    // events server for webhooks.
    let services_registry = config.cluster.redis_url.as_ref().map(|url| {
        let events: Arc<dyn fcp_events::EventPublisher> = Arc::new(
            fcp_events::LocalAndCluster::new(Arc::clone(&local_bus), Arc::new(ingest.clone())),
        );
        let registry = Arc::new(
            services::ServiceRegistry::new(
                Arc::clone(&postgres) as Arc<dyn fcp_core::service_registry::ServiceInstanceStore>,
                events,
            )
            // The watchdog's traps (docs/SNMP.md §2.2), from this admin.
            .with_traps(settings.node_traps()),
        );
        Arc::clone(&registry).spawn_sweep(
            fcp_storage_redis::RedisConfig {
                url: url.clone(),
                key_prefix: config.cluster.key_prefix.clone(),
            },
            config.service.node_id.clone(),
            {
                let forget =
                    settings.section(|c: &config::AdminConfig| c.services.forget_after_days);
                Box::new(move || std::time::Duration::from_secs(*forget.get() * 86_400))
            },
            {
                let alarms = settings.section(|c: &config::AdminConfig| c.alarms.clone());
                Box::new(move || (*alarms.get()).clone())
            },
        );
        // Every disk against the storage levels (docs/STORAGE_MONITORING.md T1).
        Arc::clone(&registry).spawn_storage_watch();
        registry
    });
    // The cluster's tables on this admin's SNMP agent (docs/SNMP.md §2.7).
    snmp_agent::spawn(
        &settings,
        Arc::clone(&postgres) as Arc<dyn fcp_core::service_registry::ServiceInstanceStore>,
        Arc::clone(&postgres) as Arc<dyn fcp_core::snmp::SnmpStore>,
    );
    let api_state = match &services_registry {
        Some(registry) => api_state
            .with_metrics_source(Arc::clone(registry) as Arc<dyn fcp_api_core::MetricsSource>),
        None => api_state,
    };
    // What the call managers present, for the transport a phone app is
    // told when none is configured (docs/NAT_AND_TLS.md §3.2).
    let api_state = api_state.with_service_instances(
        Arc::clone(&postgres) as Arc<dyn fcp_core::service_registry::ServiceInstanceStore>
    );

    // Backups on /metrics (docs/SCHEDULED_BACKUPS.md B4).
    let api_state = match storage.backup_store() {
        Some(store) => {
            api_state.with_metrics_source(Arc::new(fcp_api_core::v1::backups::BackupMetrics {
                store: Arc::clone(store),
            }) as Arc<dyn fcp_api_core::MetricsSource>)
        }
        None => api_state,
    };

    // What every node sees of its trunks, once there is somewhere to read
    // it from.
    let api_state = match trunk_reports {
        Some(reports) => api_state.with_trunk_reports(reports),
        None => api_state,
    };
    let api_state = match rate_counter {
        Some(counter) => api_state.with_rate_counter(counter),
        None => api_state,
    };
    let api_state = match &sign_in_redis {
        Some(redis) => api_state.with_sign_in_hub(std::sync::Arc::new(sign_in_security::RedisHub(
            redis.clone(),
        ))),
        None => api_state,
    };
    // Settings delivered to nodes (docs/CONFIGURATION_IN_DATABASE.md §2.5):
    // the store's version told through the same Redis, at every save and
    // every few seconds, so a change made while this admin was away, by
    // another admin or from the command line reaches the nodes too.
    // This admin's SNMP engine (docs/SNMP.md §2.5): its id from the node
    // id, its boots counted up once per start — the one its own traps go
    // from when its settings are from the store (N3).
    let snmp_engine = settings.snmp_engine().unwrap_or_else(|| {
        let id = fcp_snmp::engine_id_text(&config.service.node_id);
        Arc::new(
            match fcp_snmp::LocalEngine::start(id.clone(), &snmp_state_dir) {
                Ok(engine) => engine,
                Err(e) => {
                    warn!(error = %e, "SNMP: the engine's boots cannot be kept; counting from 1");
                    fcp_snmp::LocalEngine::ephemeral(id)
                }
            },
        )
    });
    let api_state = api_state
        .with_snmp_engine(snmp_engine)
        .with_snmp_changed({
            let settings = settings.clone();
            Arc::new(move || settings.wake_snmp())
        })
        .with_settings_node_token(config.settings.node_token.clone())
        .with_settings_self_node(
            (settings.mode() == fcp_settings::client::Mode::Delivered)
                .then(|| config.service.node_id.clone()),
        );
    let api_state = match &sign_in_redis {
        Some(redis) => {
            let hub = std::sync::Arc::new(SettingsRedisHub(redis.clone()));
            spawn_settings_version(api_state.clone(), redis.clone());
            api_state.with_settings_hub(hub)
        }
        None => api_state,
    };
    // The stored settings and rules to every node, and each block recorded;
    // without Redis, the stored web lockout still applies.
    match sign_in_redis {
        Some(redis) => sign_in_security::spawn(
            api_state.clone(),
            redis,
            Arc::clone(&api_state.event_bus) as Arc<dyn fcp_events::EventPublisher>,
        ),
        None => {
            if let Err(e) = fcp_api_core::v1::sign_in_security::publish_all(&api_state).await {
                warn!(error = ?e, "Sign-in security: the stored settings could not be read");
            }
        }
    }

    // A route preview is asked of a live call manager
    // (`docs/TENANT_TRUNKS.md` §12, phase 6d), and a call's supervisor of
    // the call manager holding the call (`docs/ENTERPRISE_CALLING.md`
    // §3.11).
    let (previewer, supervisor) = make_call_manager_clients(&config, cluster_reader.clone());
    if previewer.is_none() {
        info!("No call manager to ask for route previews ([call_manager] url or [cluster])");
    }
    let mut api_state = api_state;
    api_state.route_previewer = previewer.clone();
    api_state.call_supervisor = supervisor.clone();

    // What is made again from the settings it comes from (L4).
    let made = Made {
        validator: fcp_core::live::Slot::new(Arc::clone(&api_state.e911_validator)),
        webhooks: fcp_core::live::Slot::new(Arc::clone(&webhook_dispatcher)),
        tts: fcp_core::live::Slot::new(tts_service),
        stt: fcp_core::live::Slot::new(stt_service),
        previewer: fcp_core::live::Slot::new(previewer),
        supervisor: fcp_core::live::Slot::new(supervisor),
        ingest: ingest.clone(),
        storage: Arc::clone(&storage),
        cluster: cluster_reader.clone(),
    };

    // The services' logs, from the same Redis (`docs/LOG_VIEWER.md`).
    let logs_state = logs::LogsApiState::new(config.cluster.redis_url.as_ref().map(|url| {
        fcp_storage_redis::RedisConfig {
            url: url.clone(),
            key_prefix: config.cluster.key_prefix.clone(),
        }
    }));
    let services_state = services::ServicesApiState {
        registry: services_registry.clone(),
        storage: Arc::clone(&storage),
    };
    let cluster_state = cluster_api::ClusterApiState {
        reader: cluster_reader,
        storage: Some(cluster_storage),
    };

    // A site's pushes are sent by a call manager with the publisher's keys
    // (`docs/PUSH.md` §2.4).
    // The link: what sites enroll to and heartbeat at
    // (docs/HYBRID_CONTROL_PLANE.md phase 1), when configured; its
    // listeners started again when `[link]` or `[call_manager]` change
    // (`docs/LIVE_SETTINGS.md` L4).
    let link_parts = LinkParts {
        storage: storage.clone(),
        flows: Arc::clone(&flow_store),
        events: Arc::clone(&local_bus) as Arc<dyn fcp_events::EventPublisher>,
        processor: link_processor,
        ingest: ingest.clone(),
        requests: Arc::clone(&site_requests),
        firmware: firmware_files.clone(),
        services: services_registry.clone(),
        logs: logs_state.clone(),
        cluster: cluster_state.reader.clone(),
        // `[link] cert` and `key`, and the files they name (L1).
        identity: {
            let link = settings
                .section(|c: &config::AdminConfig| (c.link.cert.clone(), c.link.key.clone()));
            Arc::new(move || (*link.get()).clone())
        },
    };
    let first_link = link_parts.make(&config)?;
    {
        // The whole configuration, so what the listeners are made from is
        // the change that asked for them; they start again only when
        // `[link]` or `[call_manager]` differ.
        let mut changes = settings.section({
            let cli = cli.clone();
            move |c: &config::AdminConfig| {
                let mut c = c.clone();
                overlay(&cli, &mut c);
                c
            }
        });
        let key = |c: &config::AdminConfig| serde_json::to_value((&c.link, &c.call_manager)).ok();
        let mut was = key(&config);
        tokio::spawn(async move {
            let mut running = first_link.map(serve_link);
            while changes.changed().await.is_ok() {
                let now = changes.get();
                let next = key(&now);
                if next == was {
                    continue;
                }
                was = next;
                if let Some(task) = running.take() {
                    task.abort();
                    let _ = task.await;
                }
                match link_parts.make(&now) {
                    Ok(state) => {
                        running = state.map(serve_link);
                        fcp_core::live::report_rebuild("link", None);
                        info!("[link] changed: the link listeners started again");
                    }
                    Err(e) => {
                        let e = format!("{e:#}");
                        warn!(error = %e, "[link] changed: the link listeners could not be started again");
                        fcp_core::live::report_rebuild("link", Some(e));
                    }
                }
            }
        });
    }

    // Start API server with admin UI
    info!(
        bind = %config.api.bind_address,
        auth_enabled = config.api.auth_enabled,
        "Starting Admin API server (with web UI at /admin/)"
    );

    let bind_addr = config.api.bind_address;
    // Cluster routes live inside the /api/v1 nest next to the core API
    // (routes merged outside the nest would be shadowed by axum's prefix
    // matching); create_router_with does the auth/CORS/pre-auth wiring.
    let cluster_routes: axum::Router<fcp_api_core::ApiState> =
        // The platform's cluster and every tenant's sites: a tenant's
        // administrator sees their own sites at `/sites`, and none of this
        // (`docs/SERVICES.md` §4.3).
        cluster_api::cluster_router(cluster_state)
            .layer(axum::middleware::from_fn(
                fcp_api_core::auth::require_platform_admin,
            ))
            // The platform's services: a tenant's administrator sees none of
            // them (`docs/SERVICES.md` Q5).
            .merge(
                services::services_router(services_state).layer(axum::middleware::from_fn(
                    fcp_api_core::auth::require_platform_admin,
                )),
            )
            // Logs: a tenant's administrator sees their tenant's lines; the
            // routes hold anyone else to theirs.
            .merge(logs::logs_router(logs_state));
    // The API is rebuilt from the settings it reads when they change
    // (C8b): what is marked live in `docs/SETTINGS.md`. The lifelines and
    // the rest wait for a restart, held by the settings client.
    // What sweeps read the API's state from: as the last rebuild made it.
    let current_state = fcp_core::live::Slot::new(made.lay(api_state.clone(), &config));
    fcp_api_core::pstn_connection::spawn_drift_sweep(current_state.clone());
    fcp_api_core::v1::pstn_numbers::spawn_order_sweep(current_state.clone());
    let build_made = made.clone();
    let build_current = current_state.clone();
    let build = move |c: &config::AdminConfig| -> axum::Router {
        let state = live_state(build_made.lay(api_state.clone(), c), c);
        build_current.set(state.clone().with_pstn_config(c.pstn.clone()));
        let mut app =
            fcp_api_core::create_router_with(state, &api_config_of(c), cluster_routes.clone());
        app = app.merge(fcp_admin_ui::admin_ui_router());
        // The contract and its reference page (docs/DEVELOPER_SURFACE.md
        // §3, phase 3), outside the bearer layer.
        app.merge(api_docs::router())
    };
    let live = Arc::new(std::sync::RwLock::new(build(&config)));
    {
        let live = Arc::clone(&live);
        let mut changes = settings.subscribe();
        let cli = cli.clone();
        let mut was = config.clone();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let mut c = (**changes.borrow_and_update()).clone();
                overlay(&cli, &mut c);
                // What is made from the settings, made again first (L4).
                made.remake(&was, &c).await;
                was = c.clone();
                let app = build(&c);
                *live.write().unwrap_or_else(|e| e.into_inner()) = app;
                info!("Admin API rebuilt with the settings applied live");
            }
        });
    }
    // Bound here, so a listener that cannot be had stops the start with its
    // reason (and, on the store, how to recover: C8b) rather than leaving
    // an admin up with nothing listening.
    let listener = match tokio::net::TcpListener::bind(bind_addr).await {
        Ok(l) => l,
        Err(e) if settings_mode == fcp_settings::client::Mode::Delivered => {
            return Err(anyhow::anyhow!(
                "the admin cannot listen on {bind_addr} ({e}): if the store set it, remove it \
                 while the admin is down (fcp-admin --reset-setting api.bind_address --service \
                 admin [--node <id>]) or start with FCP_SETTINGS=bootstrap-only"
            ))
        }
        Err(e) => return Err(e).with_context(|| format!("the admin cannot listen on {bind_addr}")),
    };
    let api_handle = tokio::spawn(async move {
        let app = axum::Router::new().fallback_service(tower::service_fn(
            move |req: axum::extract::Request| {
                let app = live.read().unwrap_or_else(|e| e.into_inner()).clone();
                async move {
                    use tower::ServiceExt;
                    app.oneshot(req).await
                }
            },
        ));
        tracing::info!("API server listening on {}", bind_addr);
        // With the peer's address: the client's address is worked out from
        // it (`fcp_api_core::audit::client_address`).
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await?;
        Ok::<(), anyhow::Error>(())
    });

    // Event forwarding from admin is handled by ApiState::publish_event(),
    // which POSTs directly to the events server ingest endpoint. This avoids
    // the infinite loop that would occur if we forwarded all local bus events
    // (since the WebSocket subscriber also republishes to the local bus).
    let _ = event_bus_for_forward;

    // The events server's subscriber (cluster-wide events for the admin
    // UI's WebSocket), started again when `[events]` changes (L4).
    {
        let mut events = settings.section({
            let cli = cli.clone();
            move |c: &config::AdminConfig| {
                let mut c = c.clone();
                overlay(&cli, &mut c);
                (events_base(&c), c.events.auth_token)
            }
        });
        let bus = Arc::clone(&event_bus_for_subscribe);
        let tenant_id = default_tenant_id.to_string();
        let sent_events = Arc::clone(&sent_events);
        tokio::spawn(async move {
            let start = |(url, token): &(Option<String>, Option<String>)| {
                let url = url.as_ref()?;
                let ws_url = url
                    .replace("http://", "ws://")
                    .replace("https://", "wss://");
                let ws_url = events_ws_url(&ws_url, &tenant_id);
                let (bus, token) = (Arc::clone(&bus), token.clone());
                let sent_events = Arc::clone(&sent_events);
                info!("Events server subscriber started");
                Some(tokio::spawn(async move {
                    run_events_subscriber(bus, &ws_url, token, sent_events).await;
                }))
            };
            let mut running = start(&events.get());
            while events.changed().await.is_ok() {
                if let Some(task) = running.take() {
                    task.abort();
                }
                running = start(&events.get());
            }
        });
    }

    // Wait for shutdown signal
    info!("FCP Admin API running. Press Ctrl+C or send SIGTERM to shutdown.");
    shutdown_signal().await;

    // Shutdown API server
    api_handle.abort();
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    info!("FCP Admin API shutdown complete");
    Ok(())
}

/// How this admin takes its own settings (C8b): from its store when it
/// delivers settings (`[settings] node_token`), from its file alone
/// otherwise, and from its file and defaults under
/// `FCP_SETTINGS=bootstrap-only`.
fn admin_settings_mode(config: &config::AdminConfig) -> fcp_settings::client::Mode {
    use fcp_settings::client::Mode;
    if std::env::var(fcp_settings::delivery::MODE_ENV)
        .ok()
        .as_deref()
        == Some("bootstrap-only")
    {
        return Mode::BootstrapOnly;
    }
    match config.settings.node_token.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => Mode::Delivered,
        _ => Mode::FileOnly,
    }
}

/// The admin's file as the settings client takes it: expanded, with its
/// seed, and with the node id it runs as written in (a random one when
/// the file names none, the same for the file and the store).
fn admin_node_file(
    text: Option<&str>,
    path: Option<&std::path::Path>,
    config: &config::AdminConfig,
) -> Result<fcp_settings::delivery::NodeFile> {
    use fcp_settings::delivery::{get_at, set_at, NodeFile};
    let file = match text {
        Some(text) => NodeFile::read(text)?,
        None => NodeFile::none(),
    };
    let mut file = file.with_import_file(config.settings.import_file.as_deref(), path)?;
    if get_at(&file.value, "service.node_id").is_none() {
        set_at(
            &mut file.value,
            "service.node_id",
            serde_json::Value::String(config.service.node_id.clone()),
        );
    }
    Ok(file)
}

/// The admin's pins: its `FCP_ADMIN_*` variables and flags, which win over
/// the store and its file (§2.3). Without an `[api]` table and a token
/// given, the token made at this start is kept for it, unless the store
/// gives the admin its settings.
fn admin_pins(
    cli: &Cli,
    config: &config::AdminConfig,
    text: Option<&str>,
    mode: fcp_settings::client::Mode,
) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    pins.set("storage.database_url", cli.database_url.clone())
        .set("events.auth_token", cli.events_auth_token.clone())
        .set("events.server_url", cli.events_server_url.clone())
        .set(
            "call_manager.auth_token",
            cli.call_manager_auth_token.clone(),
        )
        .set("conference.auth_token", cli.conference_auth_token.clone())
        .set("conference.join_secret", cli.conference_join_secret.clone())
        .set("settings.node_token", cli.settings_node_token.clone())
        .set("logging.level", cli.log_level.clone())
        .set("logging.format", cli.log_format.clone())
        .set("api.bind_address", cli.bind_addr.clone())
        .set("api.session.signing_key", cli.session_signing_key.clone())
        .set("api.auth_token", cli.auth_token.clone())
        .set(
            "api.provisioning_require_https",
            cli.provisioning_no_https.then_some(false),
        );
    let has_api = text
        .and_then(|t| toml::from_str::<toml::Value>(t).ok())
        .is_some_and(|v| v.get("api").is_some());
    if cli.auth_token.is_none() && !has_api && mode != fcp_settings::client::Mode::Delivered {
        pins.set("api.auth_token", config.api.auth_token.clone());
    }
    pins
}

/// The tokens for tables a file may leave out: laid on the table when it
/// is there, so they never make one without its address.
fn overlay(cli: &Cli, config: &mut config::AdminConfig) {
    if let (Some(v), Some(b)) = (&cli.backup_token, config.backup.as_mut()) {
        b.token = Some(v.clone());
    }
    if let (Some(v), Some(tts)) = (&cli.tts_auth_token, config.tts.as_mut()) {
        tts.auth_token = Some(v.clone());
    }
}

/// `--check-config` with a seed: the file with its seed, and the pins,
/// held to the admin's startup checks.
fn check_seeded(
    file: &fcp_settings::delivery::NodeFile,
    pins: &fcp_settings::delivery::Pins,
) -> Result<()> {
    let merged = file.import_document().unwrap_or_default();
    fcp_settings::parse_file::<config::AdminConfig>("admin", &merged)?;
    let seeded = fcp_settings::delivery::NodeFile::read(&merged)?;
    let keys = fcp_settings::delivery::Keys::for_kind("admin").map_err(anyhow::Error::msg)?;
    let composed = fcp_settings::delivery::compose(&keys, None, &seeded, pins);
    let config: config::AdminConfig = serde_json::from_value(composed.config)?;
    config::validate_config(&config)
}

/// The API's own configuration from the admin's.
fn api_config_of(c: &config::AdminConfig) -> fcp_core::ApiConfig {
    fcp_core::ApiConfig {
        enabled: true,
        bind: c.api.bind_address,
        auth_enabled: c.api.auth_enabled,
        auth_token: c.api.auth_token.clone(),
        provisioning_require_https: c.api.provisioning_require_https,
        allow_public_signup: c.api.allow_public_signup,
        metrics_enabled: false,
        metrics_path: "/metrics".to_string(),
        deployment_mode: c.api.deployment_mode,
        rate_limit: c.api.rate_limit.clone(),
        session: c.api.session.clone(),
        sso: c.api.sso.clone(),
        provisioning: c.api.provisioning.clone(),
        redirection: c.api.redirection.clone(),
        firmware: c.api.firmware.clone(),
        captures: c.api.captures.clone(),
        pstn: c.pstn.clone(),
    }
}

/// The firmware images' and captures' stores `[api.firmware]` and
/// `[api.captures]` name: a bucket, else a directory (the captures'
/// directory is made the store by `with_captures_config`).
#[allow(clippy::type_complexity)]
fn file_stores(
    c: &config::AdminConfig,
) -> Result<(
    Option<Arc<dyn fcp_api_core::firmware_files::FirmwareFiles>>,
    Option<Arc<dyn fcp_api_core::firmware_files::FirmwareFiles>>,
)> {
    let firmware: Option<Arc<dyn fcp_api_core::firmware_files::FirmwareFiles>> =
        match (&c.api.firmware.s3, c.api.firmware.directory.as_deref()) {
            (Some(s3), _) => Some(Arc::new(firmware_s3::S3Files::new(
                s3,
                "api.firmware.s3",
                "firmware/",
            )?)),
            (None, Some(dir)) => Some(Arc::new(fcp_api_core::firmware_files::DirectoryFiles::new(
                dir,
            ))),
            (None, None) => None,
        };
    let captures: Option<Arc<dyn fcp_api_core::firmware_files::FirmwareFiles>> =
        match &c.api.captures.s3 {
            Some(s3) => Some(Arc::new(firmware_s3::S3Files::new(
                s3,
                "api.captures.s3",
                "captures/",
            )?)),
            None => None,
        };
    Ok((firmware, captures))
}

/// What the link's state is made of, beside `[link]` and `[call_manager]`.
struct LinkParts {
    storage: Arc<fcp_core::DynStorage>,
    flows: Arc<dyn fcp_flow::storage::FlowStore>,
    events: Arc<dyn fcp_events::EventPublisher>,
    processor: Arc<fcp_cdr::Processor>,
    ingest: site_files::LiveIngest,
    requests: Arc<site_files::SiteRequests>,
    firmware: Option<Arc<dyn fcp_api_core::firmware_files::FirmwareFiles>>,
    services: Option<Arc<services::ServiceRegistry>>,
    logs: logs::LogsApiState,
    cluster: Option<Arc<fcp_cluster::ClusterReader>>,
    identity: site_link::LinkIdentitySource,
}

impl LinkParts {
    /// The link's state as `c` says, or none while `[link] enabled` is off.
    fn make(&self, c: &config::AdminConfig) -> Result<Option<site_link::LinkState>> {
        if !c.link.enabled {
            info!("Sites cannot enroll here ([link] enabled is false)");
            return Ok(None);
        }
        site_link::ensure_crypto_provider();
        let ca = site_link::LinkCa::load_or_create(&site_link::ca_dir(&c.link))
            .context("the link CA")?;
        if self.ingest.get().is_none() {
            warn!("No [events] server_url: sites' events are not forwarded, and their records are not announced");
        }
        Ok(Some(site_link::LinkState {
            storage: Arc::clone(&self.storage),
            flows: Arc::clone(&self.flows),
            ca: Arc::new(ca),
            events: Arc::clone(&self.events),
            config: c.link.clone(),
            processor: Some(Arc::clone(&self.processor)),
            ingest: self.ingest.clone(),
            requests: Arc::clone(&self.requests),
            firmware: self.firmware.clone(),
            // A site's pushes are sent by a call manager with the
            // publisher's keys (`docs/PUSH.md` §2.4).
            pushes: call_supervision::NodeCallSupervisor::new(
                c.call_manager.clone(),
                self.cluster.clone(),
            )
            .map(Arc::new),
            services: self.services.clone(),
            logs: Some(self.logs.clone()),
            identity: Some(Arc::clone(&self.identity)),
        }))
    }
}

/// The link's listeners, until the task is aborted. A listener's address a
/// moment ago held by the listeners before is tried again for a few
/// seconds.
fn serve_link(state: site_link::LinkState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        for attempt in 1..=20 {
            match site_link::serve(state.clone()).await {
                Ok(()) => return,
                Err(e) if attempt < 20 => {
                    tracing::debug!(error = %e, attempt, "The link listeners: tried again");
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
                Err(e) => tracing::error!(error = %e, "The link listeners stopped"),
            }
        }
    })
}

/// The events server's base URL (`[events] server_url` without `/ingest`).
fn events_base(c: &config::AdminConfig) -> Option<String> {
    c.events.server_url.as_ref().map(|url| {
        url.trim_end_matches("/ingest")
            .trim_end_matches('/')
            .to_string()
    })
}

/// The events server's `/ingest`, as `[events]` names it.
fn ingest_of(c: &config::AdminConfig) -> Option<site_files::IngestPublisher> {
    c.events.server_url.clone().map(|url| {
        site_files::IngestPublisher::new(
            url,
            c.events.auth_token.clone(),
            c.service.node_id.clone(),
        )
    })
}

/// The sender of tenants' webhooks' tests and replays (`[webhooks]`).
fn make_webhooks(
    c: &config::AdminConfig,
    storage: &Arc<fcp_core::DynStorage>,
) -> Arc<fcp_webhooks::WebhookDispatcher> {
    if c.webhooks.allow_private_targets {
        warn!("[webhooks] allow_private_targets: a tenant's webhook may reach loopback and private addresses");
    }
    Arc::new(fcp_webhooks::WebhookDispatcher::new(
        Arc::clone(storage.webhook_store()),
        fcp_webhooks::WebhookDispatcherConfig {
            request_timeout: std::time::Duration::from_secs(c.webhooks.request_timeout_secs),
            allow_private_targets: c.webhooks.allow_private_targets,
            ..Default::default()
        },
    ))
}

/// Speech for prompts and the recognition preview, as `[tts]` says: the
/// TTS server's (`remote_url`), else a local engine for synthesis.
async fn make_speech(
    c: &config::AdminConfig,
) -> (
    Option<Arc<fcp_media::tts::TtsService>>,
    Option<Arc<fcp_media::stt::SttService>>,
) {
    let Some(tts) = c.tts.as_ref() else {
        return (None, None);
    };
    let stt = match &tts.remote_url {
        Some(url) => match fcp_media::stt::SttService::new(fcp_media::stt::SttConfig {
            provider: fcp_media::stt::SttProviderConfig::Remote {
                url: url.clone(),
                auth_token: tts.auth_token.clone().unwrap_or_default(),
                provider: None,
            },
            language: "en-US".to_string(),
        })
        .await
        {
            Ok(stt) => Some(Arc::new(stt)),
            Err(e) => {
                warn!(error = %e, "Speech recognition through the TTS server unavailable");
                None
            }
        },
        None => None,
    };
    let provider = match (&tts.remote_url, &tts.engine) {
        (Some(url), _) => fcp_media::tts::TtsProviderConfig::Remote {
            url: url.clone(),
            auth_token: tts.auth_token.clone().unwrap_or_default(),
            provider: None,
            tenant_id: None,
        },
        (None, Some(engine)) => fcp_media::tts::TtsProviderConfig::Local {
            engine: engine.clone(),
            executable_path: tts.python_path.as_ref().map(std::path::PathBuf::from),
            device: None,
        },
        (None, None) => {
            warn!("[tts] names neither remote_url nor engine — prompt synthesis unavailable");
            return (None, stt);
        }
    };
    let described = match &provider {
        fcp_media::tts::TtsProviderConfig::Remote { url, .. } => url.clone(),
        _ => tts.engine.clone().unwrap_or_default(),
    };
    let synthesis = match fcp_media::tts::TtsService::new(fcp_media::tts::TtsConfig {
        provider,
        cache_dir: std::path::PathBuf::from(&tts.cache_dir),
        cache_max_size_mb: 500,
        default_language: "en-US".to_string(),
        default_voice: tts.voice.clone(),
    })
    .await
    {
        Ok(service) => {
            info!(tts = %described, "TTS service initialized for prompt synthesis");
            Some(Arc::new(service))
        }
        Err(e) => {
            warn!(error = %e, "TTS service initialization failed — prompt synthesis unavailable");
            None
        }
    };
    (synthesis, stt)
}

/// The clients a route preview and a call's supervision are asked through.
#[allow(clippy::type_complexity)]
fn make_call_manager_clients(
    c: &config::AdminConfig,
    cluster: Option<Arc<fcp_cluster::ClusterReader>>,
) -> (
    Option<Arc<dyn fcp_api_core::RoutePreviewer>>,
    Option<Arc<dyn fcp_api_core::CallSupervisor>>,
) {
    (
        route_preview::CallManagerPreviewer::new(c.call_manager.clone(), cluster.clone())
            .map(|p| Arc::new(p) as Arc<dyn fcp_api_core::RoutePreviewer>),
        call_supervision::NodeCallSupervisor::new(c.call_manager.clone(), cluster)
            .map(|s| Arc::new(s) as Arc<dyn fcp_api_core::CallSupervisor>),
    )
}

/// What the admin makes from its settings and lays on the API's state,
/// made again when the settings it comes from change
/// (`docs/LIVE_SETTINGS.md` L4).
#[derive(Clone)]
struct Made {
    validator: fcp_core::live::Slot<Arc<dyn fcp_core::e911::E911AddressValidator>>,
    webhooks: fcp_core::live::Slot<Arc<fcp_webhooks::WebhookDispatcher>>,
    tts: fcp_core::live::Slot<Option<Arc<fcp_media::tts::TtsService>>>,
    stt: fcp_core::live::Slot<Option<Arc<fcp_media::stt::SttService>>>,
    previewer: fcp_core::live::Slot<Option<Arc<dyn fcp_api_core::RoutePreviewer>>>,
    supervisor: fcp_core::live::Slot<Option<Arc<dyn fcp_api_core::CallSupervisor>>>,
    ingest: site_files::LiveIngest,
    storage: Arc<fcp_core::DynStorage>,
    cluster: Option<Arc<fcp_cluster::ClusterReader>>,
}

impl Made {
    /// Make again what the change between `was` and `now` touches.
    async fn remake(&self, was: &config::AdminConfig, now: &config::AdminConfig) {
        fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
            serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
        }
        if !same(&was.e911.validator, &now.e911.validator) {
            let storage = Arc::clone(&self.storage);
            self.validator
                .rebuild(
                    "e911_validator",
                    build_e911_validator(&now.e911.validator, &storage),
                )
                .await;
        }
        if !same(&was.webhooks, &now.webhooks) {
            self.webhooks.set(make_webhooks(now, &self.storage));
            info!("[webhooks] changed: the webhook sender made again");
        }
        if !same(&was.tts, &now.tts) {
            let (tts, stt) = make_speech(now).await;
            self.tts.set(tts);
            self.stt.set(stt);
            info!("[tts] changed: speech made again");
        }
        if !same(&was.call_manager, &now.call_manager) {
            let (previewer, supervisor) = make_call_manager_clients(now, self.cluster.clone());
            self.previewer.set(previewer);
            self.supervisor.set(supervisor);
            info!("[call_manager] changed: its clients made again");
        }
        if !same(&was.events, &now.events) {
            self.ingest.set(ingest_of(now));
            info!("[events] changed: the events server's ingest made again");
        }
    }

    /// The API's state with what is made laid on, and the settings it
    /// reads directly.
    fn lay(
        &self,
        mut state: fcp_api_core::ApiState,
        c: &config::AdminConfig,
    ) -> fcp_api_core::ApiState {
        state.e911_validator = self.validator.get();
        state.webhook_dispatcher = Some(self.webhooks.get());
        state.tts_service = self.tts.get();
        state.stt_service = self.stt.get();
        state.route_previewer = self.previewer.get();
        state.call_supervisor = self.supervisor.get();
        state
            .with_events_server_url(events_base(c))
            .with_events_server_auth_token(c.events.auth_token.clone())
            .with_tenant_trace_days(c.retention.tenant_trace_days)
    }
}

/// What the platform's upkeep sweeps, by `[retention]` and the directories
/// files are kept in.
fn upkeep_of(
    config: &config::AdminConfig,
    site_requests: &Arc<site_files::SiteRequests>,
) -> fcp_core::compliance::UpkeepConfig {
    fcp_core::compliance::UpkeepConfig {
        site_files: Some(
            Arc::clone(site_requests) as Arc<dyn fcp_core::compliance::SiteFileRemover>
        ),
        file_roots: [
            config.call_recordings_dir.as_deref(),
            config.voicemail_recordings_dir.as_deref(),
            config.voicemail_greetings_dir.as_deref(),
            config.profile_pictures_dir.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(String::from)
        .chain(config.retention.extra_file_roots.iter().cloned())
        .map(std::path::PathBuf::from)
        .collect(),
        orphan_files_after: config
            .retention
            .orphan_files_days
            .map(|d| std::time::Duration::from_secs(u64::from(d) * 86_400)),
        system_traces_after: config
            .retention
            .system_trace_days
            .filter(|d| *d > 0)
            .map(|d| std::time::Duration::from_secs(u64::from(d) * 86_400)),
        deleted_voicemail_grace: std::time::Duration::from_secs(
            u64::from(config.retention.deleted_voicemail_grace_days) * 86_400,
        ),
        ..Default::default()
    }
}

/// What the API's state takes from the settings marked live (C8b), laid
/// on the state the admin made at startup.
fn live_state(state: fcp_api_core::ApiState, c: &config::AdminConfig) -> fcp_api_core::ApiState {
    let mut state = state
        .with_security_policy(fcp_api_core::SecurityPolicy {
            max_failed_attempts: c.security.max_failed_attempts,
            lockout_duration_secs: c.security.lockout_duration_secs,
            password_expiration_days: c.security.password_expiration_days,
        })
        .with_conference_server_url(c.conference.server_url.clone())
        .with_conference_server_auth_token(c.conference.auth_token.clone())
        .with_conference_join_secret(c.conference.join_secret.clone())
        .with_conference_gateway_url(c.conference.gateway_url.clone())
        .with_deployment_mode(c.api.deployment_mode);
    state.backup_service = c.backup.as_ref().map(|b| fcp_api_core::BackupService {
        url: b.url.trim_end_matches('/').to_string(),
        token: b.token.clone().unwrap_or_default(),
    });
    match file_stores(c) {
        Ok((firmware, captures)) => {
            state.firmware_files = firmware;
            state.capture_files = None;
            state.capture_staging = None;
            if let Some(files) = captures {
                state = state.with_capture_files(files, None);
            }
            state = state.with_captures_config(&c.api.captures);
        }
        Err(e) => {
            warn!(error = %e, "The firmware or captures store could not be made; the last kept")
        }
    }
    state
}

/// The address validator this deployment answers `…/e911/validate` with
/// (`docs/E911_BLOCK_2.md` §7). `basic` needs nothing; `http` takes its
/// bearer token from `token_file` or `token`, either of which may be a
/// value sealed with encryption at rest (`enc:v1:…`), opened here.
async fn build_e911_validator(
    config: &config::ValidatorConfig,
    storage: &Arc<fcp_core::DynStorage>,
) -> Result<Arc<dyn fcp_core::e911::E911AddressValidator>> {
    if config.provider != "http" {
        return Ok(Arc::new(fcp_core::e911::BasicAddressValidator));
    }
    let url = config
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .context("e911.validator.url must be set when provider = \"http\"")?;

    let token = match &config.token_file {
        Some(path) => Some(
            fcp_core::secrets::read_file_or_secret_to_string(path)
                .with_context(|| format!("Failed to read e911.validator.token_file {path}"))?
                .trim()
                .to_string(),
        ),
        None => config.token.clone(),
    };
    let token = match token.filter(|t| !t.is_empty()) {
        Some(token) if token.starts_with("enc:") => {
            let store = storage.encryption_store().context(
                "e911.validator token is sealed but this deployment has no encryption at rest",
            )?;
            Some(
                store
                    .open_secret(&token)
                    .await
                    .context("Failed to open the sealed e911.validator token")?,
            )
        }
        other => other,
    };

    let name = config.name.clone().unwrap_or_else(|| "http".to_string());
    info!(validator = %name, url = %url, sealed_token = token.is_some(), "E911 address validator configured");
    Ok(Arc::new(
        fcp_api_core::e911_validator::HttpAddressValidator::new(
            name,
            url,
            token,
            std::time::Duration::from_secs(config.timeout_secs),
        )?,
    ))
}

/// Subscribe to the events server's WebSocket and republish events to the local event bus.
///
/// This allows the admin UI's WebSocket to see cluster-wide events (calls, registrations, etc.)
/// that originate from other services (e.g. fcp-call-manager).
async fn run_events_subscriber(
    event_bus: Arc<dyn fcp_events::EventBus>,
    ws_url: &str,
    auth_token: Option<String>,
    sent_events: Arc<fcp_api_core::state::SentEvents>,
) {
    use futures_util::StreamExt;

    loop {
        info!(url = %ws_url, "Connecting to events server WebSocket");
        let request = match events_ws_request(ws_url, auth_token.as_deref()) {
            Ok(request) => request,
            Err(e) => {
                warn!(url = %ws_url, error = %e, "The events server WebSocket request could not be built");
                return;
            }
        };
        match tokio_tungstenite::connect_async(request).await {
            Ok((ws_stream, _)) => {
                info!("Connected to events server WebSocket");
                let (_write, mut read) = ws_stream.split();

                while let Some(msg) = read.next().await {
                    match msg {
                        Ok(tokio_tungstenite::tungstenite::Message::Text(text)) => {
                            // Events server sends batch-wrapped messages:
                            //   {"type":"connected", ...}
                            //   {"type":"events", "count":N, "events":[...]}
                            // Parse the wrapper and extract individual PlatformEvents.
                            if let Ok(wrapper) = serde_json::from_str::<serde_json::Value>(&text) {
                                match wrapper.get("type").and_then(|t| t.as_str()) {
                                    Some("events") => {
                                        if let Some(events) =
                                            wrapper.get("events").and_then(|e| e.as_array())
                                        {
                                            for event_val in events {
                                                match serde_json::from_value::<
                                                    fcp_events::PlatformEvent,
                                                >(
                                                    event_val.clone()
                                                ) {
                                                    // This admin worked
                                                    // it out and announced
                                                    // it here already.
                                                    Ok(fcp_events::PlatformEvent::Presence(
                                                        fcp_events::PresenceEvent::UserChanged {
                                                            ..
                                                        },
                                                    )) => {}
                                                    // What this admin's API
                                                    // announced here already.
                                                    Ok(event) if sent_events.came_back(&event) => {}
                                                    Ok(event) => {
                                                        if let Err(e) =
                                                            event_bus.publish(event).await
                                                        {
                                                            tracing::debug!(%e, "Failed to republish event to local bus");
                                                        }
                                                    }
                                                    Err(e) => {
                                                        tracing::debug!(%e, "Failed to parse event from batch");
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Some("connected") => {
                                        tracing::debug!("Events server confirmed connection");
                                    }
                                    other => {
                                        tracing::debug!(msg_type = ?other, "Unknown message type from events server");
                                    }
                                }
                            }
                        }
                        Ok(tokio_tungstenite::tungstenite::Message::Close(_)) => {
                            info!("Events server WebSocket closed");
                            break;
                        }
                        Err(e) => {
                            warn!(%e, "Events server WebSocket error");
                            break;
                        }
                        _ => {} // Ignore ping/pong/binary
                    }
                }
            }
            Err(e) => {
                warn!(%e, "Failed to connect to events server WebSocket");
            }
        }

        // Reconnect after delay
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

/// The events server's WebSocket for `tenant_id`. The token goes in an
/// `Authorization` header (`events_ws_request`), never the URL, which is
/// logged (#340).
fn events_ws_url(base_url: &str, tenant_id: &str) -> String {
    format!("{}/ws/{}", base_url, tenant_id)
}

/// A connect request for `url` carrying `auth_token` as a bearer token.
fn events_ws_request(
    url: &str,
    auth_token: Option<&str>,
) -> anyhow::Result<tokio_tungstenite::tungstenite::handshake::client::Request> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = url.into_client_request()?;
    if let Some(token) = auth_token {
        let value = format!("Bearer {token}")
            .parse()
            .map_err(|_| anyhow::anyhow!("the events token is not a valid header value"))?;
        request.headers_mut().insert("authorization", value);
    }
    Ok(request)
}

/// Extract the IP:port from a SIP contact URI like "sip:alice@192.168.1.80:5060"
// Kept as part of the module's intended API; not currently called from this binary.
#[allow(dead_code)]
fn extract_ip_from_contact(contact: &str) -> Option<String> {
    let stripped = contact
        .trim_start_matches("sip:")
        .trim_start_matches("sips:");
    // After stripping scheme, format is "user@host:port;params" or "host:port"
    if let Some(at_pos) = stripped.find('@') {
        let host_part = &stripped[at_pos + 1..];
        // Take up to first semicolon (strip params)
        let host_port = host_part.split(';').next().unwrap_or(host_part);
        // Strip angle brackets
        let host_port = host_port.trim_end_matches('>');
        Some(host_port.to_string())
    } else {
        None
    }
}

/// Keep the admin's per-address presence (`/api/v1/presence/*`) as the
/// call managers tell their phones: each `presence.status_changed`, in its
/// own tenant. What an address shows is the call managers' to work out,
/// from each person's presence (`docs/PRESENCE.md` §3); this admin's
/// manager has no publisher, so taking a change in announces nothing.
async fn run_presence_listener(
    event_bus: Arc<dyn EventBus>,
    presence: fcp_presence::PresenceManager,
) {
    use fcp_events::filter::EventType;
    use fcp_events::{EventFilter, PlatformEvent, PresenceEvent};

    let filter = EventFilter::new().types(vec![EventType::Presence]);
    loop {
        let mut stream = match event_bus.subscribe(filter.clone()).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(%e, "Admin presence listener could not subscribe");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
        };
        while let Some(event) = stream.next().await {
            let PlatformEvent::Presence(PresenceEvent::StatusChanged {
                aor,
                new_state,
                tenant_id,
                ..
            }) = &event
            else {
                continue;
            };
            let Ok(state) = new_state.parse::<fcp_presence::PresenceState>() else {
                continue;
            };
            // The event carries no note.
            let update = fcp_presence::PresenceUpdate {
                aor: aor.clone(),
                state,
                note: None,
            };
            let _ = presence.update_presence(update, tenant_id).await;
        }
        tracing::warn!("Admin presence event stream ended, resubscribing...");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Resolve on Ctrl+C or SIGTERM so container orchestrators can stop the
/// service gracefully (`docker stop`, Kubernetes pod termination).
async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("Failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => info!("Received Ctrl+C"),
        _ = terminate => info!("Received SIGTERM"),
    }
}

/// `--secret-to-file NAME=PATH`: the variable's value (a reference already
/// read in its place at startup) written to `PATH`, readable by all, since
/// the reader is another container's user (`postgres`, uid 70). Compose
/// mounts the file's directory as tmpfs, shared with that container alone.
fn write_secret_file(spec: &str) -> Result<()> {
    let (name, path) = spec
        .split_once('=')
        .with_context(|| format!("--secret-to-file takes NAME=PATH, not {spec:?}"))?;
    let value = std::env::var(name).with_context(|| format!("{name} is not set"))?;
    if value.is_empty() {
        anyhow::bail!("{name} is empty");
    }
    if let Some(dir) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    // Made read-only below, so a second run replaces it rather than
    // writing into it.
    let _ = std::fs::remove_file(path);
    std::fs::write(path, value.as_bytes()).with_context(|| format!("writing {path}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o444))
            .with_context(|| format!("setting {path}'s mode"))?;
    }
    println!("wrote {name} to {path}");
    Ok(())
}

/// The settings store's version, told to every node through Redis
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5).
struct SettingsRedisHub(fcp_storage_redis::RedisStorage);

#[async_trait::async_trait]
impl fcp_api_core::v1::settings_delivery::SettingsHub for SettingsRedisHub {
    async fn publish_version(&self, version: i64) -> Result<(), String> {
        fcp_cluster::settings::write_version(&self.0, version).await
    }

    async fn request_restart(
        &self,
        ask: &fcp_api_core::v1::settings_delivery::RestartAsk,
    ) -> Result<Result<(), String>, String> {
        fcp_cluster::settings::request_restart(
            &self.0,
            &fcp_cluster::settings::Restarting {
                node: ask.node.clone(),
                kind: ask.kind.clone(),
                started_at: ask.started_at,
                by: ask.by.clone(),
                at: ask.at,
            },
        )
        .await
    }

    async fn snmp_test(
        &self,
        ask: &fcp_api_core::v1::settings_delivery::SnmpTestAsk,
    ) -> Result<fcp_api_core::v1::snmp::SnmpTestResult, String> {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        fcp_cluster::settings::ask_snmp_test(
            &self.0,
            &ask.node,
            &fcp_cluster::settings::SnmpTestRequest {
                request: ask.request.clone(),
                destination: ask.destination.clone(),
                by: ask.by.clone(),
                at,
            },
        )
        .await?;
        // Taken at the node's next beat (every 5 s), then sent: an inform
        // may be tried several times before it answers.
        let deadline = std::time::Instant::now() + SNMP_TEST_WAIT;
        while std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if let Some(a) =
                fcp_cluster::settings::read_snmp_test_answer(&self.0, &ask.request).await?
            {
                return Ok(fcp_api_core::v1::snmp::SnmpTestResult {
                    sent: a.sent,
                    acknowledged: a.acknowledged,
                    attempts: a.attempts,
                    error: a.error,
                    engine_id: a.engine_id,
                    address: a.address,
                    node: Some(ask.node.clone()),
                });
            }
        }
        Err(format!(
            "{} did not answer the test within {} s: it is down, its beacon cannot reach \
             Redis, or its informs are still being tried",
            ask.node,
            SNMP_TEST_WAIT.as_secs()
        ))
    }
}

/// How long a test trap asked of a node is waited for.
const SNMP_TEST_WAIT: std::time::Duration = std::time::Duration::from_secs(40);

/// Every five seconds, the store's version to Redis when it is not what
/// Redis says: a change saved by another admin, by `--import-settings` or
/// `--reset-setting`, or while Redis was away.
fn spawn_settings_version(state: fcp_api_core::ApiState, redis: fcp_storage_redis::RedisStorage) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tick.tick().await;
            let Some(store) = state.storage.as_ref().and_then(|s| s.settings_store()) else {
                return;
            };
            let Ok(version) = store.settings_version().await else {
                continue;
            };
            let told = fcp_cluster::settings::read_version(&redis)
                .await
                .ok()
                .flatten();
            if told != Some(version) {
                if let Err(e) = fcp_cluster::settings::write_version(&redis, version).await {
                    tracing::debug!(error = %e, "Settings: the version could not be told");
                }
            }
        }
    });
}

#[cfg(test)]
mod events_ws_tests {
    use super::*;

    /// The token rides in a header; the URL, which is logged, has none (#340).
    #[test]
    fn the_events_token_is_a_header_not_in_the_url() {
        let url = events_ws_url("ws://events:8090", "tenant-1");
        assert_eq!(url, "ws://events:8090/ws/tenant-1");
        let request = events_ws_request(&url, Some("s3cret")).unwrap();
        assert!(!request.uri().to_string().contains("s3cret"));
        assert_eq!(request.headers()["authorization"], "Bearer s3cret");
        let request = events_ws_request(&url, None).unwrap();
        assert!(request.headers().get("authorization").is_none());
    }
}
