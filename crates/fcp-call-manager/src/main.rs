//! fcp-call-manager — Combined SIP registrar and B2BUA call handler.
//!
//! Supports two operating modes:
//! - **Call Manager mode** (default): SIP registrar + B2BUA for user devices
//! - **Session Manager mode**: SIP trunk termination + call routing (no registrar)
//!
//! Mode is determined by configuration: when `registrar.enabled = false` and
//! trunks are configured, the binary operates as a session manager.
//!
//! This binary wires up existing fcp-sip components (SipMessageHandler,
//! TransportListener, FcpRegistrar) with storage, config, and an HTTP API.

use anyhow::{Context, Result};
use clap::Parser;
use fcp_core::storage::{DeviceStore, ExtensionStore, LineBindingStore, PhoneNumberStore};
use fcp_events::filter::EventType;
use fcp_events::{EventFilter, EventPublisher, EventSubscriber, InMemoryEventBus};
use fcp_media::{BackendType, MediaConfig};
use fcp_routing::{DatabaseRoutingStore, RoutingService, YamlRoutingStore};
use fcp_sbc_core::{
    CpsChecker, TrunkCredentialProvider, TrunkHealthMonitor, TrunkRegistrar, TrunkRouter,
};
use fcp_sip::flow_handler::FlowCallHandler;
use fcp_sip::prelude::*;
use fcp_sip::service::{DialogService, SubscriptionService, TransactionService};
use fcp_sip::transport::ConnectionPool;
use fcp_voicemail::{VoicemailConfig, VoicemailService};
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

mod call_control;
mod cli;
#[cfg(feature = "storage-redis")]
mod conference_placement;
mod config;
mod health;
mod live;
mod parking;
mod pbx_groups;
mod platform_webhooks;
mod queue_audio;
mod queue_handler;
mod queue_recording;
mod queue_runtime_config;
mod route_preview;
mod storage;

use cli::Cli;
use config::CallManagerConfig;
use fcp_sip::presence::{extract_aor, SipPresenceHandler};

/// Each runtime worker's stack. The call path's futures nest deep — a
/// call forwarded back through this node relays its answer through two
/// B2BUA layers, each with its forking, plan and appearance steps — and a
/// debug build's frames overflowed tokio's 2 MiB default there
/// (`docs/ENTERPRISE_CALLING.md` phase 9). Eight leaves room.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// How often the records of calls still up are kept: the most talk time a
/// node killed mid-call leaves off a record (`fcp_cdr::open`).
const OPEN_RECORDS_EVERY: Duration = Duration::from_secs(10);
/// How often conference calls are checked for a node that has gone.
const CONFERENCE_RESCUE_EVERY: Duration = Duration::from_secs(1);

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// The heap profile, written when it is dropped: at the shutdown signal,
/// while everything the node keeps is still there.
#[cfg(feature = "dhat-heap")]
static PROFILER: std::sync::Mutex<Option<dhat::Profiler>> = std::sync::Mutex::new(None);

/// Whether the database answers now: one cheap read (a tenant that does
/// not exist), as the beacon's `database` check asks.
async fn database_answers(storage: &Arc<fcp_core::DynStorage>) -> bool {
    let nobody = fcp_core::TenantId::from_uuid(uuid::Uuid::nil());
    fcp_core::storage::TenantStore::get_tenant(storage.as_ref(), &nobody)
        .await
        .is_ok()
}

/// Until the database answers (`docs/CONFIGURATION_IN_DATABASE.md` C9d2,
/// the lazy store): what a read made at start waits for in the background
/// when the database was away.
async fn wait_for_database(storage: &Arc<fcp_core::DynStorage>) {
    while !database_answers(storage).await {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The call manager's address list key, moved to `sip_source_rules` (C9d2).
const ACL_KEY: &str = "security.acl";

fn write_heap_profile() {
    #[cfg(feature = "dhat-heap")]
    drop(PROFILER.lock().map(|mut p| p.take()));
}

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    #[cfg(feature = "dhat-heap")]
    {
        let profiler = dhat::Profiler::builder()
            .file_name(std::env::var("FCP_DHAT_FILE").unwrap_or_else(|_| "dhat-heap.json".into()))
            .trim_backtraces(Some(40))
            .build();
        *PROFILER.lock().expect("profiler lock") = Some(profiler);
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()
        .context("Failed to start the runtime")?
        .block_on(run())
}

async fn run() -> Result<()> {
    // 1. Parse CLI arguments
    let cli = Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C5).
    let (config_path, file_text) =
        fcp_core::config::check_stage(config::read_file(cli.config.as_deref()), cli.check_config)?;
    let file_config: CallManagerConfig = fcp_core::config::check_stage(
        match &file_text {
            Some(text) => fcp_settings::parse_file("call-manager", text).with_context(|| {
                format!(
                    "Failed to parse config file: {}",
                    config_path
                        .as_deref()
                        .unwrap_or(std::path::Path::new(""))
                        .display()
                )
            }),
            None => Ok(CallManagerConfig::default()),
        },
        cli.check_config,
    )?;
    let mut node_file = fcp_core::config::check_stage(
        match &file_text {
            Some(text) => fcp_settings::delivery::NodeFile::read(text),
            None => Ok(fcp_settings::delivery::NodeFile::none()),
        }
        .and_then(|file| {
            // The settings a deployment ships, imported with the file
            // (`[settings] import_file`).
            file.with_import_file(
                file_config.settings.import_file.as_deref(),
                config_path.as_deref(),
            )
        }),
        cli.check_config,
    )?;
    // A node with no `[service] node_id` is given one at random: the same
    // one for its file and its settings.
    if fcp_settings::delivery::get_at(&node_file.value, "service.node_id").is_none() {
        fcp_settings::delivery::set_at(
            &mut node_file.value,
            "service.node_id",
            serde_json::Value::String(file_config.service.node_id.clone()),
        );
    }
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let mut section = file_config.settings.clone();
    if let Some(v) = &cli.settings_admin_url {
        section.admin_url = Some(v.clone());
    }
    if let Some(v) = &cli.settings_token {
        section.token = Some(v.clone());
    }
    let options = fcp_settings::client::Options {
        kind: "call-manager",
        node: file_config.service.node_id.clone(),
        section,
        config_path: config_path.clone(),
        file: node_file,
        pins,
    };

    // 3. Check the configuration: what the file and the pins make, with what
    // the file sets that the store holds (bootstrap, pins, drift).
    if cli.check_config {
        let keys =
            fcp_settings::delivery::Keys::for_kind("call-manager").map_err(anyhow::Error::msg)?;
        let composed = fcp_settings::delivery::compose(&keys, None, &options.file, &options.pins);
        let config: CallManagerConfig = fcp_core::config::check_stage(
            serde_json::from_value(composed.config)
                .map_err(|e| anyhow::anyhow!("the configuration does not read: {e}")),
            true,
        )?;
        fcp_core::config::check_stage(config::validate_config(&config), true)?;
        // The import file, as the first start will import it with the file,
        // under the same pins.
        if options.file.import_text.is_some() {
            let merged = options.file.import_document().unwrap_or_default();
            let seeded_file = fcp_core::config::check_stage(
                fcp_settings::parse_file("call-manager", &merged)
                    .and_then(|_: CallManagerConfig| {
                        fcp_settings::delivery::NodeFile::read(&merged)
                    })
                    .context("[settings] import_file with the file"),
                true,
            )?;
            let seeded = fcp_settings::delivery::compose(&keys, None, &seeded_file, &options.pins);
            let seeded: CallManagerConfig = fcp_core::config::check_stage(
                serde_json::from_value(seeded.config).map_err(|e| {
                    anyhow::anyhow!("[settings] import_file with the file does not read: {e}")
                }),
                true,
            )?;
            fcp_core::config::check_stage(config::validate_config(&seeded), true)?;
        }
        println!(
            "{}",
            fcp_core::config::masked_toml(&config).map_err(anyhow::Error::msg)?
        );
        let service = fcp_settings::service("call-manager").expect("in the catalog");
        let report =
            fcp_settings::delivery::file_report(&service, &keys, &options.file, &options.pins);
        let imported = match fcp_settings::client::mode(&options.section) {
            fcp_settings::client::Mode::Delivered => {
                fcp_settings::client::read_cache(&fcp_settings::client::cache_path(&options))
                    .map(|d| d.imported)
            }
            _ => Some(false),
        };
        print!("{}", report.render(imported));
        return Ok(());
    }

    // Logging is bootstrap: the file's and the pins', before settings arrive.
    {
        let mut logging = file_config.logging.clone();
        if let Some(level) = &cli.log_level {
            logging.level = level.clone();
        }
        if let Some(format) = &cli.log_format {
            logging.format = format.clone();
        }
        init_tracing(&logging);
    }

    // The file's address list as it is, still checked once it has moved
    // to the table on a node taking its settings from the admin (C9d2).
    let file_acl: Option<fcp_sip::edge::IpAcl> = options
        .file
        .moved_content("call-manager")
        .ok()
        .and_then(|c| c.get(ACL_KEY).cloned())
        .and_then(|v| serde_json::from_value(v).ok());
    let settings = fcp_settings::client::SettingsClient::<CallManagerConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // A node on its file alone reads its queues from it again on a reload;
    // one taking its settings from the admin runs the table's
    // (`docs/CONFIGURATION_IN_DATABASE.md` C9b).
    let queues_from_file = settings.mode() != fcp_settings::client::Mode::Delivered;
    // What this process starts on. Live settings reach the components that
    // read them through `settings` (`live::apply`); restart-only ones stay
    // as they are here until the next start.
    let mut config: CallManagerConfig = (*settings.current()).clone();

    // Auto-detect local IP if not explicitly configured and bind is 0.0.0.0
    // This prevents using unroutable addresses (0.0.0.0, 127.0.0.1) in SIP
    // messages when running inside Docker or binding to all interfaces.
    if config.sip.local_ip.is_none() {
        let bind_unspecified = config
            .sip
            .udp_bind
            .parse::<std::net::SocketAddr>()
            .map(|a| a.ip().is_unspecified())
            .unwrap_or(true);
        if bind_unspecified {
            if let Some(detected_ip) = auto_detect_local_ip() {
                config.sip.local_ip = Some(detected_ip.clone());
                if config.media.public_ip.is_none() {
                    config.media.public_ip = Some(detected_ip);
                }
            }
        }
    }

    // On a cloud VM whose public address is NAT at the edge, services on
    // this host cannot reach one another by it (`fcp_sip::self_reach`);
    // the dispatcher then gives them the local address (`fcp_sip::sibling`).
    let unreachable_ip = match config.media.public_ip.as_deref() {
        Some(ip) => fcp_sip::self_reach::warn_if_unreachable(ip, "fcp-call-manager").await,
        None => None,
    };

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-call-manager starting"
    );

    if let Some(ref ip) = config.sip.local_ip {
        info!(
            local_ip = %ip,
            source = if cli.public_ip.as_ref().is_some_and(|p| !p.is_empty()) { "PUBLIC_IP env" } else { "auto-detected" },
            "Using local IP for SIP signaling and media"
        );
    }

    // Set up observability
    if !set_transport_metrics(Arc::new(TracingTransportMetrics)) {
        warn!("transport metrics already configured");
    }

    // 4. Initialize storage
    let storage_result = storage::initialize_storage(&config.storage).await?;
    let replica_health = storage_result.replica.clone();
    let primary_health = Arc::clone(&storage_result.primary);
    let pg_flow_store = storage_result.flow_store;
    // The flows this node builds for one call (`*98`, hoteling's login)
    // are held here, in front of the tenants' flows, and let go when the
    // call ends: they were written to the database and never removed
    // (`docs/DEEP_TESTING.md` D8).
    let builtin_flows = Arc::new(fcp_flow::BuiltinFlows::new(pg_flow_store));
    #[allow(unused_mut)]
    let mut dyn_storage = storage_result.dyn_storage;

    // 4b. Initialize Redis + split backend (if configured)
    #[cfg(feature = "storage-redis")]
    let redis_storage = {
        let rs = storage::initialize_redis(&config.storage, &config.cluster).await?;

        // Register Prometheus metrics for Redis operations
        if rs.is_some() {
            fcp_storage_redis::metrics::register_metrics();
        }

        // Swap registration store to Redis if configured
        if config.storage.registration_backend.as_deref() == Some("redis") {
            if let Some(ref redis) = rs {
                dyn_storage = storage::apply_redis_registration_store(dyn_storage, redis);
            } else {
                warn!("registration_backend = \"redis\" but redis_url is not set; using primary backend");
            }
        }

        rs
    };

    // 4b2. Wrap hot-path stores in DashMap caches for fast lookups
    let cache_ttl = Duration::from_secs(60);
    let (cached_storage, cached_creds, cached_exts, cached_devs) =
        storage::apply_cached_stores(dyn_storage, cache_ttl);
    let dyn_storage = cached_storage;

    // 4b3. The call manager's access rules (docs/CONFIGURATION_IN_DATABASE.md
    // C9d2), read before any port opens: the table, else the copy saved
    // beside the settings file; neither, and the node does not start.
    let access_rules = fcp_sip::access_rules::AccessRules::start(
        "call-manager",
        dyn_storage.sign_in_security_store().cloned().map(|store| {
            Arc::new(fcp_sip::access_rules::StoredAccessRules(store))
                as Arc<dyn fcp_sip::access_rules::AccessRuleSource>
        }),
        Some(fcp_sip::access_rules::saved_path(
            settings.cache_file(),
            &config.service.node_id,
        )),
        settings.moved(ACL_KEY),
    )
    .await?
    .with_file(
        (settings.mode() == fcp_settings::client::Mode::Delivered)
            .then_some(file_acl)
            .flatten(),
    );

    // The sizes of this node's recordings made before they were kept
    // (docs/STORAGE_MONITORING.md T3): this node can see the files.
    if let Some(usage) = dyn_storage.storage_usage_store().cloned() {
        let node = config.service.node_id.clone();
        let store = Arc::clone(&dyn_storage);
        tokio::spawn(async move {
            wait_for_database(&store).await;
            match fcp_core::storage_usage::fill_sizes(usage.as_ref(), Some(&node), 5000).await {
                Ok(0) => {}
                Ok(n) => info!(
                    filled = n,
                    "Recording sizes filled for the tenants' storage"
                ),
                Err(e) => warn!(error = %e, "Recording sizes not filled"),
            }
        });
    }

    // 4b3. Create event bus early (needed by cluster membership and registrar)
    let event_bus = Arc::new(InMemoryEventBus::new());
    // The platform's push apps (`docs/CONFIGURATION_IN_DATABASE.md` C9e):
    // read in their own task, so this node starts with its file's `[push]`
    // whether or not the database answers yet and takes the stored apps
    // when it does (the sender and the registrar told in `live`).
    let push_apps = Arc::new(fcp_core::push::PushApps::default());
    // `[trunk_routing] refresh_secs`, the backstop of every re-read of the
    // stored records: live from the next tick (`docs/LIVE_SETTINGS.md` L2).
    let refresh_backstop = fcp_core::live::Slot::new(Duration::from_secs(
        config.trunk_routing.refresh_secs.max(1),
    ));
    fcp_sbc_core::spawn_push_app_refresh(
        Arc::clone(&push_apps),
        Arc::clone(&dyn_storage),
        Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
        refresh_backstop.clone(),
    );
    if dyn_storage.sign_in_security_store().is_some() {
        fcp_sbc_core::spawn_access_rule_refresh(
            Arc::clone(&access_rules),
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
            refresh_backstop.clone(),
        );
    }

    // The cluster's leases, one handle each that shares its lifetime with
    // the rest: `cluster.lease_ttl_secs` is live (`docs/LIVE_SETTINGS.md`
    // L5) and taken by each write.
    #[cfg(feature = "storage-redis")]
    let lease_handles: Arc<std::sync::Mutex<Vec<fcp_cluster::CallLeases>>> = Arc::default();
    // 4c. Initialize cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    // The placement's limits are live (`docs/CONFIGURATION_IN_DATABASE.md`
    // C5): kept here to be told of a change.
    #[allow(unused_mut)]
    let mut conference_placement: Option<Arc<conference_placement::ClusterConferenceSelector>> =
        None;
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(|c: &CallManagerConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            fcp_cluster::advertised_address(c.http.bind_address, c.sip.local_ip.as_deref()),
            None,
        )
    });
    let _cluster_manager = if config.cluster.enabled {
        if let Some(ref redis) = redis_storage {
            let member = fcp_cluster::ClusterMember {
                heartbeat: None,
                node_id: config.service.node_id.clone(),
                node_type: config.service.service_type.clone(),
                http_address: fcp_cluster::advertised_address(
                    config.http.bind_address,
                    config.sip.local_ip.as_deref(),
                ),
                sip_address: fcp_cluster::advertised_address(
                    config
                        .sip
                        .udp_bind
                        .parse()
                        .unwrap_or_else(|_| "0.0.0.0:5060".parse().unwrap()),
                    config.sip.local_ip.as_deref(),
                ),
                sip_tls_address: None,
                capabilities: vec!["registrar".to_string(), "b2bua".to_string()],
                active_calls: 0,
                started_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                public_url: None,
                capacity: None,
                draining: false,
                region: fcp_cluster::resolve_region(config.cluster.region.as_deref()),
                video_budget: Vec::new(),
                registering_trunks: Vec::new(),
                view: None,
            };

            let cm = fcp_cluster::ClusterManager::new(redis.clone(), member)
                .with_event_publisher(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>)
                // Whether a node that has lost the cluster still reaches
                // its database (docs/MULTI_REGION_FOLLOWUPS.md §2.3).
                .with_database_probe(fcp_cluster::tenant_probe(
                    Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>,
                    config.service.default_tenant_id,
                ));
            cm.reconfigure((*membership.get()).clone());
            let _handle = cm.start();
            fcp_settings::client::follow_membership(cm.clone(), membership.clone());
            info!("Cluster membership started");

            let call_registry = fcp_cluster::CallRegistry::with_ttl(
                redis.clone(),
                config.service.node_id.clone(),
                config.cluster.call_ttl_secs,
            );
            let placement = Arc::new(
                conference_placement::ClusterConferenceSelector::new(
                    fcp_cluster::ConferenceRegistry::new(
                        redis.clone(),
                        config.service.node_id.clone(),
                    ),
                    Arc::clone(cm.members_map()),
                    config.b2bua.conference_node_capacity,
                    {
                        let cm = cm.clone();
                        move || cm.region()
                    },
                )
                .with_stage_share_percent(config.b2bua.conference_webinar_stage_share),
            );
            conference_placement = Some(Arc::clone(&placement));
            let conference_selector: Arc<dyn fcp_sip::ConferenceNodeSelector> = placement;
            info!(
                capacity = config.b2bua.conference_node_capacity,
                region = cm.region().as_deref().unwrap_or("-"),
                "Cluster-aware conference placement enabled"
            );
            Some((Arc::new(cm), call_registry, conference_selector))
        } else {
            warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            None
        }
    } else {
        None
    };

    // 4d. Create cluster parking store (if Redis is available and parking is enabled)
    #[cfg(feature = "storage-redis")]
    let cluster_parking: Option<Arc<dyn fcp_core::ClusterParkingStore>> =
        if let Some(ref redis) = redis_storage {
            let store = fcp_storage_redis::parking::RedisParkingStore::new(redis.clone());
            info!("Cluster parking store initialized (Redis)");
            Some(Arc::new(store) as Arc<dyn fcp_core::ClusterParkingStore>)
        } else {
            None
        };

    #[cfg(not(feature = "storage-redis"))]
    let cluster_parking: Option<Arc<dyn fcp_core::ClusterParkingStore>> = None;

    // 5. Create SIP components
    let dialog_manager = DialogManager::new();
    let subscription_manager = SubscriptionManager::new();

    // 6. Create shared TCP connection pool
    let tcp_pool = Arc::new(ConnectionPool::new());

    // Set up TCP response routing
    let (client_tx, client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx.clone()).await;

    // 7. Create transport dispatcher. Responses arriving on the
    // connections it opens — an INVITE sent over TLS answered on the same
    // stream, as an inter-node conference trunk's is — must reach the
    // inbound pipeline too; the dispatcher wires its TLS pool as well as
    // the shared TCP one.
    let dispatcher = create_transport_dispatcher(
        &config,
        Arc::clone(&tcp_pool),
        settings.section(|c: &CallManagerConfig| c.sip.tls_ca_path.clone()),
    )
    .await?;
    if let Some(ip) = unreachable_ip {
        dispatcher.advertise_to_siblings(ip);
    }
    dispatcher.set_inbound_tx(client_tx).await;

    // 8. Create transaction manager with shared pool
    let transaction_manager = TransactionManager::new_with_pool(dispatcher.clone(), tcp_pool);

    // 9. Create services
    let transaction_service = TransactionService::new(transaction_manager);
    let dialog_service = DialogService::new(dialog_manager);
    let _subscription_service = SubscriptionService::new(subscription_manager);

    let transaction_manager_ref = Arc::clone(transaction_service.manager());
    let dialog_manager_ref = Arc::clone(dialog_service.manager());

    // 10. The trunks this node routes by: the platform's, kept in the
    // database for the call manager (its file's `[[trunks]]` on its file
    // alone, `docs/CONFIGURATION_IN_DATABASE.md` C9a), and every tenant's,
    // read and kept current below (`docs/TENANT_TRUNKS.md` §4). The UAC
    // answers a carrier's 401/407 from the platform's as they are then.
    let trunk_set = Arc::new(
        fcp_sbc_core::TrunkSet::platform_only(config.trunks.clone()).for_node_kind("call-manager"),
    );
    let trunk_cred_provider: Option<Arc<TrunkCredentialProvider>> = Some(Arc::new(
        TrunkCredentialProvider::following(Arc::clone(&trunk_set)),
    ));

    // 11. Create UAC for outbound calls (B-leg)
    let dispatcher_for_flow = dispatcher.clone();
    let dispatcher_for_trace = dispatcher.clone();
    let uac = create_uac(
        &config,
        Arc::clone(&transaction_manager_ref),
        Arc::clone(&dialog_manager_ref),
        dispatcher,
        trunk_cred_provider,
    )
    .await?;

    // 12. If Redis event bus is configured, bridge local ↔ cluster events
    #[cfg(feature = "storage-redis")]
    let redis_event_publisher: Option<Arc<dyn EventPublisher>> = if config.events.use_redis {
        if let Some(ref redis) = redis_storage {
            let redis_bus = fcp_storage_redis::event_bus::RedisEventBus::new(
                redis.clone(),
                config.service.node_id.clone(),
            )
            .with_region(fcp_cluster::resolve_region(
                config.cluster.region.as_deref(),
            ));

            // Start subscriber: listens for remote events on Redis Pub/Sub,
            // filters self-published, and re-publishes to local InMemoryEventBus.
            let _sub_handle = redis_bus.start_subscriber(Arc::clone(&event_bus));

            info!("Redis event bus initialized (Pub/Sub + Streams)");
            Some(Arc::new(fcp_events::LocalAndCluster::new(
                Arc::clone(&event_bus),
                Arc::new(redis_bus),
            )) as Arc<dyn EventPublisher>)
        } else {
            warn!("events.use_redis = true but redis_url is not set; falling back to in-memory");
            None
        }
    } else {
        None
    };

    // Choose the event publisher: Redis if available, otherwise in-memory
    #[cfg(feature = "storage-redis")]
    let event_publisher: Arc<dyn EventPublisher> =
        redis_event_publisher.unwrap_or_else(|| Arc::clone(&event_bus) as Arc<dyn EventPublisher>);

    #[cfg(not(feature = "storage-redis"))]
    let event_publisher: Arc<dyn EventPublisher> =
        Arc::clone(&event_bus) as Arc<dyn EventPublisher>;

    info!("Event bus initialized");

    // 13. Create FcpRegistrar: always, switched by `[registrar] enabled`,
    // which is live (`docs/LIVE_SETTINGS.md` L2). Off, the node is a
    // session manager.
    let registrar = {
        let registrar = create_registrar(&config, &dyn_storage, Arc::clone(&event_publisher));
        registrar.set_enabled(config.registrar.enabled);
        if !config.registrar.enabled {
            info!("Registrar disabled (session-manager mode)");
        }
        Some(registrar)
    };

    // 13b. Trunk infrastructure (session-manager mode)
    //
    // The node routes by the trunks it reads from its own `[[trunks]]` — the
    // platform's — and by every tenant's, read from the database and kept
    // current as they change (`docs/TENANT_TRUNKS.md` §4). Either may be
    // empty at startup and filled later, so the provider always exists.
    let trunk_shutdown_tx: Option<tokio::sync::watch::Sender<bool>>;
    trunk_set.resolve_names().await;
    // What this node will carry, and what it refuses
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). The trunk set reads every
    // tenant on its refresh tick, so it is where the tenants' own limits
    // come from.
    let mut controller = fcp_sbc_core::AdmissionController::new(config.admission())
        .with_tenant_limits(Arc::clone(&trunk_set) as Arc<dyn fcp_sbc_core::TenantCallLimits>);
    // A tenant's limit is a contract with the platform, so where there is
    // a cluster it is counted across it: a lease per call in Redis, and
    // this node's own count if Redis cannot be read
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §7).
    #[cfg(feature = "storage-redis")]
    if config.cluster.enabled && config.cluster.lease_tenant_calls {
        if let Some(redis) = redis_storage.clone() {
            controller = controller.with_cluster_calls(Arc::new(
                fcp_sbc_core::admission::RedisCallLeases::new(shared_leases(
                    &lease_handles,
                    redis,
                    config.cluster.lease_ttl().as_secs(),
                )),
            ));
            info!("Tenant call limits are counted across the cluster");
        }
    }
    let admission = Arc::new(controller);
    // The lease's housekeeping: give back what has ended, push out what
    // is still up (§7).
    #[cfg(feature = "storage-redis")]
    {
        let admission = Arc::clone(&admission);
        let cluster = settings.section(|c: &CallManagerConfig| c.cluster.clone());
        tokio::spawn(async move {
            loop {
                // The tick as it is now (`cluster.lease_settle_secs` is live).
                tokio::time::sleep(cluster.get().lease_settle()).await;
                admission.settle_leases().await;
            }
        });
    }
    {
        let limits = config.admission();
        if limits.caps_anything() {
            info!(
                max_cps = limits.max_cps,
                max_concurrent_calls = limits.max_concurrent_calls,
                max_concurrent_registrations = limits.max_concurrent_registrations,
                max_register_cps_per_source = limits.max_register_cps_per_source,
                max_register_cps_per_aor = limits.max_register_cps_per_aor,
                "Admission limits in force"
            );
        }
    }
    let trunk_health_monitor = Arc::new(TrunkHealthMonitor::new(&config.trunks));
    let trunk_health: Option<Arc<TrunkHealthMonitor>> = Some(Arc::clone(&trunk_health_monitor));
    // A trunk's channels and calls per second are its carrier's: its
    // inbound and outbound calls count against the same limits, released
    // when each call ends (`docs/TENANT_TRUNKS.md` §7).
    let trunk_cps = Arc::new(fcp_sbc_core::TrunkCps::new(Arc::clone(&trunk_set)));
    let mut trunk_counter =
        fcp_sbc_core::TrunkCalls::new(Arc::clone(&trunk_health_monitor), Arc::clone(&trunk_cps));
    // The carrier sold its channels to the platform, not to this node, so
    // where there is a cluster they are counted across it
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §7).
    #[cfg(feature = "storage-redis")]
    if config.cluster.enabled && config.cluster.lease_trunk_channels {
        if let Some(redis) = redis_storage.clone() {
            trunk_counter = trunk_counter.with_cluster(Arc::new(
                fcp_sbc_core::trunk_calls::RedisTrunkChannels::new(shared_leases(
                    &lease_handles,
                    redis,
                    config.cluster.lease_ttl().as_secs(),
                )),
            ));
            info!("Trunk channels are counted across the cluster");
        }
    }
    let trunk_calls = Arc::new(trunk_counter);
    // The trunk leases' housekeeping, beside the tenants' (§7).
    #[cfg(feature = "storage-redis")]
    {
        let trunk_calls = Arc::clone(&trunk_calls);
        let cluster = settings.section(|c: &CallManagerConfig| c.cluster.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(cluster.get().lease_settle()).await;
                trunk_calls.settle_leases().await;
            }
        });
    }
    // What this node's bindings are doing, for the registration task and
    // for what the node answers about its trunks (`docs/TENANT_TRUNKS.md`
    // §9).
    let trunk_registrar = Arc::new(TrunkRegistrar::new());
    let tenant_rules = Arc::new(fcp_policy::TenantRuleSet::new());
    let preview_router: Option<Arc<TrunkRouter>>;
    let outbound_route_provider: Option<Arc<dyn fcp_sip::OutboundRouteProvider>> = {
        let cps: Arc<dyn CpsChecker> = trunk_cps.clone();
        let router = Arc::new(
            TrunkRouter::with_trunk_set(
                Arc::clone(&trunk_set),
                Arc::clone(&trunk_health_monitor),
                cps,
            )
            .without_call_counting(),
        );

        // Read the tenants' trunks now, and again whenever they change.
        fcp_sbc_core::spawn_trunk_refresh(
            Arc::clone(&trunk_set),
            Arc::clone(&dyn_storage),
            Arc::clone(&trunk_health_monitor),
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
            refresh_backstop.clone(),
        )
        .await;

        // And every tenant's routing rules, which may confine a call to a
        // trunk or refuse it (`docs/TENANT_TRUNKS.md` §12, phase 6b).
        fcp_sbc_core::spawn_routing_rule_refresh(
            Arc::clone(&tenant_rules),
            Arc::clone(&dyn_storage),
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
            refresh_backstop.clone(),
        )
        .await;

        // Say what this node sees of its trunks, so `/v1/trunks` can show
        // every node's view at once (`docs/TENANT_TRUNKS.md` §9).
        #[cfg(feature = "storage-redis")]
        if let Some(ref redis) = redis_storage {
            tokio::spawn(fcp_sbc_core::run_trunk_reporting(
                Arc::new(fcp_cluster::TrunkRegistry::new(
                    redis.clone(),
                    config.service.node_id.clone(),
                )),
                Arc::clone(&trunk_set),
                Arc::clone(&trunk_health_monitor),
                Some(Arc::clone(&trunk_registrar)),
                Duration::from_secs(10),
            ));
        }

        // Probe every trunk the node routes by, the tenants' included
        tokio::spawn(fcp_sbc_core::run_health_probes(
            Arc::clone(&trunk_health_monitor),
            Arc::clone(&trunk_set),
            Arc::clone(&uac),
            fcp_sbc_core::HealthAnnouncer::new(
                Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
                config.service.node_id.clone(),
            ),
        ));

        // Keep the REGISTER bindings of every registering trunk this node
        // routes by — its own and the tenants' — one node to a trunk
        // (`docs/TENANT_TRUNKS.md` §8). The task runs whatever the node
        // starts with: a tenant's trunk arrives after startup.
        {
            let (tx, rx) = tokio::sync::watch::channel(false);
            #[cfg(feature = "storage-redis")]
            let ownership: Arc<dyn fcp_sbc_core::TrunkOwnership> = match &_cluster_manager {
                Some((cm, _, _)) => Arc::new(fcp_sbc_core::ClusterOwnership::new(Arc::clone(cm))),
                None => Arc::new(fcp_sbc_core::AloneOnThisNode),
            };
            #[cfg(not(feature = "storage-redis"))]
            let ownership: Arc<dyn fcp_sbc_core::TrunkOwnership> =
                Arc::new(fcp_sbc_core::AloneOnThisNode);
            tokio::spawn(fcp_sbc_core::run_trunk_registration(
                fcp_sbc_core::TrunkRegistrationContext {
                    registrar: Arc::clone(&trunk_registrar),
                    trunks: Arc::clone(&trunk_set),
                    health: Arc::clone(&trunk_health_monitor),
                    uac: Arc::clone(&uac),
                    ownership,
                    events: Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>),
                    node_id: config.service.node_id.clone(),
                    registers_link: true,
                },
                rx,
            ));
            trunk_shutdown_tx = Some(tx);
        }

        let platform = trunk_set.platform();
        if platform.is_empty() && trunk_set.tenant_count() == 0 {
            warn!(
                "No trunks: neither the platform's nor any tenant's. Calls that need a \
                 carrier, emergency calls included, have no route"
            );
        } else {
            info!(
                platform_trunks = platform.len(),
                tenants_with_trunks = trunk_set.tenant_count(),
                "Trunk routing enabled"
            );
        }
        if !platform.is_empty() && !platform.iter().any(|t| t.enabled && t.emergency_capable) {
            warn!(
                "No enabled platform trunk is emergency_capable: emergency calls with no \
                 emergency-capable trunk of their tenant's take the ordinary route \
                 (docs/E911.md)"
            );
        }
        preview_router = Some(Arc::clone(&router));
        Some(router as Arc<dyn fcp_sip::OutboundRouteProvider>)
    };

    // 13. Create routing service (if configured): the file's policies over
    // the database's users (`docs/PRODUCTION_STACK.md` phase 5).
    let routing_service = match build_routing(&config, &dyn_storage).await {
        Ok(service) => service,
        Err(e) => {
            warn!(error = %format!("{e:#}"), "Failed to load routing rules, routing disabled");
            None
        }
    };

    // 14. Create media manager
    let media_manager = create_media_manager(&config).await?;
    // New calls take ports from `[media] rtp_port_start`..`rtp_port_end`
    // as they are now (`docs/LIVE_SETTINGS.md` L5).
    fcp_settings::client::follow_rtp_range(
        settings.section(|c: &CallManagerConfig| (c.media.rtp_port_start, c.media.rtp_port_end)),
        {
            let pools: Vec<_> = media_manager.port_pool().into_iter().collect();
            move |start, end| {
                let pools = pools.clone();
                async move { fcp_settings::client::set_pool_range(&pools, start, end).await }
            }
        },
    );

    // 15. Create CallManager for B2BUA functionality (with event publishing)
    let mut call_manager_inner = fcp_sip::CallManager::with_storage_and_events(
        Arc::clone(&dyn_storage),
        Arc::clone(&event_publisher),
    );
    call_manager_inner.set_node_id(&config.service.node_id);
    call_manager_inner.set_region(
        config
            .cluster
            .region
            .clone()
            .or_else(|| std::env::var("FCP_REGION").ok()),
    );

    // 15b. The CDR pipeline's node side (docs/CDR_PIPELINE.md §4.1): every
    // finished call's record spools locally, and ships to the in-process
    // processor that rates and stores it, or with `[cdr] sink = "stream"`
    // to the Redis stream the processor in fcp-jobs consumes.
    let cdr_writer = {
        let billing = call_manager_inner
            .billing()
            .cloned()
            .context("call manager has no billing engine")?;
        let processor = Arc::new(fcp_sip::CallManager::processor(
            &dyn_storage,
            &billing,
            Some(Arc::clone(&event_publisher)),
        ));
        #[cfg(feature = "storage-redis")]
        let stream: Option<Arc<dyn fcp_cdr::sink::Sink>> = redis_storage.as_ref().map(|redis| {
            Arc::new(fcp_storage_redis::cdr_stream::RedisCdrStream::new(
                redis.clone(),
                config.service.node_id.clone(),
                Duration::from_secs(24 * 3600),
            )) as Arc<dyn fcp_cdr::sink::Sink>
        });
        #[cfg(not(feature = "storage-redis"))]
        let stream: Option<Arc<dyn fcp_cdr::sink::Sink>> = None;
        fcp_cdr::start_node(&config.cdr, Some(processor), stream)
            .context("Failed to start the CDR spool")?
    };
    call_manager_inner.set_cdr_writer(cdr_writer.clone());
    // `[cdr]` is live (`docs/LIVE_SETTINGS.md` L2).
    fcp_settings::client::follow_cdr(
        settings.section(|c: &CallManagerConfig| c.cdr.clone()),
        cdr_writer.clone(),
    );
    // Calls with a supervisor (docs/ENTERPRISE_CALLING.md §3.11), built once
    // the call manager is shared; a call that ends lets its supervisor go.
    let supervisions_slot: Arc<std::sync::OnceLock<Arc<fcp_sip::supervision::Supervisions>>> =
        Arc::new(std::sync::OnceLock::new());
    {
        let trunk_calls = Arc::clone(&trunk_calls);
        let admission = Arc::clone(&admission);
        let supervisions = Arc::clone(&supervisions_slot);
        let builtin_flows = Arc::clone(&builtin_flows);
        call_manager_inner.set_on_ended(Arc::new(move |call_id| {
            if let Some(supervisions) = supervisions.get() {
                supervisions.ended(call_id);
            }
            // The call's own flows, named for it.
            let call = call_id.to_string();
            builtin_flows.release_where(|id| id.ends_with(&call));
            let id = call_id.to_string();
            fcp_sip::trunk_ingress::TrunkCallCounter::ended(&*trunk_calls, &id);
            // The place the call held on this node and against its tenant
            // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5).
            fcp_sip::admission::NodeAdmission::ended(&*admission, &id);
        }));
    }
    let call_manager = Arc::new(call_manager_inner);
    // The records of the calls this node carries, kept as they would be
    // written if it stopped now, so a node killed mid-call leaves them to
    // its next start rather than to nobody (`docs/DEEP_TESTING.md` D5).
    {
        let call_manager = Arc::downgrade(&call_manager);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(OPEN_RECORDS_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let Some(call_manager) = call_manager.upgrade() else {
                    return;
                };
                let _ = tokio::task::spawn_blocking(move || call_manager.keep_open_records()).await;
            }
        });
    }
    let supervisions = fcp_sip::supervision::Supervisions::new(
        Arc::clone(&call_manager),
        Arc::clone(&media_manager),
        Arc::clone(&uac),
        Some(Arc::clone(&dyn_storage)),
        registrar.clone(),
    );
    let _ = supervisions_slot.set(Arc::clone(&supervisions));

    // Each user's calls, for call waiting (docs/ENTERPRISE_CALLING.md
    // §3.4): leases in the cluster's Redis when there is a cluster, so a
    // call on another node counts; this node's own otherwise.
    let user_call_count: Arc<dyn fcp_sip::user_calls::UserCallCount> = {
        #[cfg(feature = "storage-redis")]
        {
            match redis_storage.clone().filter(|_| config.cluster.enabled) {
                Some(redis) => {
                    info!("Users' calls are counted across the cluster");
                    Arc::new(RedisUserCalls(shared_leases(
                        &lease_handles,
                        redis,
                        config.cluster.lease_ttl().as_secs(),
                    )))
                }
                None => Arc::new(fcp_sip::user_calls::LocalUserCalls::default()),
            }
        }
        #[cfg(not(feature = "storage-redis"))]
        {
            Arc::new(fcp_sip::user_calls::LocalUserCalls::default())
        }
    };
    let user_calls = fcp_sip::user_calls::UserCalls::new(user_call_count, &call_manager);
    // A node killed mid-call leaves its users' leases to lapse, so they
    // are short and refreshed often (`docs/DEEP_TESTING.md` D5).
    {
        let cluster = settings.section(|c: &CallManagerConfig| c.cluster.clone());
        user_calls.install(&call_manager, move || cluster.get().lease_refresh());
    }

    // Shared lines' appearances (docs/ENTERPRISE_CALLING.md §3.9): in the
    // cluster's Redis where there is a cluster, so every node's phones see
    // every node's calls; this node's own otherwise.
    let (sca, mwi_subs) = {
        let table: Arc<dyn fcp_sip::sca::AppearanceTable> = {
            #[cfg(feature = "storage-redis")]
            {
                match redis_storage.clone().filter(|_| config.cluster.enabled) {
                    Some(redis) => {
                        info!("Shared lines' appearances are kept across the cluster");
                        Arc::new(RedisLineAppearances(fcp_cluster::LineAppearances::new(
                            redis,
                        )))
                    }
                    None => Arc::new(fcp_sip::sca::LocalAppearances::default()),
                }
            }
            #[cfg(not(feature = "storage-redis"))]
            {
                Arc::new(fcp_sip::sca::LocalAppearances::default())
            }
        };
        let sip_address = fcp_core::transport::advertised_address(
            config
                .sip
                .udp_bind
                .parse()
                .unwrap_or_else(|_| "0.0.0.0:5060".parse().unwrap()),
            config.sip.local_ip.as_deref(),
        );
        let sca = fcp_sip::sca::Sca::new(
            table,
            Arc::clone(&dyn_storage),
            Arc::clone(&uac),
            registrar.clone(),
            config.service.node_id.clone(),
            sip_address.to_string(),
        );
        sca.install(&call_manager, config.cluster.lease_ttl());
        spawn_sca_listener(Arc::clone(&sca), Arc::clone(&event_bus));
        // The cluster's lifetimes and the Redis breaker, taken from the next
        // write and the next failure (`docs/LIVE_SETTINGS.md` L5).
        #[cfg(feature = "storage-redis")]
        {
            let mut cluster = settings.section(|c: &CallManagerConfig| c.cluster.clone());
            let sca = Arc::clone(&sca);
            let leases = Arc::clone(&lease_handles);
            let registry = _cluster_manager.as_ref().map(|(_, r, _)| r.clone());
            let breaker = redis_storage
                .as_ref()
                .and_then(|r| r.circuit_breaker().cloned());
            tokio::spawn(async move {
                while cluster.changed().await.is_ok() {
                    let now = cluster.get();
                    let ttl = now.lease_ttl();
                    if let Ok(held) = leases.lock() {
                        for l in held.iter() {
                            l.set_ttl(ttl.as_secs());
                        }
                    }
                    sca.set_call_lease(ttl);
                    if let Some(registry) = &registry {
                        registry.set_ttl(now.call_ttl_secs);
                    }
                    if let Some(breaker) = &breaker {
                        breaker.set(
                            now.redis_circuit_breaker_threshold,
                            Duration::from_secs(now.redis_circuit_breaker_cooldown_secs),
                        );
                    }
                }
            });
        }
        let mwi_subs = fcp_sip::mwi_subscriptions::MwiSubscriptions::new(
            Arc::clone(&dyn_storage),
            Arc::clone(&uac),
            registrar.clone(),
            sip_address.to_string(),
        );
        spawn_mwi_subscription_listener(Arc::clone(&mwi_subs), Arc::clone(&event_bus));
        if config.cluster.enabled && !config.events.use_redis {
            warn!(
                "[cluster] is on but [events] use_redis is off: a shared line's phones are \
                 shown only the calls of the node they watch through"
            );
        }
        (sca, mwi_subs)
    };

    // Hold music (docs/ENTERPRISE_CALLING.md §3.3): the built-in default in
    // `prompts_dir`, and the player driven by every change of a held leg.
    // Installed whatever `hold_music` says, and switched by it (live: L2).
    let hold_music = {
        let default_music = PathBuf::from(&config.media.prompts_dir).join("hold-music.wav");
        let default_music = match fcp_sip::hold_music::write_default_music(&default_music) {
            Ok(()) => Some(default_music),
            Err(e) => {
                warn!(path = %default_music.display(), error = %e, "The default hold music could not be written; holds without a tenant prompt are silent");
                None
            }
        };
        let music = fcp_sip::hold_music::HoldMusic::new(
            &call_manager,
            Arc::clone(&media_manager),
            Some(Arc::clone(&dyn_storage)),
            default_music,
        );
        music.set_enabled(config.media.hold_music);
        music.install(&call_manager);
        music
    };

    // 15a0. How many registrations this node holds, for the limit that
    // bounds them: bindings also expire on their own, so the count comes
    // from the store rather than from an atomic
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5).
    // The limit is live (`docs/CONFIGURATION_IN_DATABASE.md` C5), so the
    // task always runs and counts only while there is a limit.
    {
        let admission = Arc::clone(&admission);
        let store = Arc::clone(&dyn_storage);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                if admission.config_snapshot().max_concurrent_registrations == 0 {
                    continue;
                }
                match fcp_core::RegistrationStore::registration_count(&*store).await {
                    Ok(count) => admission.set_registration_count(count as u64),
                    Err(e) => {
                        warn!(error = %e, "Could not count registrations for the admission limit")
                    }
                }
            }
        });
    }

    // 15a. What this node is carrying and what it will carry, in the
    // heartbeat: placement elsewhere prefers the node with the most room
    // rather than the fewest calls, and the admin UI shows both
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A node that keeps no
    // limits publishes no capacity, and is placed on its calls as before.
    #[cfg(feature = "storage-redis")]
    if let Some((ref cm, _, _)) = _cluster_manager {
        let counter = cm.active_calls_counter();
        let cm = Arc::clone(cm);
        let call_mgr = Arc::clone(&call_manager);
        let admission = Arc::clone(&admission);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                interval.tick().await;
                // The limits as they are now: they are live.
                let limits = admission.config_snapshot();
                let publishes_capacity = limits.caps_capacity();
                counter.store(
                    call_mgr.active_call_count(),
                    std::sync::atomic::Ordering::Relaxed,
                );
                cm.set_capacity(publishes_capacity.then(|| fcp_cluster::NodeCapacity {
                    max_concurrent_calls: limits.max_concurrent_calls,
                    max_cps: limits.max_cps,
                    max_concurrent_registrations: limits.max_concurrent_registrations,
                    registrations: admission.concurrent_registrations() as u32,
                    cps: admission.current_cps() as u32,
                }));
            }
        });
        info!("Cluster active-call counter wired to CallManager");
    }

    // 16. Create PBX handler: always, switched by `[pbx] enabled`, which is
    // live (`docs/LIVE_SETTINGS.md` L2).
    let pbx_handler: Option<Arc<fcp_pbx::PbxHandler>> = {
        let handler = Arc::new(fcp_pbx::PbxHandler::with_default_tenant(
            config.pbx.clone(),
            config.service.default_tenant_id,
        ));
        // Every tenant's hunt and pickup groups, kept up to date
        // (`docs/CONFIGURATION_IN_DATABASE.md` C9c).
        pbx_groups::spawn(
            Arc::clone(&handler),
            Arc::clone(&dyn_storage),
            settings.section(|c: &CallManagerConfig| c.pbx.clone()),
            config.service.default_tenant_id,
        );
        info!(
            file_hunt_groups = config.pbx.hunt_groups.len(),
            file_pickup_groups = config.pbx.pickup_groups.len(),
            parking = config.pbx.parking.enabled,
            cmc = config.pbx.cmc.enabled,
            fac = config.pbx.fac.enabled,
            enabled = config.pbx.enabled,
            "PBX features"
        );
        Some(handler)
    };

    // 17. Create SipMessageHandler (wires all components together)
    let local_uri = create_local_uri(&config)?;
    let media_profile = media_profile(&config);
    let local_addr = config
        .sip
        .local_ip
        .clone()
        .or_else(|| config.media.public_ip.clone())
        .unwrap_or_else(|| derive_local_ip(&config.sip.udp_bind));
    let default_tenant_id = config.service.default_tenant_id;
    // The queue system is made whatever `[queue] enabled` says, which is
    // live: off, it takes no calls and publishes nothing
    // (`docs/LIVE_SETTINGS.md` L2).
    let effective_queue_runtime = {
        // The database's queues join at the next sync when it cannot be
        // read now; the file's run from the start.
        Some(
            match queue_runtime_config::build_effective_queue_runtime(
                &config.queue,
                &dyn_storage,
                default_tenant_id,
            )
            .await
            {
                Ok(runtime) => runtime,
                Err(e) if !database_answers(&dyn_storage).await => {
                    warn!(error = %format!("{e:#}"),
                        "Queues: the database's are taken once it answers; the file's for now");
                    queue_runtime_config::file_queue_runtime(&config.queue, default_tenant_id)?
                }
                Err(e) if config.queue.enabled => return Err(e),
                Err(e) => {
                    warn!(error = %format!("{e:#}"),
                        "Queues are off, and their configuration is refused: fix it before turning them on");
                    (config.queue.clone(), Vec::new())
                }
            },
        )
    };
    let effective_queue_config = effective_queue_runtime
        .as_ref()
        .map(|(queue_config, _)| queue_config.clone())
        .unwrap_or_else(|| config.queue.clone());

    // 17a. Create QueueManager and QueueCallHandler (if queue system is enabled)
    let queue_manager: Option<Arc<fcp_queue::QueueManager>> = {
        let (queue_config, queue_definitions) = effective_queue_runtime
            .clone()
            .unwrap_or_else(|| (config.queue.clone(), Vec::new()));
        let mut qm = fcp_queue::QueueManager::new(
            queue_config.clone(),
            Some(Arc::clone(&event_publisher)),
            default_tenant_id,
        );

        qm.sync_queue_definitions(queue_definitions, queue_config.clone())?;

        // Set up queue persistence and restore agents
        let queue_store: Arc<dyn fcp_core::storage::QueueStore> = Arc::clone(&dyn_storage) as _;
        qm.set_queue_store(Arc::clone(&queue_store));

        let qm = Arc::new(qm);

        // Restore agent state from storage, each tenant with queues here
        let tenants = qm
            .list_queues()
            .into_iter()
            .map(|queue| queue.tenant_id)
            .collect::<std::collections::HashSet<_>>();
        let mut unrestored = Vec::new();
        for tenant_id in tenants {
            match qm.restore_agents(queue_store.as_ref(), &tenant_id).await {
                Ok(count) if count > 0 => {
                    info!(restored = count, tenant_id = %tenant_id, "Restored agent state from storage");
                }
                Ok(_) => {}
                Err(e) => {
                    warn!(error = %e, tenant_id = %tenant_id, "Failed to restore agent state from storage");
                    unrestored.push(tenant_id);
                }
            }
        }
        // The database away at start: restored once it answers.
        if !unrestored.is_empty() {
            let (qm, store, queue_store) = (
                Arc::clone(&qm),
                Arc::clone(&dyn_storage),
                Arc::clone(&queue_store),
            );
            tokio::spawn(async move {
                wait_for_database(&store).await;
                for tenant_id in unrestored {
                    match qm.restore_agents(queue_store.as_ref(), &tenant_id).await {
                        Ok(count) => info!(restored = count, tenant_id = %tenant_id,
                            "Restored agent state once the database answered"),
                        Err(e) => warn!(error = %e, tenant_id = %tenant_id,
                            "Failed to restore agent state from storage"),
                    }
                }
            });
        }

        Some(qm)
    };

    // Start queue stats publisher (for wallboard WebSocket consumers)
    if let Some(ref qm) = queue_manager {
        qm.start_stats_publisher(default_tenant_id);
        info!(
            interval_secs = config.queue.stats_publish_interval_secs,
            "Queue stats publisher started"
        );
    }

    let queue_call_handler: Option<Arc<queue_handler::QueueCallHandler>> = if let Some(ref qm) =
        queue_manager
    {
        // The queue's legs take their ports from the media sessions' own
        // pool. A second pool over the same range handed out ports the
        // sessions held: both binds succeed under SO_REUSEADDR, and a
        // packet for that port reaches whichever socket the kernel picks
        // — a queue call's announcement or audio going astray at random.
        let queue_port_pool = match media_manager.port_pool() {
            Some(pool) => pool,
            None => {
                warn!("The media backend has no port pool on this node; the queue allocates from the media range on its own");
                let port_pool_config = forge_rtp::PortPoolConfig::new(
                    config.media.rtp_port_start,
                    config.media.rtp_port_end,
                )
                .context("Invalid RTP port pool configuration for queue handler")?;
                Arc::new(forge_rtp::PortPool::new(port_pool_config))
            }
        };
        let handler = queue_handler::QueueCallHandler::new(
            Arc::clone(qm),
            effective_queue_config.clone(),
            default_tenant_id,
            local_uri.as_str().to_string(),
            local_addr.clone(),
            queue_port_pool,
            Arc::clone(&event_publisher),
            Arc::clone(&uac),
            Arc::clone(&dyn_storage),
            cdr_writer.clone(),
            config.service.node_id.clone(),
            Arc::clone(&call_manager),
        )
        .with_tts_service(media_manager.tts_slot().clone());
        // A queue with no music of its own plays the node's hold music.
        let default_music = PathBuf::from(&config.media.prompts_dir).join("hold-music.wav");
        let handler = match fcp_sip::hold_music::write_default_music(&default_music) {
            Ok(()) => handler.with_default_moh(Some(&default_music)),
            Err(e) => {
                warn!(path = %default_music.display(), error = %e, "The default hold music could not be written; queues without music of their own are silent");
                handler
            }
        };
        info!(
            queues = config.queue.queues.len(),
            enabled = config.queue.enabled,
            "Queue/ACD handler"
        );
        Some(Arc::new(handler))
    } else {
        None
    };
    let queue_handler: Option<Arc<dyn fcp_sip::queue::QueueHandler>> = queue_call_handler
        .as_ref()
        .map(|h| Arc::clone(h) as Arc<dyn fcp_sip::queue::QueueHandler>);
    if !config.queue.enabled {
        // Queues on the admin API that this node does not answer.
        let mut configured = 0usize;
        if let Ok(tenants) =
            fcp_core::storage::TenantStore::list_tenants(dyn_storage.as_ref()).await
        {
            for tenant in tenants.iter().map(|t| t.id).chain([default_tenant_id]) {
                configured += fcp_core::storage::QueueConfigStore::list_queue_configs(
                    dyn_storage.as_ref(),
                    &tenant,
                )
                .await
                .map(|q| q.len())
                .unwrap_or(0);
            }
        }
        if configured > 0 {
            warn!(
                queues = configured,
                "Queues are configured on the admin API but [queue] enabled is false: \
                 calls to them are not answered here until it is turned on"
            );
        }
    }
    // Queues made, changed or removed on the admin API take effect here
    // without a signal (`docs/DEEP_TESTING.md` D8).
    if let Some(qm) = queue_manager.clone() {
        let qh = queue_call_handler.clone();
        let mut queue_settings = settings.section(|c: &CallManagerConfig| c.queue.clone());
        let queue_file = config_path.clone();
        let storage = Arc::clone(&dyn_storage);
        tokio::spawn(async move {
            loop {
                // The queue settings as they are now, with the file's
                // queues (`docs/CONFIGURATION_IN_DATABASE.md` C5): the
                // queue manager takes its globals from them, at once when
                // they change.
                let every = Duration::from_secs(queue_settings.get().store_sync_secs.max(1));
                tokio::select! {
                    _ = tokio::time::sleep(every) => {}
                    _ = queue_settings.changed() => {}
                }
                let base = queue_runtime_config::with_file_queues(
                    &queue_settings.get(),
                    queue_file.as_deref(),
                    queues_from_file,
                );
                if let Err(e) = queue_runtime_config::sync_from_store(
                    &qm,
                    qh.as_deref(),
                    &base,
                    &storage,
                    default_tenant_id,
                )
                .await
                {
                    warn!(error = %e, "Queues not brought up to date with the database");
                }
            }
        });
    }

    // 17b. Create PresenceManager: always, switched by `[presence]
    // enabled`, which is live (`docs/LIVE_SETTINGS.md` L2).
    let presence_manager: Option<fcp_presence::PresenceManager> = {
        let mut pm = fcp_presence::PresenceManager::new(
            config.presence.clone(),
            Some(Arc::clone(&event_publisher)),
        );
        info!(
            enabled = config.presence.enabled,
            "Presence service (in-memory)"
        );

        // Wire up Redis Pub/Sub for cross-node presence propagation
        #[cfg(feature = "storage-redis")]
        if let Some(ref _redis) = redis_storage {
            if let Some(ref redis_url) = config.storage.redis_url {
                match fcp_presence::redis_pubsub::RedisPresencePubSub::new(
                    redis_url,
                    Some(config.service.node_id.clone()),
                ) {
                    Ok(pubsub) => {
                        info!(
                            node_id = %pubsub.node_id(),
                            "Presence Redis Pub/Sub initialized"
                        );
                        pm.set_pubsub(std::sync::Arc::new(pubsub));
                        match pm.run_pubsub_listener().await {
                            Ok(_handle) => info!("Presence Redis Pub/Sub listener started"),
                            Err(e) => {
                                warn!(error = %e, "Failed to start presence Pub/Sub listener")
                            }
                        }
                    }
                    Err(e) => warn!(error = %e, "Failed to initialize presence Redis Pub/Sub"),
                }
            }
        }

        Some(pm)
    };
    // People's presence as the admin announces it, laid on their addresses
    // (docs/PRESENCE.md §3): what phones watching them see, and whom queues
    // and hunt groups skip.
    let people_on_phones = presence_manager.as_ref().map(|pm| {
        Arc::new(fcp_sip::person_presence::PeopleOnPhones::new(
            pm.clone(),
            Arc::clone(&dyn_storage),
        ))
    });
    if let (Some(qm), Some(people)) = (&queue_manager, &people_on_phones) {
        qm.set_presence_checker(Arc::new(
            fcp_sip::presence_checker::PresenceCheckerAdapter::new(Arc::clone(people)),
        ));
        info!("Queue agent selection skips agents in do not disturb or on a call");
    }

    // 17c. Create SIP presence handler (if enabled)
    let concrete_presence_handler: Option<Arc<SipPresenceHandler>> =
        if let Some(ref pm) = presence_manager {
            let handler = SipPresenceHandler::new(
                pm.clone(),
                Arc::clone(&uac),
                default_tenant_id,
                config.presence.default_subscription_expiry_secs,
            )
            // Whose presence a request is about: its domain's tenant.
            .with_tenant_store(Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>)
            .with_identity(Arc::clone(&dyn_storage))
            .with_digest_uri_check(config.registrar.digest_uri_check);
            let handler = match &people_on_phones {
                Some(people) => handler.with_people(Arc::clone(people)),
                None => handler,
            };
            let handler = if config.registrar.auth_enabled {
                handler.with_digest_auth(
                    Arc::clone(&dyn_storage) as Arc<dyn fcp_core::CredentialStore>,
                    config.registrar.realm.clone(),
                )
            } else {
                handler
            };
            Some(Arc::new(handler))
        } else {
            None
        };
    let presence_handler: Option<Arc<dyn fcp_sip::presence::PresenceHandler>> =
        concrete_presence_handler
            .as_ref()
            .map(|h| Arc::clone(h) as Arc<dyn fcp_sip::presence::PresenceHandler>);

    // 17c. Create VoicemailService for *98 voicemail access
    let voicemail_service = {
        // A flow's Voicemail node records through this node's recorder,
        // which writes under `[media] recording_dir`: the message's path
        // must be the file the recorder wrote.
        let vm_config = VoicemailConfig {
            recordings_dir: std::path::PathBuf::from(&config.media.recording_dir),
            message_dirs: config
                .media
                .voicemail_recordings_dir
                .iter()
                .map(std::path::PathBuf::from)
                .collect(),
            greetings_dir: config
                .media
                .voicemail_greetings_dir
                .as_ref()
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| VoicemailConfig::default().greetings_dir),
            ..VoicemailConfig::default()
        };

        if let Err(e) = vm_config.validate() {
            warn!(error = %e, "voicemail recordings directory unusable: messages cannot be left here");
        }
        let service = VoicemailService::new(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::VoicemailStore>,
            Arc::clone(&media_manager),
            vm_config,
        );
        // Speech recognition read from the media manager at each message,
        // so a recognizer made again is taken (L2).
        Arc::new(service.with_stt_slot(media_manager.stt_slot().clone()))
    };

    // 17d. Create FlowCallHandler for IVR flows (*98 voicemail access, future IVR features)
    let flow_store: Arc<dyn fcp_flow::FlowStore> = builtin_flows.clone();
    let contact_uri = local_uri.clone();
    let mut flow_handler = FlowCallHandler::new(
        Arc::clone(&flow_store),
        Some(Arc::clone(&event_publisher)),
        Some(Arc::clone(&media_manager)),
    )
    .with_call_manager(Arc::clone(&call_manager))
    .with_transaction_manager(Arc::clone(&transaction_manager_ref))
    .with_dialog_manager(Arc::clone(&dialog_manager_ref))
    .with_uris(local_uri.clone(), contact_uri)
    .with_media_profile(
        MediaProfileBuilder::audio_only(),
        local_addr.clone(),
        config.media.rtp_port_start,
    )
    .with_voicemail_service(Arc::clone(&voicemail_service))
    .with_outbound_route_provider(outbound_route_provider.clone())
    .with_dispatcher(dispatcher_for_flow as Arc<dyn sip_transaction::TransportDispatcher>);

    // Wire registrar for Dial node extension resolution (direct to device, bypassing B2BUA loop)
    if let Some(ref reg) = registrar {
        flow_handler = flow_handler.with_registrar(Arc::clone(reg));
    }

    // Wire storage for extension → phone number → device → registrar resolution chain
    flow_handler = flow_handler.with_storage(Arc::clone(&dyn_storage));
    // A Queue node dials its caller into the node's queue.
    if let Some(ref queues) = queue_handler {
        flow_handler = flow_handler.with_queue_handler(Arc::clone(queues));
    }

    // Hoteling (docs/ENTERPRISE_CALLING.md §3.8): `*88` runs its login in
    // a flow, `*89` and the sweep end sessions here, and a phone is told
    // to re-read its configuration whoever ended its session.
    let hoteling = {
        let mut hoteling = fcp_sip::hoteling::Hoteling::new(Arc::clone(&dyn_storage))
            .with_events(Arc::clone(&event_publisher));
        if let Some(ref reg) = registrar {
            hoteling = hoteling.with_phones(Arc::clone(reg), Arc::clone(&uac));
        }
        Arc::new(hoteling)
    };
    flow_handler = flow_handler.with_hoteling(Arc::clone(&hoteling));
    spawn_hoteling(
        Arc::clone(&hoteling),
        Arc::clone(&event_bus),
        settings.section(|c: &CallManagerConfig| c.pbx.hoteling_sweep_secs),
    );

    // Wire shared TTS service to FlowEngine for Gather Say prompts and Say node pre-synthesis
    // (read at each node, so a service made again is taken: L2).
    flow_handler = flow_handler.with_tts_slot(media_manager.tts_slot().clone());
    if let Some(tts) = media_manager.tts_service() {
        info!("Shared TTS service wired to FlowEngine for Gather/Say nodes");
        fcp_sip::emergency::warm_test_opening(&tts);
    }

    // 17e. Create PromptService for system prompt resolution (WAV file → TTS fallback)
    let flow_handler = if let Some(prompt_store) = dyn_storage.prompt_store() {
        let prompt_service = Arc::new(fcp_core::PromptService::new(
            Arc::clone(prompt_store),
            "en-US",
        ));

        // Seed system prompts at startup: the platform's, for every tenant
        let system_prompts = vec![
            ("vm_enter_pin", "PIN entry prompt", "Enter your pin, followed by pound."),
            ("vm_incorrect_pin", "Wrong PIN", "Incorrect pin. Please try again."),
            ("vm_auth_failed", "Auth failure", "Authentication failed. Goodbye."),
            ("vm_locked", "Mailbox locked", "This mailbox is locked after too many incorrect pins. Please contact your administrator. Goodbye."),
            ("vm_post_message_menu", "Message controls", "Press 1 to replay. Press 2 to save. Press 3 to delete. Press 4 for next message. Press star for main menu."),
            ("vm_message_saved", "Confirmation", "Message saved."),
            ("vm_message_deleted", "Confirmation", "Message deleted."),
            ("vm_end_of_messages", "End of list", "End of messages."),
            ("vm_goodbye", "Goodbye", "Goodbye."),
        ];

        // Seeded now when the database answers, else once it does
        // (docs/CONFIGURATION_IN_DATABASE.md C9d2, the lazy store).
        let seed = {
            let prompt_store = Arc::clone(prompt_store);
            let prompt_service = Arc::clone(&prompt_service);
            let tts = media_manager.tts_service();
            let tts_voice = config.media.tts_voice.clone();
            let prompts_dir = PathBuf::from(&config.media.prompts_dir);
            async move {
                let mut seeded = 0u32;
                for (name, description, tts_text) in &system_prompts {
                    // Only create the prompt record if it doesn't already exist —
                    // re-seeding would overwrite the audio_path set by TTS pre-generation.
                    if let Ok(Some(_existing)) = prompt_store
                        .get_prompt_by_name_and_language(None, name, "en-US")
                        .await
                    {
                        continue;
                    }
                    let mut prompt = fcp_core::Prompt::system_tts(
                        *name,
                        fcp_core::PromptCategory::System,
                        "en-US",
                        *tts_text,
                    );
                    prompt.description = Some(description.to_string());
                    if let Err(e) = prompt_store.put_prompt(prompt).await {
                        warn!(name = name, error = %e, "Failed to seed system prompt");
                    }
                    seeded += 1;
                }
                if seeded > 0 {
                    info!(seeded, "Seeded new system prompts");
                }

                // Pre-generate TTS audio for system prompts that don't have audio files yet
                if let Some(tts) = tts {
                    if let Err(e) = pre_generate_prompt_audio(
                        &prompt_service,
                        &tts,
                        tts_voice.as_deref(),
                        &prompts_dir,
                        &system_prompts,
                    )
                    .await
                    {
                        warn!(error = %e, "Failed to pre-generate prompt audio (TTS will be used at call-time)");
                    }
                }
            }
        };
        if database_answers(&dyn_storage).await {
            seed.await;
        } else {
            let store = Arc::clone(&dyn_storage);
            tokio::spawn(async move {
                wait_for_database(&store).await;
                seed.await;
            });
        }

        flow_handler.with_prompt_service(prompt_service)
    } else {
        warn!("No prompt store configured — IVR will use TTS fallback only");
        flow_handler
    };

    // Wire flow trace store for persistent execution tracing
    let flow_handler = if let Some(trace_store) = dyn_storage.flow_trace_store() {
        info!("Flow execution tracing enabled (PostgreSQL-backed)");
        flow_handler.with_flow_trace_store(Arc::clone(trace_store))
    } else {
        flow_handler
    };

    // One recorder for the SIP handler, flows and the API: a call is recorded
    // once, through the tenant's consent step, whoever asks
    // (docs/COMPLIANCE_FOLLOWUPS.md §8.1).
    let call_recorder = Arc::new(fcp_sip::recording::CallRecorder::new(
        Arc::clone(&call_manager),
        Some(Arc::clone(&media_manager)),
        Some(Arc::clone(&dyn_storage)),
    ));
    let flow_handler = Arc::new(flow_handler.with_call_recorder(Arc::clone(&call_recorder)));

    // The header manipulation rules a trunk may name
    // (`docs/TENANT_TRUNKS.md` §6). The rules are this node's; which of
    // them run on a call is the trunk's to say.
    let header_rules = build_header_rules(&config, &trunk_set.header_rules());
    let call_signer = build_call_signer(&config);

    // The publisher's keys, for waking phone apps (docs/PUSH.md §2.3).
    // A key sealed at rest needs the key ring, in the database: one that
    // cannot be opened while the database is away is opened once it
    // answers, and push starts then (`deferred_push`).
    //
    // With the stored apps (C9e) read so far; the live wiring makes it again
    // when they change, and once more as it starts. A stored app that cannot
    // be made into a sender does not stop the node: it starts on its file's
    // `[push]`, as the live wiring keeps the sender it has.
    let mut deferred_push = None;
    let push_sender = match push_apps.effective(config.push.as_ref()) {
        Some(push) => match build_push_sender(&push, &dyn_storage).await {
            Ok(sender) => Some(sender),
            Err(e) if !database_answers(&dyn_storage).await => {
                warn!(error = %format!("{e:#}"),
                    "Push waits for the database: its keys are sealed with the key ring there");
                deferred_push = Some(push);
                None
            }
            Err(e) if !push_apps.rows().is_empty() => {
                warn!(error = %format!("{e:#}"),
                    "Push apps: the stored apps could not be used; pushing with the file's [push]");
                match &config.push {
                    Some(push) => Some(build_push_sender(push, &dyn_storage).await?),
                    None => None,
                }
            }
            Err(e) => return Err(e),
        },
        None => None,
    };

    // What reaches this node's SIP port (`docs/EDGE_SECURITY.md` §2.4),
    // kept to be told of a change (C5).
    let edge_guard = Arc::new(
        fcp_sip::edge::EdgeGuard::new(
            config.security.clone(),
            fcp_sip::emergency::TrustedEdges::parse(&config.e911.trusted_edges)?,
        )
        .with_access_rules(Arc::clone(&access_rules)),
    );
    let mut handler = SipMessageHandler::new(
        Arc::clone(&transaction_manager_ref),
        Arc::clone(&dialog_manager_ref),
        local_uri,
        media_profile,
        local_addr.clone(),
        config.media.rtp_port_start,
        registrar.as_ref().map(Arc::clone),
        routing_service.clone(), // routing service from config
        Arc::clone(&call_manager),
        Some(Arc::clone(&uac)),
        Some(Arc::clone(&dyn_storage)),
        Some(Arc::clone(&media_manager)),
        Some(fcp_core::config::MediaConfig {
            enabled: true,
            rtp_port_start: config.media.rtp_port_start,
            rtp_port_end: config.media.rtp_port_end,
            public_ip: config.media.public_ip.clone(),
            enable_recording: config.media.enable_recording,
            hold_music: config.media.hold_music,
            ..Default::default()
        }),
        Some(Arc::clone(&flow_handler)),
        config.b2bua.clone(),
        outbound_route_provider,
        pbx_handler.clone(),
        None, // No conference handler
        queue_handler,
        presence_handler.clone(),
        cluster_parking.clone(),
        config.service.node_id.clone(),
    )?
    .with_default_tenant_id(default_tenant_id)
    .with_push(push_sender.clone())
    .with_user_calls(Arc::clone(&user_calls))
    .with_hoteling(Arc::clone(&hoteling))
    .with_sca(Arc::clone(&sca))
    .with_mwi_subscriptions(Arc::clone(&mwi_subs))
    .with_supervisions(Arc::clone(&supervisions))
    .with_trusted_edges(fcp_sip::emergency::TrustedEdges::parse(
        &config.e911.trusted_edges,
    )?)
    // An emergency call is placed while the database is away, from what
    // each REGISTER left here (#326).
    .with_emergency_memory(fcp_sip::emergency_memory::EmergencyMemory::new())
    // What reaches this node's SIP port (`docs/EDGE_SECURITY.md` §2.4).
    // The edges trusted above carry other people's calls, so the
    // per-source call rate is not theirs to spend.
    .with_store_gate({
        let primary = Arc::clone(&primary_health);
        Arc::new(move || primary.is_up())
    })
    // A registration is a write; a standby at the primary's address
    // answers it with an error (`docs/DEEP_TESTING.md` D5c).
    .with_store_writable({
        let primary = Arc::clone(&primary_health);
        Arc::new(move || primary.is_writable())
    })
    .with_edge_guard(Arc::clone(&edge_guard))
    .with_client_address_vouching(config.e911.vouch_client_address)
    .with_header_rules(header_rules.clone())
    .with_inbound_trunks(Some(
        Arc::clone(&trunk_set) as Arc<dyn fcp_sip::trunk_ingress::InboundTrunks>
    ))
    .with_trunk_calls(Some(
        Arc::clone(&trunk_calls) as Arc<dyn fcp_sip::trunk_ingress::TrunkCallCounter>
    ))
    .with_admission(Some(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>
    ))
    .with_tenant_rules(Some(Arc::clone(&tenant_rules)))
    .with_call_signer(call_signer.clone())
    .with_call_recorder(Arc::clone(&call_recorder));
    #[cfg(feature = "storage-redis")]
    if let Some((cm, _, selector)) = &_cluster_manager {
        handler = handler.with_conference_node_selector(Arc::clone(selector));
        // A phone's flow on another node is reached through that node
        // (`docs/PUSH.md` §2.4).
        let members = Arc::clone(cm.members_map());
        handler = handler.with_node_sip_address(Arc::new(move |node: &str| {
            members.get(node).map(|m| m.sip_address)
        }));
    }

    // The longest a call may last (`[calls] max_call_duration_secs`, live).
    handler.set_max_call_duration(std::time::Duration::from_secs(
        config.calls.max_call_duration_secs,
    ));

    // Set up SIP trace channel for raw message capture to PostgreSQL
    let sip_trace_store: Option<Arc<dyn fcp_core::SipTraceStore>> =
        if let Some(store) = dyn_storage.sip_trace_store() {
            Some(Arc::clone(store))
        } else {
            None
        };
    let sip_trace_event_bus = Arc::clone(&event_bus) as Arc<dyn fcp_events::EventBus>;
    if sip_trace_store.is_some() {
        let (sip_trace_tx, mut sip_trace_rx) =
            tokio::sync::mpsc::channel::<fcp_core::SipTraceMessage>(2000);
        // Recorded as it crosses the wire (`fcp_sip::wire_trace`), this node
        // named by its advertised address and SIP port.
        let sip_port = config
            .sip
            .udp_bind
            .parse::<std::net::SocketAddr>()
            .map(|a| a.port())
            .unwrap_or(5060);
        let wire_trace = handler.set_sip_trace_tx(sip_trace_tx, format!("{local_addr}:{sip_port}"));
        dispatcher_for_trace.trace_to(wire_trace);

        let trace_store = sip_trace_store.clone().unwrap();
        let trace_event_bus = sip_trace_event_bus.clone();
        tokio::spawn(async move {
            let mut batch: Vec<fcp_core::SipTraceMessage> = Vec::with_capacity(50);
            let mut interval = tokio::time::interval(Duration::from_millis(100));
            loop {
                tokio::select! {
                    msg = sip_trace_rx.recv() => {
                        match msg {
                            Some(trace_msg) => {
                                // Publish real-time event
                                let event = fcp_events::types::PlatformEvent::Sip(
                                    fcp_events::types::SipTraceEvent::MessageCaptured {
                                        call_id: trace_msg.call_id.clone(),
                                        sip_call_id: trace_msg.sip_call_id.clone(),
                                        direction: trace_msg.direction.clone(),
                                        method_or_status: trace_msg.method_or_status.clone(),
                                        from_uri: trace_msg.from_uri.clone(),
                                        to_uri: trace_msg.to_uri.clone(),
                                        source_addr: trace_msg.source_addr.clone(),
                                        dest_addr: trace_msg.dest_addr.clone(),
                                        transport: trace_msg.transport.clone(),
                                        cseq: trace_msg.cseq.clone(),
                                        raw_message: trace_msg.raw_message.clone(),
                                        timestamp: trace_msg.timestamp,
                                        node_id: trace_msg.node_id.clone(),
                                    },
                                );
                                let _ = trace_event_bus.publish(event).await;

                                batch.push(trace_msg);
                                if batch.len() >= 50 {
                                    if let Err(e) = trace_store.insert_sip_traces_batch(&batch).await {
                                        tracing::warn!(error = %e, "Failed to insert SIP trace batch");
                                    }
                                    batch.clear();
                                }
                            }
                            None => {
                                // Channel closed — flush remaining
                                if !batch.is_empty() {
                                    let _ = trace_store.insert_sip_traces_batch(&batch).await;
                                }
                                break;
                            }
                        }
                    }
                    _ = interval.tick() => {
                        // Flush batch on timer
                        if !batch.is_empty() {
                            if let Err(e) = trace_store.insert_sip_traces_batch(&batch).await {
                                tracing::warn!(error = %e, "Failed to insert SIP trace batch");
                            }
                            batch.clear();
                        }
                    }
                }
            }
        });
        info!("SIP message tracing enabled — writing to PostgreSQL");
    }

    let handler = Arc::new(handler);
    handler.install_recording_hooks();
    // Hoteling tells phones behind NAT down their flows (#627).
    hoteling.set_flows(Arc::clone(handler.flow_registry()));
    // Push whose keys waited for the database: made once it answers.
    if let Some(file_push) = deferred_push {
        let (handler, store) = (Arc::clone(&handler), Arc::clone(&dyn_storage));
        let push_apps = Arc::clone(&push_apps);
        tokio::spawn(async move {
            wait_for_database(&store).await;
            // With the stored apps as they are by now, so this cannot undo
            // a sender the live wiring made from them.
            let push = push_apps.effective(Some(&file_push)).unwrap_or(file_push);
            match build_push_sender(&push, &store).await {
                Ok(sender) => {
                    handler.set_push(Some(sender));
                    info!("Push started: its keys opened once the database answered");
                }
                Err(e) => tracing::error!(error = %format!("{e:#}"), "Push could not be started"),
            }
        });
    }
    // A conference node that has gone leaves its callers on dead air:
    // move them to a node still up (`docs/DEEP_TESTING.md` D5b).
    if config.cluster.enabled {
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(CONFERENCE_RESCUE_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                handler.rescue_conference_calls().await;
            }
        });
    }
    // A woken app's REGISTER, on any node, reaches the call waiting for it
    // (docs/PUSH.md §2.2).
    // Always: an app stored at System › Push apps turns push on without a
    // restart.
    spawn_push_wake_listener(Arc::clone(&handler), Arc::clone(&event_bus));

    // Leaving service without dropping calls
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): the same sequence whether
    // it starts at `POST /drain` or at SIGTERM.
    #[cfg(feature = "storage-redis")]
    let announcer = fcp_sbc_core::ClusterAnnouncer::maybe(
        _cluster_manager.as_ref().map(|(cm, _, _)| Arc::clone(cm)),
    );
    #[cfg(not(feature = "storage-redis"))]
    let announcer: Option<Arc<dyn fcp_sip::drain::DrainAnnouncer>> = None;
    let drain_target = Arc::new(
        fcp_sip::drain::NodeCalls::new(Arc::clone(&handler), Arc::clone(&call_manager))
            .with_announcer(announcer),
    );
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        drain_target as Arc<dyn fcp_sip::drain::DrainTarget>,
        Arc::clone(&event_publisher),
        config.service.node_id.clone(),
        config.service.drain_wait_secs,
    ));

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let (load, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "call_manager")
                .region(fcp_cluster::resolve_region(
                    config.cluster.region.as_deref(),
                ))
                .member(config.cluster.enabled)
                .http(fcp_cluster::advertised_address(
                    config.http.bind_address,
                    config.sip.local_ip.as_deref(),
                ))
                .sip(&config.sip.udp_bind),
        )
        .membership_now({
            let membership = membership.clone();
            move || (*membership.get()).clone()
        })
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([
            ("recording_dir", config.media.recording_dir.clone()),
            ("prompts_dir", config.media.prompts_dir.clone()),
            ("tts_cache_dir", config.media.tts_cache_dir.clone()),
            (
                "voicemail_recordings_dir",
                config
                    .media
                    .voicemail_recordings_dir
                    .clone()
                    .unwrap_or_default(),
            ),
            (
                "voicemail_greetings_dir",
                config
                    .media
                    .voicemail_greetings_dir
                    .clone()
                    .unwrap_or_default(),
            ),
            (
                "cdr.spool_dir",
                config
                    .cdr
                    .spool_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ),
        ])
        // The cluster's sign-in security (docs/SIGN_IN_SECURITY.md).
        .auth_blocks(fcp_sip::auth_block::control)
        .check(fcp_cluster::Check::tenants(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>
        ))
        .load(move || {
            let drain = Arc::clone(&load);
            async move {
                std::collections::BTreeMap::from([(
                    "calls".to_string(),
                    drain.carrying().await as u64,
                )])
            }
        })
        .draining(move || leaving.is_draining())
        // The store's version each tick, and what this node applied
        // (`docs/CONFIGURATION_IN_DATABASE.md` §2.5).
        .settings(settings.beacon());
        // Failing while the node runs on its saved access rules (C9d2).
        let access = Arc::clone(&access_rules);
        beacon = beacon.check(fcp_cluster::Check::new("access_rules", false, move || {
            let access = Arc::clone(&access);
            async move { access.check() }
        }));
        if let Some(events) = &config.events.server_url {
            beacon = beacon.check(fcp_cluster::Check::health("events", events));
        }
        if let Some(tts) = &config.media.tts_remote_url {
            beacon = beacon.check(fcp_cluster::Check::health("tts", tts));
        }
        let handle = beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

    // 16. Create and start TransportListener
    let udp_bind: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;
    let tcp_bind: std::net::SocketAddr = config
        .sip
        .tcp_bind
        .parse()
        .context("Invalid TCP bind address")?;
    let ws_bind = config
        .sip
        .ws_bind
        .as_deref()
        .map(|bind| bind.parse().context("Invalid WS bind address"))
        .transpose()?;
    let wss_bind = config
        .sip
        .wss_bind
        .as_deref()
        .map(|bind| bind.parse().context("Invalid WSS bind address"))
        .transpose()?;

    // Parse TLS bind address and configure TLS if cert and key are provided
    #[cfg(feature = "tls")]
    let (tls_bind, tls_cert, tls_key) = {
        let tls_configured =
            config.sip.tls_cert_path.is_some() && config.sip.tls_key_path.is_some();
        if tls_configured {
            let sips_bind: std::net::SocketAddr = config
                .sip
                .sips_bind
                .parse()
                .context("Invalid SIPS bind address")?;
            info!(
                sips_bind = %sips_bind,
                cert = ?config.sip.tls_cert_path,
                key = ?config.sip.tls_key_path,
                "TLS/SIPS configuration enabled"
            );
            (
                Some(sips_bind),
                config.sip.tls_cert_path.clone(),
                config.sip.tls_key_path.clone(),
            )
        } else {
            (None, None, None)
        }
    };

    let listener_config = ListenerConfig {
        udp_bind: Some(udp_bind),
        tcp_bind: Some(tcp_bind),
        #[cfg(feature = "tls")]
        tls_bind,
        #[cfg(feature = "tls")]
        tls_cert,
        #[cfg(feature = "tls")]
        tls_key,
        #[cfg(feature = "tls")]
        tls_client_ca: None,
        #[cfg(feature = "tls")]
        tls_client_auth: None,
        ws_bind,
        wss_bind,
        // The listeners' identity follows `[sip] tls_cert_path` and
        // `tls_key_path`, and the files they name (L1).
        #[cfg(feature = "tls")]
        tls_source: Some({
            let sip = settings.section(|c: &CallManagerConfig| {
                (c.sip.tls_cert_path.clone(), c.sip.tls_key_path.clone())
            });
            fcp_sip::listener::TlsSource::new(move || {
                let (cert, key) = (*sip.get()).clone();
                fcp_sip::listener::TlsFiles {
                    cert,
                    key,
                    ..Default::default()
                }
            })
        }),
    };

    // What one source may send, and the peers that carry many parties'
    // traffic and are exempt (`docs/DEEP_TESTING.md` D2c).
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &CallManagerConfig| c.sip.max_messages_per_source),
    )?;
    // Checked here so a bad list stops the start; installed again by the
    // live settings when either list changes (C5).
    fcp_sip::emergency::TrustedEdges::parse(&config.sip.trusted_sources)
        .context("[sip] trusted_sources")?;
    let exemptions: Box<dyn Fn(&CallManagerConfig) + Send + Sync> = {
        let trunks = Arc::clone(&trunk_set);
        #[cfg(feature = "storage-redis")]
        let peers = _cluster_manager
            .as_ref()
            .map(|(cm, _, _)| cm.sip_peer_check());
        #[cfg(not(feature = "storage-redis"))]
        let peers: Option<fcp_sip::ingress::SourceCheck> = None;
        Box::new(move |c: &CallManagerConfig| {
            let mut exempt = fcp_sip::ingress::Exemptions::new();
            match fcp_sip::emergency::TrustedEdges::parse(&c.sip.trusted_sources) {
                Ok(edges) => exempt = exempt.networks("[sip] trusted_sources", edges),
                Err(e) => warn!(error = %e, "[sip] trusted_sources not applied"),
            }
            match fcp_sip::emergency::TrustedEdges::parse(&c.e911.trusted_edges) {
                Ok(edges) => exempt = exempt.networks("[e911] trusted_edges", edges),
                Err(e) => warn!(error = %e, "[e911] trusted_edges not applied"),
            }
            exempt = exempt
                .trunks(Arc::clone(&trunks) as Arc<dyn fcp_sip::trunk_ingress::InboundTrunks>);
            if let Some(peers) = &peers {
                exempt = exempt.check("cluster members", Arc::clone(peers));
            }
            exempt.install();
        })
    };
    exemptions(&config);
    // A source that keeps failing authentication is blocked
    // (`docs/EDGE_SECURITY.md` §2.8).
    fcp_sip::auth_block::install(
        config.sip.max_auth_failures_per_source,
        config.sip.auth_block_secs,
    );

    // Every live setting applied as it changes
    // (`docs/CONFIGURATION_IN_DATABASE.md` C5).
    live::spawn(
        settings.subscribe(),
        live::Parts {
            admission: Arc::clone(&admission),
            registrar: registrar.as_ref().map(Arc::clone),
            handler: Arc::clone(&handler),
            presence: presence_manager.clone(),
            presence_sip: concrete_presence_handler.as_ref().map(Arc::clone),
            pbx: pbx_handler.clone(),
            placement: conference_placement.clone(),
            edge_guard: Arc::clone(&edge_guard),
            drain: Arc::clone(&drain),
            storage: Arc::clone(&dyn_storage),
            trunk_set: Arc::clone(&trunk_set),
            push_apps: Arc::clone(&push_apps),
            exemptions,
            media: Arc::clone(&media_manager),
            hold_music: Arc::clone(&hold_music),
            refresh_backstop: refresh_backstop.clone(),
            replica: replica_health.clone(),
        },
    );

    let handler_dyn: Arc<dyn InboundMessageHandler> =
        Arc::clone(&handler) as Arc<dyn InboundMessageHandler>;
    let mut listener = TransportListener::new(listener_config, handler_dyn);
    listener
        .start()
        .await
        .context("Failed to start transport listeners")?;

    // 17. Spawn TCP response routing task
    let handler_clone = Arc::clone(&handler);
    let mut client_rx = client_rx;
    tokio::spawn(async move {
        while let Some(packet) = client_rx.recv().await {
            let txn_transport = match packet.transport() {
                SipTransportKind::Udp => SipTransactionTransportKind::Udp,
                SipTransportKind::Tcp => SipTransactionTransportKind::Tcp,
                SipTransportKind::Tls => SipTransactionTransportKind::Tls,
                SipTransportKind::Ws => SipTransactionTransportKind::Ws,
                SipTransportKind::Wss => SipTransactionTransportKind::Wss,
                SipTransportKind::Sctp => SipTransactionTransportKind::Sctp,
                SipTransportKind::TlsSctp => SipTransactionTransportKind::TlsSctp,
            };

            if let Err(e) = handler_clone
                .handle_inbound(
                    txn_transport,
                    packet.peer(),
                    packet.payload().clone(),
                    packet.stream().cloned(),
                    packet.peer_identity().cloned(),
                )
                .await
            {
                tracing::error!("Failed to handle outbound TCP response: {}", e);
            }
        }
    });

    // 18. Spawn HTTP health/status/calls server
    let app_state = Arc::new(health::AppState {
        call_manager: Arc::clone(&call_manager),
        storage: Arc::clone(&dyn_storage),
        replica: replica_health.clone(),
        primary: Arc::clone(&primary_health),
        realm: settings.section(|c: &CallManagerConfig| c.registrar.realm.clone()),
        default_tenant_id,
        media_manager: Arc::clone(&media_manager),
        queue_manager: queue_manager.clone(),
        queue_handler: queue_call_handler.clone(),
        presence_manager: presence_manager.clone(),
        event_bus: Arc::clone(&event_bus),
        start_time: Instant::now(),
        config_path: config_path.clone(),
        queues_from_file,
        queue_settings: settings.section(|c: &CallManagerConfig| c.queue.clone()),
        api_token: settings.section(|c: &CallManagerConfig| c.http.api_token.clone()),
        pbx_handler: pbx_handler.clone(),
        cluster_parking: cluster_parking.clone(),
        call_recorder: Arc::clone(&call_recorder),
        supervisions: Some(Arc::clone(&supervisions)),
        sip_handler: Some(Arc::clone(&handler)),
        trunks: config.trunks.clone(),
        trunk_health,
        trunk_set: Some(Arc::clone(&trunk_set)),
        trunk_registrar: Some(Arc::clone(&trunk_registrar)),
        trunk_router: preview_router.clone(),
        tenant_rules: Some(Arc::clone(&tenant_rules)),
        routing_service: handler.routing_slot().clone(),
        admission: Arc::clone(&admission),
        drain: Arc::clone(&drain),
        node_id: config.service.node_id.clone(),
        registration_cache: registrar
            .as_ref()
            .and_then(|r| r.registration_cache().cloned()),
        #[cfg(feature = "storage-redis")]
        cluster: _cluster_manager.as_ref().map(|(cm, _, _)| Arc::clone(cm)),
    });
    let http_bind = settings.section(|c: &CallManagerConfig| c.http.bind_address);
    tokio::spawn(async move {
        if let Err(e) = health::run_http_server(http_bind, app_state).await {
            tracing::error!(%e, "HTTP API server exited");
        }
    });

    // 19. Spawn registration cleanup task (doing nothing while the
    // registrar is off)
    if let Some(registrar) = registrar.clone() {
        let cleanup_storage: Arc<dyn fcp_core::RegistrationStore> = Arc::clone(&dyn_storage) as _;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                if !registrar.is_enabled() {
                    continue;
                }
                match cleanup_storage.cleanup_expired().await {
                    Ok(count) => {
                        if count > 0 {
                            info!(count, "Cleaned up expired registrations");
                        }
                    }
                    Err(e) => {
                        warn!(%e, "Failed to cleanup expired registrations");
                    }
                }
            }
        });
    }

    // 20. Spawn parking timeout monitor (if PBX parking is enabled)
    // (always running, and doing nothing while parking is off: the switch
    // is live, `docs/LIVE_SETTINGS.md` L2).
    if let Some(ref pbx) = pbx_handler {
        {
            let pbx_clone = Arc::clone(pbx);
            let handler_clone_park = Arc::clone(&handler);
            let call_manager_clone_park = Arc::clone(&call_manager);
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
                loop {
                    interval.tick().await;
                    if !pbx_clone.parking_manager().is_enabled() {
                        continue;
                    }
                    let expired = pbx_clone.parking_manager().expired_calls();
                    for parked in expired {
                        info!(
                            slot = %parked.slot,
                            call_id = %parked.call_id,
                            parker = %parked.parker_extension,
                            "Parked call expired, routing back to parker"
                        );
                        if let Err(e) = handler_clone_park
                            .route_expired_parked_call(&parked, &call_manager_clone_park)
                            .await
                        {
                            tracing::error!(
                                call_id = %parked.call_id,
                                error = %e,
                                "Failed to route expired parked call"
                            );
                            // Terminate the call on failure
                            let _ = call_manager_clone_park.terminate_call_with(
                                &parked.call_id,
                                fcp_sip::TerminationReason::system(
                                    fcp_sip::SystemCause::ParkExpired,
                                    format!("Park expiry routing failed: {}", e),
                                ),
                            );
                        }
                    }
                }
            });
            info!("Parking timeout monitor started (5s interval)");
        }
    }

    // 21. Spawn event forwarding task (if configured AND Redis is not active)
    // When Redis event bus is enabled, events flow via Pub/Sub + Streams.
    // HTTP forwarding is disabled to prevent duplicate event delivery.
    //
    // The events server and its token are live
    // (`docs/CONFIGURATION_IN_DATABASE.md` C5): the forwarder is started
    // again when either changes.
    let skip_http_forwarding = config.events.use_redis;
    if skip_http_forwarding {
        if config.events.server_url.is_some() {
            info!("HTTP event forwarding disabled (Redis event bus is active)");
        }
    } else {
        let events_node_id = config.service.node_id.clone();
        let forwarder_bus = Arc::clone(&event_bus);
        live::respawn(
            settings.section(|c: &CallManagerConfig| {
                (c.events.server_url.clone(), c.events.auth_token.clone())
            }),
            move |(url, token)| {
                let events_url = url.clone()?;
                let token = token.clone();
                let node_id = events_node_id.clone();
                let bus = Arc::clone(&forwarder_bus);
                info!(events_url = %events_url, "Event forwarding enabled");
                Some(tokio::spawn(async move {
                    if let Err(e) = run_event_forwarder(bus, &events_url, token, node_id).await {
                        tracing::error!(%e, "Event forwarder task failed");
                    }
                }))
            },
        );
    }

    // 21b. The platform's webhooks: the table's (no tenant) and the file's
    // `[events] webhooks` not moved, kept up to date
    // (`docs/CONFIGURATION_IN_DATABASE.md` C9f1).
    platform_webhooks::spawn(
        Arc::clone(&event_bus),
        Arc::clone(&dyn_storage),
        settings.section(|c: &CallManagerConfig| c.events.webhooks.clone()),
        settings.section(|c: &CallManagerConfig| c.trunk_routing.refresh_secs),
    );

    // 21c. Spawn dedicated queue webhook dispatcher (if configured in queue section)
    // (live: started again when `queue.webhook_url` changes).
    {
        let queue_bus = Arc::clone(&event_bus);
        live::respawn(
            settings.section(|c: &CallManagerConfig| c.queue.webhook_url.clone()),
            move |url| {
                let url = url.clone()?;
                let wh = config::WebhookConfig {
                    url: url.clone(),
                    event_types: vec!["queue".to_string()],
                    secret: None,
                };
                let bus = Arc::clone(&queue_bus);
                info!(url = %url, "Queue webhook dispatcher started");
                Some(tokio::spawn(async move {
                    if let Err(e) = run_webhook_dispatcher(bus, wh).await {
                        tracing::error!(%e, "Queue webhook dispatcher failed");
                    }
                }))
            },
        );
    }

    // 21d. Spawn presence event listener (if presence is enabled)
    if let Some(ref pm) = presence_manager {
        let pm_clone = pm.clone();
        let event_bus_clone = Arc::clone(&event_bus);
        let storage_for_presence = Arc::clone(&dyn_storage);
        tokio::spawn(async move {
            run_presence_listener(
                event_bus_clone,
                pm_clone,
                default_tenant_id,
                storage_for_presence,
            )
            .await;
        });
        info!("Presence event listener started");

        // Spawn watcher + PUBLISH + store cleanup task (with shutdown signal)
        let pm_cleanup = pm.clone();
        let ph_cleanup = presence_handler.as_ref().map(Arc::clone);
        let concrete_ph_cleanup = concrete_presence_handler.as_ref().map(Arc::clone);
        let mut cleanup_shutdown_rx = pm.shutdown_receiver();
        tokio::spawn(async move {
            let mut interval_dur = pm_cleanup.cleanup_interval();
            let mut interval = tokio::time::interval(interval_dur);
            // Shorter interval for retry queue processing (10s)
            let mut retry_interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        // `presence.cleanup_interval_secs` is live.
                        let now_every = pm_cleanup.cleanup_interval();
                        if now_every != interval_dur {
                            interval_dur = now_every;
                            interval = tokio::time::interval_at(
                                tokio::time::Instant::now() + interval_dur,
                                interval_dur,
                            );
                        }
                        let removed = pm_cleanup.cleanup_expired_watchers();
                        if !removed.is_empty() {
                            info!(count = removed.len(), "Cleaned up expired presence watchers");
                            // Send terminated NOTIFY to expired watchers
                            if let Some(ref ph) = ph_cleanup {
                                if let Err(e) = ph.send_terminated_notifies(&removed, "timeout").await {
                                    warn!(error = %e, "Failed to send terminated NOTIFYs for expired watchers");
                                }
                            }
                        }
                        // Check for PUBLISH expiry warnings before cleanup
                        pm_cleanup.check_publish_expiry_warnings().await;
                        // Clean up expired PUBLISH ESC entries (RFC 3903)
                        pm_cleanup.cleanup_expired_publishes().await;
                        // Clean up expired subscriptions from persistent store
                        pm_cleanup.cleanup_expired_subscriptions_from_store().await;
                    }
                    _ = retry_interval.tick() => {
                        // Process NOTIFY retry queue
                        if let Some(ref ph) = concrete_ph_cleanup {
                            ph.process_retry_queue().await;
                        }
                    }
                    _ = cleanup_shutdown_rx.changed() => {
                        info!("Presence cleanup task received shutdown signal");
                        break;
                    }
                }
            }
        });

        // Spawn presence NOTIFY dispatcher — sends NOTIFY to watchers on state changes
        if let Some(ref ph) = presence_handler {
            let ph_clone = Arc::clone(ph);
            let event_bus_notify = Arc::clone(&event_bus);
            let people = people_on_phones.clone();
            tokio::spawn(async move {
                run_presence_notifier(event_bus_notify, ph_clone, people).await;
            });
            info!("Presence NOTIFY dispatcher started");
        }
    }

    // 21e. Spawn ConfigChanged event listener for cache invalidation
    {
        let cached_creds = Arc::clone(&cached_creds);
        let cached_exts = Arc::clone(&cached_exts);
        let cached_devs = Arc::clone(&cached_devs);
        let event_bus_cache = Arc::clone(&event_bus);
        let registrations = registrar.clone();
        tokio::spawn(async move {
            run_cache_invalidation_listener(
                event_bus_cache,
                cached_creds,
                cached_exts,
                cached_devs,
                registrations,
            )
            .await;
        });
        info!("Cache invalidation listener started");
    }

    // 22. Publish SystemEvent::Started to announce this node
    {
        let started_event = fcp_events::PlatformEvent::System(fcp_events::SystemEvent::Started {
            node_id: config.service.node_id.clone(),
            timestamp: std::time::SystemTime::now(),
        });
        if let Err(e) = event_publisher.publish(started_event).await {
            warn!(%e, "Failed to publish SystemEvent::Started");
        } else {
            info!(node_id = %config.service.node_id, "Published SystemEvent::Started");
        }
    }

    // Log operating mode
    let platform_trunks = trunk_set.platform().len();
    if platform_trunks > 0 && !config.registrar.enabled {
        info!(
            trunks = platform_trunks,
            "Operating in session-manager mode"
        );
    } else if platform_trunks > 0 {
        info!(
            trunks = platform_trunks,
            "Operating in call-manager mode with trunks"
        );
    } else {
        info!("Operating in call-manager mode");
    }

    let tls_enabled = config.sip.tls_cert_path.is_some() && config.sip.tls_key_path.is_some();
    info!(
        udp = %config.sip.udp_bind,
        tcp = %config.sip.tcp_bind,
        sips = if tls_enabled { config.sip.sips_bind.as_str() } else { "disabled" },
        http = %config.http.bind_address,
        registrar = config.registrar.enabled,
        auth = config.registrar.auth_enabled,
        realm = %config.registrar.realm,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        trunks = platform_trunks,
        routing = config.routing.rules_file.is_some(),
        events_forwarding = config.events.server_url.is_some(),
        webhooks = config.events.webhooks.len(),
        pbx = config.pbx.enabled,
        "fcp-call-manager ready — listening for SIP messages"
    );

    // 21. Wait for shutdown signal (with SIGHUP for config reload)
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("Failed to register SIGTERM handler");
    let mut sighup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        .expect("Failed to register SIGHUP handler");

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Received SIGINT (Ctrl+C), initiating graceful shutdown...");
                break;
            }
            _ = sigterm.recv() => {
                info!("Received SIGTERM, initiating graceful shutdown...");
                write_heap_profile();
                break;
            }
            _ = sighup.recv() => {
                // The queues the file declares read again, under the queue
                // settings the store has now (C5).
                info!("Received SIGHUP, reloading queue configuration...");
                let queue = queue_runtime_config::with_file_queues(
                    &settings.current().queue,
                    config_path.as_deref(),
                    queues_from_file,
                );
                if let Some(ref qm) = queue_manager {
                    match queue_runtime_config::sync_from_store(
                        qm,
                        queue_call_handler.as_deref(),
                        &queue,
                        &dyn_storage,
                        default_tenant_id,
                    )
                    .await
                    {
                        Ok(_) => info!("Queue configuration reloaded successfully"),
                        Err(e) => {
                            warn!(error = %e, "Failed to reload the queue configuration")
                        }
                    }
                } else {
                    warn!("SIGHUP: the queue system is off ([queue] enabled = false)");
                }
            }
        }
    }

    // 21. Graceful shutdown
    //
    // Leave service first (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): tell
    // the cluster, stop taking calls, wait for the ones this node is
    // carrying, and end what is left with a BYE that says why. With
    // `drain_wait_secs = 0` — the default — this is what it always was:
    // the node stops where it stands.
    if drain.wait_secs() > 0 || drain.is_draining() {
        // Starting again takes over a drain that `POST /drain` began: its
        // background wait gives up, and the wait here is the one that ends
        // the calls. A second signal says the operator will not wait, and
        // ends what is left now with the same BYE and the same record.
        fcp_sip::drain::drain_for_shutdown(&drain).await;
    } else {
        // Nothing to wait for, but the cluster is still told, so nothing
        // places a call here in the seconds the shutdown takes.
        drain.start().await;
    }

    // Signal cluster manager to shutdown (removes heartbeat key)
    #[cfg(feature = "storage-redis")]
    if let Some((cm, _, _)) = &_cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    // Signal presence manager to shutdown (persists state, signals cleanup task)
    if let Some(ref pm) = presence_manager {
        pm.shutdown().await;
    }

    // Send terminated NOTIFYs to all presence watchers including winfo (RFC 3265 §3.2.4, reason=probation)
    if let (Some(ref pm), Some(ref ph)) = (&presence_manager, &presence_handler) {
        let all_watchers = pm.get_all_watchers_including_winfo();
        if !all_watchers.is_empty() {
            info!(
                count = all_watchers.len(),
                "Sending terminated NOTIFYs to presence watchers..."
            );
            if let Err(e) = ph
                .send_terminated_notifies(&all_watchers, "probation")
                .await
            {
                warn!(error = %e, "Failed to send some shutdown NOTIFYs");
            }
        }

        // Drain retry queue entries
        let retry_count = pm.retry_queue_len();
        if retry_count > 0 {
            info!(
                count = retry_count,
                "Draining NOTIFY retry queue on shutdown"
            );
        }
    }

    // Signal trunk registration task to de-register (if running)
    if let Some(tx) = trunk_shutdown_tx {
        let _ = tx.send(true);
        // Wait briefly for de-registration attempts
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    // The last calls' records leave before we do.
    if let Some(writer) = call_manager.cdr_writer() {
        writer.flush(Duration::from_secs(5)).await;
    }
    listener.stop().await?;
    info!("Shutdown complete");
    Ok(())
}

/// `[push]` made ready to send: a key or service account sealed with
/// encryption at rest (`enc:v1:…`) opened, a `*_file` read.
async fn build_push_sender(
    push: &fcp_core::push::PushConfig,
    storage: &Arc<fcp_core::DynStorage>,
) -> Result<Arc<fcp_push::PushSender>> {
    let open = |value: String| async move {
        match storage.encryption_store() {
            Some(encryption) if value.starts_with("enc:") => encryption.open_secret(&value).await,
            _ => Ok(value),
        }
    };
    let mut push = push.clone();
    for apns in &mut push.apns {
        if let Some(key) = apns.key.take() {
            apns.key = Some(open(key).await.context("[[push.apns]] key")?);
        }
    }
    for fcm in &mut push.fcm {
        if let Some(account) = fcm.service_account.take() {
            fcm.service_account = Some(
                open(account)
                    .await
                    .context("[[push.fcm]] service_account")?,
            );
        }
    }
    if let Some(relay) = &mut push.relay {
        if let Some(token) = relay.token.take() {
            relay.token = Some(open(token).await.context("[push.relay] token")?);
        }
    }
    let sender = fcp_push::PushSender::new(&push, &|v| Ok(v.to_string()))?;
    match &push.relay {
        Some(relay) => info!(
            providers = ?push.providers(),
            relay = %relay.url,
            "Phone apps are woken by push, through the site's link"
        ),
        None => info!(providers = ?push.providers(), "Phone apps are woken by push"),
    }
    Ok(Arc::new(sender))
}

/// The header manipulation rules a trunk may name
/// (`docs/TENANT_TRUNKS.md` §6): the platform's stored rules (`stored`,
/// `docs/CONFIGURATION_IN_DATABASE.md` C9d) and the file's of other names;
/// which of them run on a call is the trunk's to say. Made again when
/// `header_manipulation` or the stored rules change (C5).
pub(crate) fn build_header_rules(
    config: &CallManagerConfig,
    stored: &[fcp_sbc_core::hmr::HmrRule],
) -> Option<Arc<dyn fcp_sip::trunk_egress::TrunkHeaderRules>> {
    if config.header_manipulation.enabled {
        let rules = config.header_manipulation.with_stored(stored);
        match fcp_sbc_core::HeaderManipulationEngine::new(&rules, &config.trunks) {
            Ok(engine) => {
                info!(
                    rules = rules.rules.len(),
                    "Header manipulation rules loaded"
                );
                Some(Arc::new(engine) as Arc<dyn fcp_sip::trunk_egress::TrunkHeaderRules>)
            }
            Err(e) => {
                warn!(error = %e, "Header manipulation rules could not be compiled; none will run");
                None
            }
        }
    } else {
        None
    }
}

/// What signs the calls a trunk asks to have signed (RFC 8224). The key and
/// certificate are this node's; the trunk says which calls and at what
/// attestation (`docs/TENANT_TRUNKS.md` §6). Made again when `[stir_shaken]`
/// changes.
pub(crate) fn build_call_signer(
    config: &CallManagerConfig,
) -> Option<Arc<dyn fcp_sip::trunk_egress::TrunkCallSigner>> {
    // What signs the calls a trunk asks to have signed (RFC 8224). The key
    // and certificate are this node's; the trunk says which calls and at
    // what attestation (`docs/TENANT_TRUNKS.md` §6).
    if config.stir_shaken.enabled {
        match fcp_sbc_core::stir_shaken::StirSigner::new(&config.stir_shaken) {
            Ok(Some(signer)) => {
                info!("STIR/SHAKEN signing key loaded");
                Some(Arc::new(signer) as Arc<dyn fcp_sip::trunk_egress::TrunkCallSigner>)
            }
            Ok(None) => {
                info!("STIR/SHAKEN enabled with no signing key; calls go out unsigned");
                None
            }
            Err(e) => {
                warn!(error = %e, "STIR/SHAKEN signing key could not be loaded; calls go out unsigned");
                None
            }
        }
    } else {
        None
    }
}

/// Create the FcpRegistrar from configuration and storage.
fn create_registrar(
    config: &CallManagerConfig,
    storage: &Arc<fcp_core::DynStorage>,
    event_publisher: Arc<dyn fcp_events::EventPublisher>,
) -> Arc<fcp_sip::registrar::FcpRegistrar> {
    let registration_store: Arc<dyn fcp_core::RegistrationStore> = Arc::clone(storage) as _;
    // Always provide credential store so auth can be toggled at runtime
    let credential_store: Option<Arc<dyn fcp_core::CredentialStore>> =
        Some(Arc::clone(storage) as _);
    let realm = Some(config.registrar.realm.clone());

    // Inbound TLS and TCP connections outlast the longest registration,
    // and are pinged as `[sip] stream_keepalive_secs` says (#627).
    fcp_sip::flow::set_connection_lifetime(
        config.registrar.max_expires,
        config.sip.stream_keepalive_secs,
    );
    let registrar = fcp_sip::registrar::FcpRegistrar::with_events(
        registration_store,
        credential_store,
        realm,
        event_publisher,
        config.registrar.auth_enabled,
    )
    .with_tenant_store(Arc::clone(storage) as _)
    .with_default_tenant_id(config.service.default_tenant_id)
    // Devices' own credentials, and who a credential may register as
    // (docs/ENTERPRISE_CALLING.md §3.8).
    .with_identity(Arc::clone(storage))
    .with_auth_invites(config.registrar.auth_invites)
    // A digest signed for the Request-URI it arrives on (#307).
    .with_digest_uri_check(config.registrar.digest_uri_check)
    .with_expiry_limits(
        config.registrar.default_expires,
        config.registrar.min_expires,
        config.registrar.max_expires,
    )
    // Where the admin is, for the softphone (docs/SOFTPHONE.md §2.5).
    .with_provisioning_url(config.registrar.provisioning_url.clone())
    // Bindings name the node holding their flow (docs/PUSH.md §2.4).
    .with_node_id(config.service.node_id.clone());

    // Phone apps that can be woken (docs/PUSH.md §2.1).
    let registrar = match &config.push {
        Some(push) => {
            info!(
                providers = ?push.providers(),
                max_expires = push.max_expires(),
                "Push bindings accepted"
            );
            registrar.with_push(push.clone())
        }
        None => registrar,
    };

    // Add domain aliases if configured
    let registrar = if !config.registrar.domain_aliases.is_empty() {
        info!(
            aliases = ?config.registrar.domain_aliases,
            "Domain aliasing enabled for registration lookups"
        );
        registrar.with_domain_aliases(config.registrar.domain_aliases.clone())
    } else {
        registrar
    };

    // Registration lookups kept for a TTL (docs/MULTI_REGION_FOLLOWUPS.md
    // §2.1, phase 2); other nodes' writes arrive as registration events.
    let ttl = Duration::from_secs(config.registrar.cache_ttl_secs);
    if ttl.is_zero() {
        info!("Registration cache off: every lookup reads the store");
    } else {
        info!(
            ttl_secs = ttl.as_secs(),
            "Registration lookups cached; other nodes' changes arrive as events"
        );
        if !config.events.use_redis {
            warn!(
                "registration cache on without [events] use_redis: another node's \
                 REGISTER is seen here only when the TTL runs out"
            );
        }
    }
    Arc::new(registrar.with_registration_cache(ttl))
}

/// Create a transport dispatcher with shared TCP pool.
async fn create_transport_dispatcher(
    config: &CallManagerConfig,
    tcp_pool: Arc<ConnectionPool>,
    tls_ca_path: fcp_settings::client::Settings<Option<String>>,
) -> Result<Arc<fcp_sip::transport::RealTransportDispatcher>> {
    use fcp_sip::transport::RealTransportDispatcher;

    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    // Create UDP socket with SO_REUSEADDR
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
    .context("Failed to create UDP socket")?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&bind_addr.into())?;
    let std_socket: std::net::UdpSocket = socket.into();
    let udp_socket = tokio::net::UdpSocket::from_std(std_socket)?;

    let mut dispatcher =
        RealTransportDispatcher::new_with_pool(Some(Arc::new(udp_socket)), tcp_pool);

    // The TLS client for the connections this node opens — a TLS trunk,
    // a site's link to its cloud (`docs/HYBRID_CONTROL_PLANE.md` §3.6):
    // the system's roots, and `[sip] tls_ca_path` when set. Loaded whether
    // or not this node listens on TLS itself, and kept current with the
    // setting and the bundle's file (L1).
    #[cfg(feature = "tls")]
    match RealTransportDispatcher::reloading_tls_client_config("sip client", move || {
        fcp_sip::transport::TlsClientFiles {
            private_ca: (*tls_ca_path.get()).clone(),
            ..Default::default()
        }
    }) {
        Ok(tls_config) => {
            info!(
                private_ca = config.sip.tls_ca_path.is_some(),
                "TLS client configuration loaded for outbound SIPS connections"
            );
            dispatcher = dispatcher.with_reloading_tls_config(&tls_config);
        }
        Err(e) => {
            warn!(
                "Failed to load TLS client config: {}. Outbound TLS will not work.",
                e
            );
        }
    }

    Ok(Arc::new(dispatcher))
}

/// Create a UAC for outbound calls (B-leg).
///
/// If `credential_provider` is provided (from trunk config), the UAC will
/// automatically handle 401/407 digest challenges from upstream trunks.
async fn create_uac(
    config: &CallManagerConfig,
    transaction_manager: Arc<TransactionManager>,
    dialog_manager: Arc<DialogManager>,
    dispatcher: Arc<fcp_sip::transport::RealTransportDispatcher>,
    credential_provider: Option<Arc<TrunkCredentialProvider>>,
) -> Result<Arc<SipUserAgentClient>> {
    let local_uri = create_local_uri(config)?;

    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    let local_addr = if let Some(ref local_ip) = config.sip.local_ip {
        let port = if bind_addr.port() == 0 {
            5060
        } else {
            bind_addr.port()
        };
        format!("{}:{}", local_ip, port)
    } else {
        let port = if bind_addr.port() == 0 {
            5060
        } else {
            bind_addr.port()
        };
        format!("{}:{}", bind_addr.ip(), port)
    };

    let resolver = Arc::new(SipResolver::from_system().context("Failed to create DNS resolver")?);

    let mut builder = IntegratedUAC::builder();
    builder = builder
        .local_uri(local_uri.as_str())?
        .local_addr(&local_addr)?
        .via_advertised_addr(&local_addr)?
        .transaction_manager(transaction_manager)
        // The handler's dialogs: a B-leg's dialog is then the one the
        // handler removes when the call ends. A UAC with a store of its
        // own kept every B-leg it ever placed (#344).
        .dialog_manager(dialog_manager)
        .resolver(resolver)
        .dispatcher(dispatcher);

    if let Some(cred_provider) = credential_provider {
        builder = builder.credential_provider(cred_provider);
    }

    let integrated_uac = builder.build().context("Failed to build IntegratedUAC")?;

    // The queue and other features ring through this node itself; those
    // INVITEs carry its own-leg token (`fcp_sip::own_leg`).
    let own = fcp_sip::own_leg::OwnAddress::new(
        local_uri.host(),
        local_uri.port().unwrap_or(5060),
        config.sip.udp_bind.parse().ok(),
    );
    Ok(Arc::new(
        SipUserAgentClient::new(Arc::new(integrated_uac)).with_own_address(own),
    ))
}

/// Create a local SIP URI from configuration.
fn create_local_uri(config: &CallManagerConfig) -> Result<SipUri> {
    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    // Use explicit local_uri if configured
    if let Some(ref uri_str) = config.sip.local_uri {
        let uri = Uri::parse(uri_str).context("Failed to parse configured local_uri")?;
        return uri
            .as_sip()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Configured local_uri is not a SIP URI"));
    }

    // Build from local_ip or bind address
    let domain = if bind_addr.ip().is_unspecified() {
        config
            .sip
            .local_ip
            .as_ref()
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        bind_addr.ip().to_string()
    };

    let uri_str = if bind_addr.port() != 0 && bind_addr.port() != 5060 {
        format!("sip:call-manager@{}:{}", domain, bind_addr.port())
    } else {
        format!("sip:call-manager@{}", domain)
    };

    let uri = Uri::parse(&uri_str).context("Failed to parse local URI")?;
    uri.as_sip()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Not a SIP URI"))
}

/// `[calls] enable_sdp`: the node's own audio answer, or none.
pub(crate) fn media_profile(config: &CallManagerConfig) -> Option<MediaProfileBuilder> {
    config
        .calls
        .enable_sdp
        .then(MediaProfileBuilder::audio_only)
}

/// `[routing]`'s service: the file's policies over the database's users
/// (`docs/PRODUCTION_STACK.md` phase 5), or none without a file. Made at
/// startup and again when `rules_file` or `hot_reload` changes
/// (`docs/LIVE_SETTINGS.md` L2).
pub(crate) async fn build_routing(
    config: &CallManagerConfig,
    storage: &Arc<fcp_core::DynStorage>,
) -> Result<Option<Arc<RoutingService>>> {
    let Some(rules_file) = &config.routing.rules_file else {
        info!("No routing rules file configured, routing disabled");
        return Ok(None);
    };
    let store = YamlRoutingStore::new(PathBuf::from(rules_file), config.routing.hot_reload)
        .await
        .with_context(|| format!("routing rules from {rules_file}"))?;
    info!(rules_file = %rules_file, hot_reload = config.routing.hot_reload,
        "Routing service initialized: policies from the file, users from the database");
    let store = DatabaseRoutingStore::new(
        Arc::clone(storage) as Arc<dyn fcp_core::storage::CredentialStore>,
        Arc::new(store),
    );
    Ok(Some(Arc::new(RoutingService::new(Arc::new(store)))))
}

/// The shared TTS service `[media]` asks for: the shared `fcp-tts-server`
/// when `tts_remote_url` is set, else a local engine, else none. Made at
/// startup and again when those settings change (`docs/LIVE_SETTINGS.md`
/// L2).
pub(crate) async fn build_tts(
    config: &CallManagerConfig,
) -> Result<Option<Arc<fcp_media::TtsService>>> {
    // Prefer the shared fcp-tts service (Remote) when configured;
    // fall back to a local subprocess (Local) otherwise.
    let provider = if let Some(ref url) = config.media.tts_remote_url {
        fcp_media::TtsProviderConfig::Remote {
            url: url.clone(),
            auth_token: config.media.tts_remote_token.clone().unwrap_or_default(),
            provider: None,
            tenant_id: None,
        }
    } else if let Some(engine) = &config.media.tts_engine {
        fcp_media::TtsProviderConfig::Local {
            engine: engine.clone(),
            executable_path: config
                .media
                .tts_python
                .as_ref()
                .map(std::path::PathBuf::from),
            device: None,
        }
    } else {
        return Ok(None);
    };
    let svc = fcp_media::TtsService::new(fcp_media::TtsConfig {
        provider,
        cache_dir: std::path::PathBuf::from(&config.media.tts_cache_dir),
        cache_max_size_mb: 500,
        default_language: "en-US".to_string(),
        default_voice: config.media.tts_voice.clone(),
    })
    .await
    .context("the TTS service")?;
    info!(provider = %svc.provider_name(), "Shared TTS service created");
    Ok(Some(Arc::new(svc)))
}

/// The speech recognizer `[stt]` asks for, or none.
pub(crate) async fn build_stt(
    config: &CallManagerConfig,
) -> Result<Option<Arc<fcp_media::SttService>>> {
    match &config.stt {
        Some(stt) => Ok(Some(Arc::new(
            fcp_media::SttService::new(stt.clone())
                .await
                .context("speech recognition")?,
        ))),
        None => Ok(None),
    }
}

/// Create a media manager from configuration.
async fn create_media_manager(config: &CallManagerConfig) -> Result<Arc<fcp_media::MediaManager>> {
    // Create a single shared TTS service for the entire system.
    let tts_service = match build_tts(config).await {
        Ok(svc) => svc,
        Err(e) => {
            warn!(error = %format!("{e:#}"), "Failed to create TTS service — TTS will be unavailable");
            None
        }
    };

    let media_config = MediaConfig {
        backend: BackendType::Embedded,
        rtp_port_start: config.media.rtp_port_start,
        rtp_port_end: config.media.rtp_port_end,
        public_ip: config.media.public_ip.clone(),
        recording_dir: config.media.recording_dir.clone(),
        tts: None, // TTS config not needed — injecting shared service directly
        tts_service,
        stt: config.stt.clone(),
        ..Default::default()
    };

    let manager = fcp_media::MediaManager::new(media_config)
        .await
        .context("Failed to create media manager")?;
    // The node's codecs (`[media] codecs`, live).
    manager.set_allowed_codecs(config.media.codecs.clone());

    info!(
        backend = manager.backend_name(),
        tts_engine = ?config.media.tts_engine,
        rtp_ports = format!(
            "{}-{}",
            config.media.rtp_port_start, config.media.rtp_port_end
        ),
        "Media manager created"
    );

    Ok(Arc::new(manager))
}

/// Pre-generate TTS audio for system prompts that don't have audio files yet.
///
/// Uses the shared TtsService to synthesize audio for each prompt, saves
/// the WAV files to `prompts_dir`, and updates the prompt DB records with the
/// file path so that `PromptService::resolve()` can serve them without TTS.
async fn pre_generate_prompt_audio(
    prompt_service: &Arc<fcp_core::PromptService>,
    tts_service: &Arc<fcp_media::TtsService>,
    tts_voice: Option<&str>,
    prompts_dir: &std::path::Path,
    system_prompts: &[(&str, &str, &str)],
) -> Result<()> {
    // Check which prompts already have audio
    let mut need_generation = Vec::new();
    for (name, _desc, tts_text) in system_prompts {
        if let Ok(Some(_path)) = prompt_service.resolve(None, name, Some("en-US")).await {
            // Already has a valid audio file
            continue;
        }
        need_generation.push((*name, *tts_text));
    }

    if need_generation.is_empty() {
        info!("All system prompts already have audio files");
        return Ok(());
    }

    info!(
        count = need_generation.len(),
        "Pre-generating TTS audio for system prompts"
    );

    // Ensure prompts directory exists
    let tenant_dir = prompts_dir.join("system");
    tokio::fs::create_dir_all(&tenant_dir)
        .await
        .context("Failed to create prompts directory")?;

    let mut generated = 0u32;
    for (name, tts_text) in &need_generation {
        match tts_service
            .synthesize(tts_text, Some("en-US"), tts_voice)
            .await
        {
            Ok(cached_path) => {
                // Copy from TTS cache to permanent prompts directory
                let dest_path = tenant_dir.join(format!("{}.wav", name));
                if let Err(e) = tokio::fs::copy(&cached_path, &dest_path).await {
                    warn!(name = name, error = %e, "Failed to copy TTS audio to prompts dir");
                    continue;
                }

                let file_size = tokio::fs::metadata(&dest_path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0);

                // Update the prompt record with the audio path
                if let Err(e) = prompt_service
                    .cache_system_audio(name, "en-US", dest_path.clone(), file_size)
                    .await
                {
                    warn!(name = name, error = %e, "Failed to update prompt record with audio path");
                    continue;
                }

                info!(name = name, path = %dest_path.display(), "Generated prompt audio");
                generated += 1;
            }
            Err(e) => {
                warn!(name = name, error = %e, "Failed to synthesize prompt audio");
            }
        }
    }

    info!(
        generated = generated,
        total = need_generation.len(),
        "Prompt audio pre-generation complete"
    );
    Ok(())
}

/// Derive local IP from bind address string.
///
/// If the bind address is unspecified (0.0.0.0), falls back to auto-detection.
fn derive_local_ip(bind_addr: &str) -> String {
    if let Ok(addr) = bind_addr.parse::<std::net::SocketAddr>() {
        if !addr.ip().is_unspecified() {
            return addr.ip().to_string();
        }
    }
    auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
}

/// Auto-detect the local LAN IP by asking the OS which interface routes to the internet.
///
/// Opens a UDP socket to a well-known address (no actual traffic is sent) and checks
/// which local address the OS selected. This is the standard technique for determining
/// the machine's routable IP address.
fn auto_detect_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // connect() on a UDP socket doesn't send anything — it just sets the
    // default destination so the OS selects the appropriate source address.
    socket.connect("8.8.8.8:53").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_unspecified() || addr.ip().is_loopback() {
        return None;
    }
    Some(addr.ip().to_string())
}

/// Initialize tracing subscriber based on configuration.
fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// The command line's and environment's overrides (`FCP_CALL_MANAGER_*`):
/// pins, which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("sip.udp_bind", given(&cli.sip_bind))
        .set("sip.tcp_bind", given(&cli.sip_bind))
        .set("sip.local_ip", given(&cli.public_ip))
        .set("media.public_ip", given(&cli.public_ip))
        .set("sip.sips_bind", given(&cli.sips_bind))
        .set("sip.ws_bind", given(&cli.ws_bind))
        .set("sip.wss_bind", given(&cli.wss_bind))
        .set(
            "sip.tls_cert_path",
            cli.tls_cert.as_ref().map(|p| p.display().to_string()),
        )
        .set(
            "sip.tls_key_path",
            cli.tls_key.as_ref().map(|p| p.display().to_string()),
        )
        .set("storage.database_url", given(&cli.database_url))
        .set("http.api_token", given(&cli.api_token))
        .set("events.auth_token", given(&cli.events_auth_token))
        .set("media.tts_remote_token", given(&cli.tts_remote_token))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    if let Some(bind) = given(&cli.http_bind) {
        let addr: std::net::SocketAddr = bind
            .parse()
            .map_err(|e| anyhow::anyhow!("Invalid HTTP bind address '{}': {}", bind, e))?;
        pins.set("http.bind_address", Some(addr));
    }
    Ok(pins)
}

/// Run a webhook dispatcher task for a single webhook endpoint.
///
/// Subscribes to the event bus with an optional event-type filter and POSTs
/// matching events as JSON to the configured URL.
async fn run_webhook_dispatcher(
    event_bus: Arc<InMemoryEventBus>,
    webhook: config::WebhookConfig,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .context("Failed to create HTTP client for webhook dispatcher")?;

    // Build event filter from webhook config
    let filter = if webhook.event_types.is_empty() {
        EventFilter::new()
    } else {
        let types: Vec<EventType> = webhook
            .event_types
            .iter()
            .filter_map(|t| match t.to_lowercase().as_str() {
                "call" => Some(EventType::Call),
                "media" => Some(EventType::Media),
                "queue" => Some(EventType::Queue),
                "recording" => Some(EventType::Recording),
                "system" => Some(EventType::System),
                "user" => Some(EventType::User),
                "registration" => Some(EventType::Registration),
                "voicemail" => Some(EventType::Voicemail),
                "conference" => Some(EventType::Conference),
                "ivr" => Some(EventType::Ivr),
                "flow" => Some(EventType::Flow),
                other => {
                    warn!(event_type = %other, "Unknown webhook event type, ignoring");
                    None
                }
            })
            .collect();
        EventFilter::new().types(types)
    };

    let mut stream = event_bus
        .subscribe(filter.clone())
        .await
        .context("Failed to subscribe to event bus for webhook")?;

    let url = webhook.url.clone();
    let secret = webhook.secret.clone();
    info!(
        url = %url,
        event_types = ?webhook.event_types,
        has_secret = secret.is_some(),
        "Webhook dispatcher started"
    );

    loop {
        match stream.next().await {
            Some(event) => {
                let client = client.clone();
                let url = url.clone();
                let secret = secret.clone();
                tokio::spawn(async move {
                    let json_body = match serde_json::to_vec(&event) {
                        Ok(body) => body,
                        Err(e) => {
                            tracing::warn!(%e, "Failed to serialize event for webhook");
                            return;
                        }
                    };

                    let mut request = client.post(&url).header("Content-Type", "application/json");

                    // Signed like a tenant's webhook (docs/WEBHOOKS.md):
                    // `t=<unix>,v1=<hex>` over "<t>.<body>".
                    if let Some(ref secret) = secret {
                        let payload = String::from_utf8_lossy(&json_body);
                        let t = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        request = request.header(
                            fcp_webhooks::SIGNATURE_HEADER,
                            fcp_webhooks::signature_header(&[secret.as_str()], t, &payload),
                        );
                    }

                    match request.body(json_body).send().await {
                        Ok(resp) => {
                            if !resp.status().is_success() {
                                tracing::warn!(
                                    url = %url,
                                    status = %resp.status(),
                                    "Webhook received non-2xx response"
                                );
                            }
                        }
                        Err(e) => {
                            tracing::warn!(url = %url, %e, "Webhook delivery failed");
                        }
                    }
                });
            }
            None => {
                warn!(url = %url, "Webhook event stream ended, resubscribing...");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!(url = %url, "Resubscribed to event bus for webhook");
                    }
                    Err(e) => {
                        warn!(url = %url, %e, "Failed to resubscribe for webhook");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// Run the event forwarder task that subscribes to local events and POSTs them to fcp-events-server.
async fn run_event_forwarder(
    event_bus: Arc<InMemoryEventBus>,
    events_url: &str,
    auth_token: Option<String>,
    node_id: String,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .context("Failed to create HTTP client for event forwarding")?;

    // Subscribe to business-level events only. SIP trace events are excluded
    // because they are extremely high-volume (one per SIP message) and already
    // persisted via the dedicated SIP trace batch pipeline. Of presence, only
    // what a user's app shows goes (`forwarded`): a status and a busy lamp,
    // which `/me/events` carries to the tenant's users.
    use fcp_events::filter::EventType;
    let filter = EventFilter::new().types(vec![
        EventType::Presence,
        EventType::Call,
        EventType::Media,
        EventType::Ivr,
        EventType::Recording,
        EventType::Flow,
        EventType::System,
        EventType::User,
        EventType::Registration,
        EventType::Voicemail,
        EventType::Conference,
        EventType::Queue,
    ]);
    let mut stream = event_bus
        .subscribe(filter.clone())
        .await
        .context("Failed to subscribe to event bus")?;

    info!(url = %events_url, "Event forwarder started");

    loop {
        match stream.next().await {
            Some(event) if !forwarded(&event) => {}
            Some(event) => {
                tracing::debug!(?event, "Forwarding event to events server");
                // Fire-and-forget POST to events server
                let client = client.clone();
                let url = events_url.to_string();
                let auth_token = auth_token.clone();
                let node_id = node_id.clone();
                tokio::spawn(async move {
                    // Which node raised it: the events server files it under
                    // this on its stream.
                    let mut request = client.post(&url).header("X-Node-ID", node_id).json(&event);
                    if let Some(token) = auth_token.as_deref() {
                        request = request.bearer_auth(token);
                    }

                    match request.send().await {
                        Ok(resp) => {
                            if resp.status().is_success() {
                                tracing::debug!(status = %resp.status(), "Event forwarded");
                            } else {
                                tracing::warn!(
                                    status = %resp.status(),
                                    "Event forward received non-2xx response"
                                );
                            }
                        }
                        Err(e) => {
                            tracing::warn!(%e, "Failed to forward event to events server");
                        }
                    }
                });
            }
            None => {
                warn!("Event stream ended unexpectedly, resubscribing...");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                // Try to resubscribe
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!("Resubscribed to event bus");
                    }
                    Err(e) => {
                        warn!(%e, "Failed to resubscribe to event bus");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// Whether the event forwarder sends `event` to the events server. Of
/// presence, a user's status and their dialogs (the busy lamp) go: an app
/// shows them (`/me/events`, docs/SOFTPHONE.md). So does a person's call,
/// which the admin shows them on (docs/PRESENCE.md). Watchers, PUBLISH
/// bookkeeping and shared-line appearances stay on the node, whose NOTIFY
/// dispatcher is their only reader.
fn forwarded(event: &fcp_events::PlatformEvent) -> bool {
    use fcp_events::{PlatformEvent, PresenceEvent};
    match event {
        PlatformEvent::Presence(p) => matches!(
            p,
            PresenceEvent::StatusChanged { .. }
                | PresenceEvent::DialogChanged { .. }
                | PresenceEvent::UserCall { .. }
        ),
        _ => true,
    }
}

/// Resolve an extension AOR (e.g., "1234@host") to device AOR(s) (e.g., "polycom@host").
///
/// Looks up the extension by number, resolves its target to device(s),
/// and returns the device SIP URIs as AORs. Returns an empty vec if
/// the AOR is not an extension or resolution fails.
/// The addresses a user dialed by `callee_aor` (an extension, or their SIP
/// name) is watched at: their name on each of the tenant's domains, as
/// their phones register and watchers subscribe. Empty when it names no
/// user.
async fn resolve_callee_user_aors(
    callee_aor: &str,
    tenant_id: &fcp_core::TenantId,
    storage: &fcp_core::DynStorage,
) -> Vec<String> {
    use fcp_core::storage::{CredentialStore, TenantStore};
    let Some((dialed, _)) = callee_aor.split_once('@') else {
        return Vec::new();
    };
    let Some(user_id) = fcp_sip::ring_plan::user_of(storage, tenant_id, dialed).await else {
        return Vec::new();
    };
    let Ok(Some(user)) = storage.get_user_by_id(&user_id).await else {
        return Vec::new();
    };
    let domains = match storage.get_tenant(tenant_id).await {
        Ok(Some(tenant)) => tenant.sip_domains,
        _ => Vec::new(),
    };
    domains
        .iter()
        .map(|d| format!("{}@{}", user.sip_name(), d).to_ascii_lowercase())
        .filter(|aor| !aor.eq_ignore_ascii_case(callee_aor))
        .collect()
}

async fn resolve_extension_to_device_aors(
    aor: &str,
    tenant_id: &fcp_core::TenantId,
    storage: &fcp_core::DynStorage,
) -> Vec<String> {
    let (ext_number, _host) = match aor.split_once('@') {
        Some((user, host)) => (user, host),
        None => {
            tracing::debug!(aor = %aor, "resolve_extension_to_device_aors: no '@' in AOR");
            return Vec::new();
        }
    };
    // Only try if it looks like a numeric extension
    if !ext_number.chars().all(|c| c.is_ascii_digit()) || ext_number.is_empty() {
        tracing::debug!(aor = %aor, ext_number = %ext_number, "resolve_extension_to_device_aors: not a numeric extension");
        return Vec::new();
    }
    let extension = match storage.get_extension_by_number(tenant_id, ext_number).await {
        Ok(Some(ext)) => ext,
        Ok(None) => {
            tracing::warn!(aor = %aor, ext_number = %ext_number, "resolve_extension_to_device_aors: extension not found in storage");
            return Vec::new();
        }
        Err(e) => {
            tracing::warn!(aor = %aor, ext_number = %ext_number, error = %e, "resolve_extension_to_device_aors: storage error");
            return Vec::new();
        }
    };
    tracing::info!(
        aor = %aor,
        ext_number = %ext_number,
        target = %extension.target,
        "resolve_extension_to_device_aors: found extension"
    );
    let mut device_aors = Vec::new();
    match &extension.target {
        fcp_core::ExtensionTarget::Device(device_id) => match storage.get_device(device_id).await {
            Ok(Some(device)) => match &device.sip_uri {
                Some(sip_uri) => match fcp_sip::presence::extract_aor(sip_uri) {
                    Some(dev_aor) => {
                        tracing::info!(ext = %ext_number, device_id = %device_id, sip_uri = %sip_uri, dev_aor = %dev_aor, "Resolved Device target to AOR");
                        device_aors.push(dev_aor);
                    }
                    None => {
                        tracing::warn!(ext = %ext_number, device_id = %device_id, sip_uri = %sip_uri, "extract_aor returned None for device sip_uri")
                    }
                },
                None => {
                    tracing::warn!(ext = %ext_number, device_id = %device_id, "Device has no sip_uri")
                }
            },
            Ok(None) => {
                tracing::warn!(ext = %ext_number, device_id = %device_id, "Device not found in storage")
            }
            Err(e) => {
                tracing::warn!(ext = %ext_number, device_id = %device_id, error = %e, "Failed to get device")
            }
        },
        fcp_core::ExtensionTarget::PhoneNumber(phone_number_id) => {
            match storage.get_phone_number(phone_number_id).await {
                Ok(Some(phone_number)) => {
                    match storage
                        .get_line_binding_by_phone_number(&phone_number.id)
                        .await
                    {
                        Ok(Some(line_binding)) => {
                            let enabled = line_binding.enabled_devices();
                            tracing::info!(ext = %ext_number, phone_number_id = %phone_number_id, enabled_devices = enabled.len(), "PhoneNumber target: resolving devices");
                            for device_binding in enabled {
                                if let Ok(Some(device)) =
                                    storage.get_device(&device_binding.device_id).await
                                {
                                    if let Some(sip_uri) = &device.sip_uri {
                                        if let Some(dev_aor) =
                                            fcp_sip::presence::extract_aor(sip_uri)
                                        {
                                            tracing::info!(ext = %ext_number, device_id = %device_binding.device_id, dev_aor = %dev_aor, "Resolved PhoneNumber device to AOR");
                                            device_aors.push(dev_aor);
                                        }
                                    } else {
                                        tracing::warn!(ext = %ext_number, device_id = %device_binding.device_id, "PhoneNumber device has no sip_uri");
                                    }
                                }
                            }
                        }
                        Ok(None) => {
                            tracing::warn!(ext = %ext_number, phone_number_id = %phone_number_id, "No line binding for phone number")
                        }
                        Err(e) => {
                            tracing::warn!(ext = %ext_number, phone_number_id = %phone_number_id, error = %e, "Failed to get line binding")
                        }
                    }
                }
                Ok(None) => {
                    tracing::warn!(ext = %ext_number, phone_number_id = %phone_number_id, "Phone number not found")
                }
                Err(e) => {
                    tracing::warn!(ext = %ext_number, phone_number_id = %phone_number_id, error = %e, "Failed to get phone number")
                }
            }
        }
        fcp_core::ExtensionTarget::User(user_id) => {
            match storage.list_devices_by_user(user_id).await {
                Ok(devices) => {
                    tracing::info!(ext = %ext_number, user_id = %user_id, device_count = devices.len(), "User target: resolving devices");
                    for device in &devices {
                        // A host lent to a guest shows the guest's calls (§3.8).
                        if fcp_sip::hoteling::lent_to_another(storage, device, user_id).await {
                            continue;
                        }
                        if let Some(sip_uri) = &device.sip_uri {
                            if let Some(dev_aor) = fcp_sip::presence::extract_aor(sip_uri) {
                                tracing::info!(ext = %ext_number, device_id = %device.id, dev_aor = %dev_aor, "Resolved User device to AOR");
                                device_aors.push(dev_aor);
                            }
                        } else {
                            tracing::warn!(ext = %ext_number, device_id = %device.id, "User device has no sip_uri");
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(ext = %ext_number, user_id = %user_id, error = %e, "Failed to list user devices")
                }
            }
            // The host the user is logged in on shows their calls.
            if let Some(host) = fcp_sip::hoteling::hosting(storage, user_id).await {
                if let Some(dev_aor) = host
                    .sip_uri
                    .as_deref()
                    .and_then(fcp_sip::presence::extract_aor)
                {
                    if !device_aors.contains(&dev_aor) {
                        device_aors.push(dev_aor);
                    }
                }
            }
        }
        other => {
            tracing::debug!(ext = %ext_number, target = %other, "Extension target type not resolvable to device AORs");
        }
    }
    if device_aors.is_empty() {
        tracing::warn!(aor = %aor, ext_number = %ext_number, "resolve_extension_to_device_aors: resolved 0 device AORs");
    } else {
        tracing::info!(aor = %aor, ext_number = %ext_number, ?device_aors, "resolve_extension_to_device_aors: resolved device AORs");
    }
    device_aors
}

/// Resolve a phone-number AOR (e.g. "15185551234@host") to the extension AOR(s)
/// that target that phone number.  This allows presence to be mirrored from the
/// phone number identity to the extension identity (and its device AOR(s)).
async fn resolve_phone_number_to_extension_aors(
    aor: &str,
    tenant_id: &fcp_core::TenantId,
    storage: &fcp_core::DynStorage,
) -> Vec<String> {
    let (user_part, host) = match aor.split_once('@') {
        Some((user, host)) => (user, host),
        None => return Vec::new(),
    };

    // Must look like a phone number: all digits, 10+ chars (E.164 without +)
    if user_part.len() < 10 || !user_part.chars().all(|c| c.is_ascii_digit()) {
        return Vec::new();
    }

    // Try to find the phone number in storage by E.164 (with and without leading 1)
    let e164_candidates: Vec<String> = if user_part.starts_with('1') && user_part.len() == 11 {
        vec![format!("+{}", user_part), format!("+{}", &user_part[1..])]
    } else {
        vec![format!("+{}", user_part), format!("+1{}", user_part)]
    };

    let mut phone_number_id = None;
    for candidate in &e164_candidates {
        if let Ok(Some(pn)) = storage.get_phone_number_by_e164(candidate).await {
            phone_number_id = Some(pn.id);
            tracing::debug!(aor = %aor, e164 = %candidate, "Matched phone number in storage");
            break;
        }
    }

    let pn_id = match phone_number_id {
        Some(id) => id,
        None => {
            tracing::debug!(aor = %aor, "No phone number found in storage for AOR");
            return Vec::new();
        }
    };

    // Find extensions that target this phone number
    let extensions = match storage.list_extensions(tenant_id).await {
        Ok(exts) => exts,
        Err(e) => {
            tracing::warn!(aor = %aor, error = %e, "Failed to list extensions for phone number resolution");
            return Vec::new();
        }
    };

    let mut ext_aors = Vec::new();
    for ext in &extensions {
        if !ext.enabled {
            continue;
        }
        if let fcp_core::ExtensionTarget::PhoneNumber(ref target_pn_id) = ext.target {
            if *target_pn_id == pn_id {
                let ext_aor = format!("{}@{}", ext.number, host);
                tracing::info!(
                    phone_aor = %aor,
                    ext_number = %ext.number,
                    ext_aor = %ext_aor,
                    "Resolved phone number to extension AOR"
                );
                ext_aors.push(ext_aor);
            }
        }
    }

    ext_aors
}

/// Resolve a device AOR (e.g. "polycom@192.168.1.225") to the extension AOR(s)
/// that target this device.  This allows presence to be mirrored when a device
/// is called directly by its SIP username rather than by extension or phone number.
async fn resolve_device_aor_to_extension_aors(
    aor: &str,
    tenant_id: &fcp_core::TenantId,
    storage: &fcp_core::DynStorage,
) -> Vec<String> {
    let (user_part, host) = match aor.split_once('@') {
        Some((user, host)) => (user, host),
        None => return Vec::new(),
    };

    // Skip if it looks like an extension (all digits, short) or a phone number (all digits, 10+)
    if user_part.chars().all(|c| c.is_ascii_digit()) {
        return Vec::new();
    }

    // Reconstruct the SIP URI and look up the device
    let sip_uri = format!("sip:{}@{}", user_part, host);
    let device = match storage.get_device_by_sip_uri(&sip_uri).await {
        Ok(Some(dev)) => dev,
        Ok(None) => {
            tracing::debug!(aor = %aor, sip_uri = %sip_uri, "No device found for SIP URI");
            return Vec::new();
        }
        Err(e) => {
            tracing::warn!(aor = %aor, error = %e, "Failed to look up device by SIP URI");
            return Vec::new();
        }
    };

    // Find extensions that target this device
    let extensions = match storage.list_extensions(tenant_id).await {
        Ok(exts) => exts,
        Err(e) => {
            tracing::warn!(aor = %aor, error = %e, "Failed to list extensions for device resolution");
            return Vec::new();
        }
    };

    let mut ext_aors = Vec::new();
    for ext in &extensions {
        if !ext.enabled {
            continue;
        }
        match &ext.target {
            fcp_core::ExtensionTarget::Device(ref dev_id) if *dev_id == device.id => {
                let ext_aor = format!("{}@{}", ext.number, host);
                tracing::info!(
                    device_aor = %aor,
                    ext_number = %ext.number,
                    ext_aor = %ext_aor,
                    "Resolved device AOR to extension"
                );
                ext_aors.push(ext_aor);
            }
            fcp_core::ExtensionTarget::User(ref user_id) => {
                // Check if this device belongs to the user
                if device.owner_user_id.as_ref() == Some(user_id) {
                    let ext_aor = format!("{}@{}", ext.number, host);
                    tracing::info!(
                        device_aor = %aor,
                        ext_number = %ext.number,
                        ext_aor = %ext_aor,
                        "Resolved device AOR to extension (via user)"
                    );
                    ext_aors.push(ext_aor);
                }
            }
            fcp_core::ExtensionTarget::PhoneNumber(ref pn_id) => {
                // Check if the device is bound to this phone number via line binding
                if let Ok(Some(lb)) = storage.get_line_binding_by_phone_number(pn_id).await {
                    if lb
                        .enabled_devices()
                        .iter()
                        .any(|db| db.device_id == device.id)
                    {
                        let ext_aor = format!("{}@{}", ext.number, host);
                        tracing::info!(
                            device_aor = %aor,
                            ext_number = %ext.number,
                            ext_aor = %ext_aor,
                            "Resolved device AOR to extension (via phone number line binding)"
                        );
                        ext_aors.push(ext_aor);
                    }
                }
            }
            _ => {}
        }
    }

    ext_aors
}

/// Subscribe to call and registration events, update presence accordingly.
/// The hoteling sweep, and the phones of sessions the API ended told to
/// re-read their configuration (`docs/ENTERPRISE_CALLING.md` §3.8).
/// Another node's change to a shared line reaches this node's watchers
/// (`line.appearance_changed`, docs/ENTERPRISE_CALLING.md §3.9).
fn spawn_sca_listener(sca: Arc<fcp_sip::sca::Sca>, event_bus: Arc<InMemoryEventBus>) {
    tokio::spawn(async move {
        let filter = EventFilter::new().types(vec![EventType::Presence]);
        let mut stream = match event_bus.subscribe(filter).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(error = %e, "Shared lines: no event subscription; other nodes' calls do not light this node's phones");
                return;
            }
        };
        while let Some(event) = stream.next().await {
            if let fcp_events::PlatformEvent::Presence(presence) = &event {
                sca.on_event(presence).await;
            }
        }
    });
}

/// A mailbox's counts changed on any node: this node's subscribers to it
/// are told (RFC 3842, `fcp_sip::mwi_subscriptions`).
/// Registrations, to the calls waiting for the apps they woke.
fn spawn_push_wake_listener(handler: Arc<SipMessageHandler>, event_bus: Arc<InMemoryEventBus>) {
    tokio::spawn(async move {
        let filter = EventFilter::new().types(vec![EventType::Registration]);
        let mut stream = match event_bus.subscribe(filter).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(error = %e, "Push: no event subscription; a woken app's call is not told it is back");
                return;
            }
        };
        while let Some(event) = stream.next().await {
            if let fcp_events::PlatformEvent::Registration(
                fcp_events::RegistrationEvent::Registered { aor, tenant_id, .. },
            ) = &event
            {
                handler.note_registered(tenant_id, aor).await;
            }
        }
    });
}

fn spawn_mwi_subscription_listener(
    subs: Arc<fcp_sip::mwi_subscriptions::MwiSubscriptions>,
    event_bus: Arc<InMemoryEventBus>,
) {
    tokio::spawn(async move {
        let filter = EventFilter::new().types(vec![EventType::Voicemail]);
        let mut stream = match event_bus.subscribe(filter).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(error = %e, "Message waiting: no event subscription; subscribers are told their counts only when they subscribe");
                return;
            }
        };
        // Whatever changes a mailbox's counts: a message left, heard,
        // deleted, or a status set through the API (`voicemail.mwi_updated`).
        while let Some(event) = stream.next().await {
            use fcp_events::VoicemailEvent as V;
            if let fcp_events::PlatformEvent::Voicemail(
                V::MwiUpdated { mailbox_id, .. }
                | V::MessageRecorded { mailbox_id, .. }
                | V::MessagePlayed { mailbox_id, .. }
                | V::MessageDeleted { mailbox_id, .. },
            ) = &event
            {
                subs.mailbox_changed(mailbox_id).await;
            }
        }
    });
}

fn spawn_hoteling(
    hoteling: Arc<fcp_sip::hoteling::Hoteling>,
    event_bus: Arc<InMemoryEventBus>,
    every: fcp_settings::client::Settings<u64>,
) {
    let sweeper = Arc::clone(&hoteling);
    tokio::spawn(async move {
        loop {
            // `pbx.hoteling_sweep_secs` as it is now: it is live.
            tokio::time::sleep(Duration::from_secs((*every.get()).max(1))).await;
            let ended = sweeper.sweep().await;
            if ended > 0 {
                info!(ended, "Hoteling sessions expired");
            }
        }
    });
    tokio::spawn(async move {
        let filter = EventFilter::new().types(vec![EventType::User]);
        let mut stream = match event_bus.subscribe(filter).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(error = %e, "Hoteling: no event subscription; sessions the API ends are not resynced");
                return;
            }
        };
        while let Some(event) = stream.next().await {
            if let fcp_events::PlatformEvent::User(fcp_events::UserEvent::HotelingLogout {
                device_id,
                resynced: false,
                ..
            }) = &event
            {
                if let Ok(device_id) = device_id.parse() {
                    hoteling.check_sync(&device_id).await;
                }
            }
        }
    });
}

async fn run_presence_listener(
    event_bus: Arc<InMemoryEventBus>,
    presence: fcp_presence::PresenceManager,
    default_tenant_id: fcp_core::TenantId,
    storage: Arc<fcp_core::DynStorage>,
) {
    use fcp_events::PlatformEvent;

    let filter = EventFilter::new().types(vec![EventType::Call]);

    let mut stream = match event_bus.subscribe(filter.clone()).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(%e, "Failed to subscribe to event bus for presence");
            return;
        }
    };

    tracing::info!("Presence event listener running");
    // The tenant of each call in flight, from its `call.initiated`: the
    // events that follow name only the call. A call nobody announced is
    // the default tenant's (docs/ENTERPRISE_CALLING.md §1.4).
    let mut call_tenants: std::collections::HashMap<String, fcp_core::TenantId> =
        std::collections::HashMap::new();

    loop {
        match stream.next().await {
            // Off (`[presence] enabled`, live), calls light no lamps and
            // look nothing up: what a lookup missed would be remembered.
            Some(_) if !presence.is_enabled() => {}
            Some(event) => {
                match &event {
                    // Call answered → the busy lamps' dialog is confirmed
                    PlatformEvent::Call(fcp_events::CallEvent::Answered { call_id, .. }) => {
                        let call_id_str = call_id.to_string();
                        let tenant_id = call_tenants
                            .get(&call_id_str)
                            .copied()
                            .unwrap_or(default_tenant_id);
                        // Find AORs with active calls for this call_id
                        let affected_aors = presence.get_aors_with_active_call(&call_id_str);
                        tracing::info!(%call_id, ?affected_aors, "Call answered — updating busy lamps for affected AORs");
                        for aor in &affected_aors {
                            presence.update_call_state(
                                aor,
                                &tenant_id,
                                &call_id_str,
                                fcp_presence::DialogState::Confirmed,
                            );
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                aor,
                                &call_id_str,
                                "confirmed",
                                &tenant_id,
                            )
                            .await;
                        }
                    }

                    // Call initiated → the callee's and caller's busy lamps (the person's
                    // presence is the admin's: docs/PRESENCE.md)
                    PlatformEvent::Call(fcp_events::CallEvent::Initiated {
                        from,
                        to,
                        call_id,
                        tenant_id: event_tenant,
                        ..
                    }) => {
                        let call_id_str = call_id.to_string();
                        let tenant_id = *event_tenant;
                        call_tenants.insert(call_id_str.clone(), tenant_id);
                        tracing::info!(%call_id, from = %from, to = %to, "Presence: CallEvent::Initiated received");

                        if let Some(callee_aor) = extract_aor(to) {
                            // Track active call for callee (Recipient, Early state)
                            let caller_uri = from.clone();
                            presence.add_active_call(
                                &callee_aor,
                                &tenant_id,
                                fcp_presence::ActiveCallInfo {
                                    call_id: call_id_str.clone(),
                                    remote_uri: caller_uri.clone(),
                                    remote_display_name: None,
                                    direction: fcp_presence::CallDirection::Recipient,
                                    dialog_state: fcp_presence::DialogState::Early,
                                },
                            );
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                &callee_aor,
                                &call_id_str,
                                "early",
                                &tenant_id,
                            )
                            .await;

                            // Also light device AOR(s) that the extension resolves to,
                            // and for the user it rings, where watchers watch them.
                            let mut device_aors =
                                resolve_extension_to_device_aors(&callee_aor, &tenant_id, &storage)
                                    .await;
                            for user_aor in
                                resolve_callee_user_aors(&callee_aor, &tenant_id, &storage).await
                            {
                                if !device_aors.contains(&user_aor) {
                                    device_aors.push(user_aor);
                                }
                            }
                            for dev_aor in &device_aors {
                                presence.add_active_call(
                                    dev_aor,
                                    &tenant_id,
                                    fcp_presence::ActiveCallInfo {
                                        call_id: call_id_str.clone(),
                                        remote_uri: caller_uri.clone(),
                                        remote_display_name: None,
                                        direction: fcp_presence::CallDirection::Recipient,
                                        dialog_state: fcp_presence::DialogState::Early,
                                    },
                                );
                                fcp_presence::events::dialog_changed(
                                    presence.event_publisher(),
                                    dev_aor,
                                    &call_id_str,
                                    "early",
                                    &tenant_id,
                                )
                                .await;
                                tracing::info!(ext_aor = %callee_aor, dev_aor = %dev_aor, "Mirrored the lamp to device AOR");
                            }

                            // If the callee AOR is a phone number, also mirror presence
                            // to the extension(s) that target this phone number.
                            let ext_aors = resolve_phone_number_to_extension_aors(
                                &callee_aor,
                                &tenant_id,
                                &storage,
                            )
                            .await;
                            for ext_aor in &ext_aors {
                                presence.add_active_call(
                                    ext_aor,
                                    &tenant_id,
                                    fcp_presence::ActiveCallInfo {
                                        call_id: call_id_str.clone(),
                                        remote_uri: caller_uri.clone(),
                                        remote_display_name: None,
                                        direction: fcp_presence::CallDirection::Recipient,
                                        dialog_state: fcp_presence::DialogState::Early,
                                    },
                                );
                                fcp_presence::events::dialog_changed(
                                    presence.event_publisher(),
                                    ext_aor,
                                    &call_id_str,
                                    "early",
                                    &tenant_id,
                                )
                                .await;
                                tracing::info!(phone_aor = %callee_aor, ext_aor = %ext_aor, "Mirrored the lamp from phone number to extension AOR");

                                // Also mirror to the extension's device AOR(s)
                                let ext_device_aors =
                                    resolve_extension_to_device_aors(ext_aor, &tenant_id, &storage)
                                        .await;
                                for ext_dev_aor in &ext_device_aors {
                                    presence.add_active_call(
                                        ext_dev_aor,
                                        &tenant_id,
                                        fcp_presence::ActiveCallInfo {
                                            call_id: call_id_str.clone(),
                                            remote_uri: caller_uri.clone(),
                                            remote_display_name: None,
                                            direction: fcp_presence::CallDirection::Recipient,
                                            dialog_state: fcp_presence::DialogState::Early,
                                        },
                                    );
                                    fcp_presence::events::dialog_changed(
                                        presence.event_publisher(),
                                        ext_dev_aor,
                                        &call_id_str,
                                        "early",
                                        &tenant_id,
                                    )
                                    .await;
                                    tracing::info!(phone_aor = %callee_aor, ext_aor = %ext_aor, dev_aor = %ext_dev_aor, "Mirrored the lamp from phone number to extension device AOR");
                                }
                            }

                            // If the callee AOR is a device (non-numeric user part), resolve
                            // it to the extension(s) that target this device.
                            let dev_ext_aors = resolve_device_aor_to_extension_aors(
                                &callee_aor,
                                &tenant_id,
                                &storage,
                            )
                            .await;
                            for ext_aor in &dev_ext_aors {
                                presence.add_active_call(
                                    ext_aor,
                                    &tenant_id,
                                    fcp_presence::ActiveCallInfo {
                                        call_id: call_id_str.clone(),
                                        remote_uri: caller_uri.clone(),
                                        remote_display_name: None,
                                        direction: fcp_presence::CallDirection::Recipient,
                                        dialog_state: fcp_presence::DialogState::Early,
                                    },
                                );
                                fcp_presence::events::dialog_changed(
                                    presence.event_publisher(),
                                    ext_aor,
                                    &call_id_str,
                                    "early",
                                    &tenant_id,
                                )
                                .await;
                                tracing::info!(device_aor = %callee_aor, ext_aor = %ext_aor, "Mirrored the lamp from device AOR to extension");
                            }
                        }
                        if let Some(caller_aor) = extract_aor(from) {
                            // Track active call for caller (Initiator, Confirmed state)
                            let callee_uri = to.clone();
                            presence.add_active_call(
                                &caller_aor,
                                &tenant_id,
                                fcp_presence::ActiveCallInfo {
                                    call_id: call_id_str.clone(),
                                    remote_uri: callee_uri,
                                    remote_display_name: None,
                                    direction: fcp_presence::CallDirection::Initiator,
                                    dialog_state: fcp_presence::DialogState::Confirmed,
                                },
                            );
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                &caller_aor,
                                &call_id_str,
                                "confirmed",
                                &tenant_id,
                            )
                            .await;
                        }
                    }

                    // Parked → the slot's busy lamp lights (`docs/PARKING.md`
                    // §3): the slot at the tenant's domains, and wherever a
                    // phone already watches it.
                    PlatformEvent::Call(fcp_events::CallEvent::Parked {
                        call_id,
                        tenant_id: Some(tenant_id),
                        slot,
                        parker_extension,
                        ..
                    }) if !slot.is_empty() => {
                        let call_id_str = call_id.to_string();
                        for aor in slot_aors(&presence, &storage, tenant_id, slot).await {
                            presence.add_active_call(
                                &aor,
                                tenant_id,
                                fcp_presence::ActiveCallInfo {
                                    call_id: call_id_str.clone(),
                                    remote_uri: format!("sip:{parker_extension}"),
                                    remote_display_name: Some(format!(
                                        "Parked by {parker_extension}"
                                    )),
                                    direction: fcp_presence::CallDirection::Recipient,
                                    dialog_state: fcp_presence::DialogState::Confirmed,
                                },
                            );
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                &aor,
                                &call_id_str,
                                "confirmed",
                                tenant_id,
                            )
                            .await;
                        }
                    }

                    // Out of its slot — taken back, or rung back to its
                    // parker — the slot's lamp goes out; the call goes on.
                    PlatformEvent::Call(fcp_events::CallEvent::Unparked {
                        call_id,
                        tenant_id: Some(tenant_id),
                        slot,
                        ..
                    })
                    | PlatformEvent::Call(fcp_events::CallEvent::ParkTimedOut {
                        call_id,
                        tenant_id: Some(tenant_id),
                        slot,
                        ..
                    }) if !slot.is_empty() => {
                        let call_id_str = call_id.to_string();
                        let lit: Vec<String> = presence
                            .get_aors_with_active_call(&call_id_str)
                            .into_iter()
                            .filter(|aor| aor.split('@').next() == Some(slot.as_str()))
                            .collect();
                        for aor in lit {
                            presence.remove_active_call(&aor, tenant_id, &call_id_str);
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                &aor,
                                &call_id_str,
                                "terminated",
                                tenant_id,
                            )
                            .await;
                        }
                    }

                    // Call ended or failed → remove active call tracking
                    PlatformEvent::Call(fcp_events::CallEvent::Ended { call_id, .. })
                    | PlatformEvent::Call(fcp_events::CallEvent::Failed { call_id, .. }) => {
                        let call_id_str = call_id.to_string();
                        let tenant_id = call_tenants
                            .remove(&call_id_str)
                            .unwrap_or(default_tenant_id);
                        // Collect AORs affected before removing the call.
                        // Use active_calls directly (not get_all_presences) so we
                        // find AORs even when no presentity entry exists.
                        let affected_aors = presence.get_aors_with_active_call(&call_id_str);
                        tracing::info!(%call_id, ?affected_aors, "Presence: CallEvent::Ended/Failed — cleaning up");
                        presence.remove_active_call_by_id(&call_id_str);
                        for aor in &affected_aors {
                            fcp_presence::events::dialog_changed(
                                presence.event_publisher(),
                                aor,
                                &call_id_str,
                                "terminated",
                                &tenant_id,
                            )
                            .await;
                        }
                        tracing::debug!(%call_id, "Call ended/failed — active call removed from dialog tracking");
                    }

                    _ => {}
                }
            }
            None => {
                warn!("Presence event stream ended, resubscribing...");
                tokio::time::sleep(Duration::from_millis(100)).await;
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!("Presence event listener resubscribed");
                    }
                    Err(e) => {
                        warn!(%e, "Failed to resubscribe presence event listener");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// The addresses a parking slot's busy lamp is shown at: the slot at each
/// of the tenant's SIP domains, and any address a phone of the tenant
/// already watches whose user is the slot.
async fn slot_aors(
    presence: &fcp_presence::PresenceManager,
    storage: &fcp_core::DynStorage,
    tenant_id: &fcp_core::TenantId,
    slot: &str,
) -> Vec<String> {
    let mut aors: Vec<String> =
        match fcp_core::storage::TenantStore::get_tenant(storage, tenant_id).await {
            Ok(Some(tenant)) => tenant
                .sip_domains
                .iter()
                .map(|domain| format!("{slot}@{domain}"))
                .collect(),
            _ => Vec::new(),
        };
    for watcher in presence.get_all_watchers() {
        let watched = watcher.presentity_aor.to_ascii_lowercase();
        if watcher.tenant_id == *tenant_id
            && watched.split('@').next() == Some(slot)
            && !aors.iter().any(|a| a.eq_ignore_ascii_case(&watched))
        {
            aors.push(watched);
        }
    }
    aors
}

/// Subscribe to ConfigChanged events and evict matching cache entries.
///
/// This ensures that when an admin updates a user, extension, or device via the
/// API, all nodes' in-memory caches are invalidated so the next lookup fetches
/// fresh data from the database.
/// The address whose registrations an event says have changed. A failed
/// REGISTER changed nothing.
fn registration_changed(
    event: &fcp_events::RegistrationEvent,
) -> Option<(&fcp_core::TenantId, &str)> {
    use fcp_events::RegistrationEvent as R;
    match event {
        R::Registered { aor, tenant_id, .. }
        | R::Refreshed { aor, tenant_id, .. }
        | R::Unregistered { aor, tenant_id, .. }
        | R::Expired { aor, tenant_id, .. } => Some((tenant_id, aor.as_str())),
        R::Failed { .. } => None,
    }
}

async fn run_cache_invalidation_listener(
    event_bus: Arc<InMemoryEventBus>,
    cached_creds: Arc<fcp_core::CachedCredentialStore>,
    cached_exts: Arc<fcp_core::CachedExtensionStore>,
    cached_devs: Arc<fcp_core::CachedDeviceStore>,
    registrar: Option<Arc<fcp_sip::registrar::FcpRegistrar>>,
) {
    // Registration events are another node's REGISTER: what keeps the
    // registration cache from answering with what the store no longer
    // holds (docs/MULTI_REGION_FOLLOWUPS.md §2.1, phase 2).
    let filter = EventFilter::new().types(vec![EventType::System, EventType::Registration]);

    let mut stream = match event_bus.subscribe(filter.clone()).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(%e, "Failed to subscribe to event bus for cache invalidation");
            return;
        }
    };

    tracing::info!("Cache invalidation listener running");

    loop {
        match stream.next().await {
            Some(fcp_events::PlatformEvent::Registration(event)) => {
                if let Some(registrar) = &registrar {
                    if let Some((tenant_id, aor)) = registration_changed(&event) {
                        registrar.forget_registration(tenant_id, aor);
                        tracing::debug!(%aor, %tenant_id, "Registration cache: forgot a changed address");
                    }
                }
            }
            Some(event) => {
                if let fcp_events::PlatformEvent::System(fcp_events::SystemEvent::ConfigChanged {
                    entity_type,
                    entity_id,
                    ..
                }) = &event
                {
                    match entity_type.as_str() {
                        "user" => {
                            // Evict all credential cache entries — we don't have the
                            // username, only the user_id, so clear the whole cache.
                            cached_creds.evict_all();
                            tracing::debug!(
                                entity_id = %entity_id,
                                "Evicted credential cache (user config changed)"
                            );
                        }
                        "extension" => {
                            cached_exts.evict_all();
                            tracing::debug!(
                                entity_id = %entity_id,
                                "Evicted extension cache (extension config changed)"
                            );
                        }
                        "device" => {
                            cached_devs.evict_all();
                            tracing::debug!(
                                entity_id = %entity_id,
                                "Evicted device cache (device config changed)"
                            );
                        }
                        _ => {}
                    }
                }
            }
            None => {
                warn!("Cache invalidation stream ended, resubscribing...");
                tokio::time::sleep(Duration::from_millis(100)).await;
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!("Cache invalidation listener resubscribed");
                    }
                    Err(e) => {
                        warn!(%e, "Failed to resubscribe cache invalidation listener");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// Subscribe to presence StatusChanged events and send NOTIFY to all
/// watchers; lay each person's presence the admin announces
/// (`presence.user_changed`) on their addresses.
async fn run_presence_notifier(
    event_bus: Arc<InMemoryEventBus>,
    presence_handler: Arc<dyn fcp_sip::presence::PresenceHandler>,
    people: Option<Arc<fcp_sip::person_presence::PeopleOnPhones>>,
) {
    use fcp_events::PlatformEvent;

    let filter = EventFilter::new().types(vec![EventType::Presence]);

    let mut stream = match event_bus.subscribe(filter.clone()).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(%e, "Failed to subscribe to event bus for presence NOTIFY");
            return;
        }
    };

    tracing::info!("Presence NOTIFY dispatcher running");

    loop {
        match stream.next().await {
            // Off (`[presence] enabled`, live): nobody is told.
            Some(_) if !presence_handler.is_enabled() => {}
            Some(event) => match &event {
                PlatformEvent::Presence(fcp_events::PresenceEvent::StatusChanged {
                    aor,
                    tenant_id,
                    ..
                }) => {
                    if let Err(e) = presence_handler.notify_watchers(aor, tenant_id).await {
                        warn!(aor = %aor, error = %e, "Failed to notify watchers");
                    }
                }
                PlatformEvent::Presence(fcp_events::PresenceEvent::DialogChanged {
                    aor,
                    tenant_id,
                    ..
                }) => {
                    if let Err(e) = presence_handler.notify_watchers(aor, tenant_id).await {
                        warn!(aor = %aor, error = %e, "Failed to notify dialog watchers");
                    }
                }
                PlatformEvent::Presence(fcp_events::PresenceEvent::UserChanged {
                    user_id,
                    extension,
                    state,
                    label,
                    note,
                    idle,
                    tenant_id,
                    ..
                }) => {
                    let (Some(people), Ok(user_id), Some(state)) = (
                        &people,
                        user_id.parse::<fcp_core::UserId>(),
                        fcp_core::presence_status::Shown::parse(state),
                    ) else {
                        continue;
                    };
                    let shown = fcp_core::presence_status::Presence {
                        state,
                        label: label.clone(),
                        note: note.clone(),
                        idle: *idle,
                    };
                    // A change of state is told by its status_changed; a
                    // change of note alone is told here.
                    for aor in people
                        .apply(tenant_id, &user_id, extension.as_deref(), &shown)
                        .await
                    {
                        if let Err(e) = presence_handler.notify_watchers(&aor, tenant_id).await {
                            warn!(aor = %aor, error = %e, "Failed to notify watchers");
                        }
                    }
                }
                _ => {}
            },
            None => {
                warn!("Presence NOTIFY stream ended, resubscribing...");
                tokio::time::sleep(Duration::from_millis(100)).await;
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!("Presence NOTIFY dispatcher resubscribed");
                    }
                    Err(e) => {
                        warn!(%e, "Failed to resubscribe presence NOTIFY dispatcher");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// A shared line's appearances in the cluster's Redis
/// (`docs/ENTERPRISE_CALLING.md` §3.9).
#[cfg(feature = "storage-redis")]
struct RedisLineAppearances(fcp_cluster::LineAppearances);

#[cfg(feature = "storage-redis")]
#[async_trait::async_trait]
impl fcp_sip::sca::AppearanceTable for RedisLineAppearances {
    async fn list(
        &self,
        tenant: &fcp_core::TenantId,
        line: &fcp_core::LineBindingId,
    ) -> anyhow::Result<Vec<fcp_core::sca::Appearance>> {
        self.0.list(&tenant.to_string(), &line.to_string()).await
    }

    async fn claim(
        &self,
        tenant: &fcp_core::TenantId,
        line: &fcp_core::LineBindingId,
        index: Option<u8>,
        max: u8,
        entry: fcp_core::sca::Appearance,
        replacing: Option<&str>,
    ) -> anyhow::Result<Option<u8>> {
        self.0
            .claim(
                &tenant.to_string(),
                &line.to_string(),
                index,
                max,
                entry,
                replacing,
            )
            .await
    }

    async fn release(
        &self,
        tenant: &fcp_core::TenantId,
        line: &fcp_core::LineBindingId,
        index: u8,
        owner: &str,
    ) -> anyhow::Result<()> {
        self.0
            .release(&tenant.to_string(), &line.to_string(), index, owner)
            .await
    }
}

/// A user's calls as leases in the cluster's Redis
/// (`docs/ENTERPRISE_CALLING.md` §3.4): subject `User("<tenant>:<user>")`.
#[cfg(feature = "storage-redis")]
struct RedisUserCalls(fcp_cluster::CallLeases);

#[cfg(feature = "storage-redis")]
#[async_trait::async_trait]
impl fcp_sip::user_calls::UserCallCount for RedisUserCalls {
    async fn take(
        &self,
        tenant: &fcp_core::TenantId,
        user: &fcp_core::UserId,
        call_id: &str,
    ) -> anyhow::Result<()> {
        let subject = format!("{tenant}:{user}");
        self.0
            .take(fcp_cluster::LeaseSubject::User(&subject), call_id)
            .await
            .map(|_| ())
    }

    async fn release(
        &self,
        tenant: &fcp_core::TenantId,
        user: &fcp_core::UserId,
        call_id: &str,
    ) -> anyhow::Result<()> {
        let subject = format!("{tenant}:{user}");
        self.0
            .release(fcp_cluster::LeaseSubject::User(&subject), call_id)
            .await
    }

    async fn count(
        &self,
        tenant: &fcp_core::TenantId,
        user: &fcp_core::UserId,
    ) -> anyhow::Result<u64> {
        let subject = format!("{tenant}:{user}");
        self.0.held(fcp_cluster::LeaseSubject::User(&subject)).await
    }

    async fn refresh(
        &self,
        held: &[(fcp_core::TenantId, fcp_core::UserId, String)],
    ) -> anyhow::Result<()> {
        let mut by_user: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (tenant, user, call_id) in held {
            by_user
                .entry(format!("{tenant}:{user}"))
                .or_default()
                .push(call_id.clone());
        }
        for (subject, calls) in by_user {
            self.0
                .refresh(fcp_cluster::LeaseSubject::User(&subject), &calls)
                .await?;
        }
        Ok(())
    }
}

/// A lease handle on `redis` with `ttl_secs`, kept in `handles` so a change
/// of `cluster.lease_ttl_secs` reaches it.
#[cfg(feature = "storage-redis")]
fn shared_leases(
    handles: &std::sync::Mutex<Vec<fcp_cluster::CallLeases>>,
    redis: fcp_storage_redis::RedisStorage,
    ttl_secs: u64,
) -> fcp_cluster::CallLeases {
    let leases = fcp_cluster::CallLeases::new(redis).with_ttl(ttl_secs);
    if let Ok(mut held) = handles.lock() {
        held.push(leases.clone());
    }
    leases
}
