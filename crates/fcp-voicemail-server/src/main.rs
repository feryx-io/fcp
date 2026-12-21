//! fcp-voicemail-server — Standalone voicemail server.
//!
//! Accepts SIP INVITEs for configured DIDs/extensions, plays greetings,
//! records messages, and manages MWI. Uses the same FlowCallHandler wiring
//! pattern as fcp-ivr with programmatic Answer → Voicemail → Hangup flows.
//!
//! Key difference from fcp-ivr:
//! - Creates a VoicemailService and passes it to FlowCallHandler
//! - Generates programmatic flow definitions per voicemail route (no JSON flows)
//! - No registrar, no LCR routing

use anyhow::{Context, Result};
use clap::Parser;
use fcp_core::storage::{LineBindingStore, PhoneNumberStore, VoicemailStore};
use fcp_core::{storage::ExtensionStore, CredentialStore, TenantStore};
use fcp_events::{EventFilter, EventSubscriber, InMemoryEventBus};
use fcp_media::{BackendType, MediaConfig};
use fcp_sbc_core::{
    CpsChecker, NoCpsLimit, TrunkCredentialProvider, TrunkHealthMonitor, TrunkRegistrar,
    TrunkRouter,
};
use fcp_sip::flow_handler::FlowCallHandler;
use fcp_sip::prelude::*;
use fcp_sip::service::{DialogService, SubscriptionService, TransactionService};
use fcp_sip::transport::ConnectionPool;
use fcp_voicemail::{VoicemailConfig, VoicemailService};
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

mod cli;
mod config;
mod drain;
mod health;
mod storage;

use cli::Cli;
use config::VoicemailServerConfig;

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // 1. Parse CLI arguments
    let cli = Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C7).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-voicemail-server.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<VoicemailServerConfig>(
        "voicemail",
        config_path,
        file_text.as_deref(),
        cli.check_config,
        |c| c.service.node_id.clone(),
        |c| c.settings.clone(),
        pins,
        cli.settings_admin_url.clone(),
        cli.settings_token.clone(),
    )?;
    if cli.check_config {
        return fcp_settings::client::check_config::<VoicemailServerConfig>(
            &options,
            config::validate_config,
        );
    }

    // Logging is bootstrap: the file's and the pins', before settings arrive.
    {
        let mut logging = file_config.logging.clone();
        if let Some(level) = cli.log_level.as_ref().filter(|l| !l.trim().is_empty()) {
            logging.level = level.clone();
        }
        if let Some(format) = cli.log_format.as_ref().filter(|f| !f.trim().is_empty()) {
            logging.format = format.clone();
        }
        init_tracing(&logging);
    }

    let settings = fcp_settings::client::SettingsClient::<VoicemailServerConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`apply_live`); restart-only ones stay as they are
    // here until the next start.
    let mut config: VoicemailServerConfig = (*settings.current()).clone();

    // Auto-detect local IP if not explicitly configured and bind is 0.0.0.0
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
        Some(ip) => fcp_sip::self_reach::warn_if_unreachable(ip, "fcp-voicemail-server").await,
        None => None,
    };

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-voicemail starting"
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
    let dyn_storage = storage_result.dyn_storage;
    let flow_store_db = storage_result.flow_store;

    // 5. Create SIP components
    let dialog_manager = DialogManager::new();
    let subscription_manager = SubscriptionManager::new();

    // 6. Create shared TCP connection pool
    let tcp_pool = Arc::new(ConnectionPool::new());

    let (client_tx, client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx).await;

    // 7. Create transport dispatcher
    let dispatcher = create_transport_dispatcher(&config, Arc::clone(&tcp_pool)).await?;
    if let Some(ip) = unreachable_ip {
        dispatcher.advertise_to_siblings(ip);
    }

    // 8. Create transaction manager with shared pool
    let transaction_manager = TransactionManager::new_with_pool(dispatcher.clone(), tcp_pool);

    // 9. Create services
    let transaction_service = TransactionService::new(transaction_manager);
    let dialog_service = DialogService::new(dialog_manager);
    let _subscription_service = SubscriptionService::new(subscription_manager);

    let transaction_manager_ref = Arc::clone(transaction_service.manager());
    let dialog_manager_ref = Arc::clone(dialog_service.manager());

    // 10. The trunks this node routes by: the platform's, kept in the
    // database for its kind (its file's `[[trunks]]` on its file alone,
    // `docs/CONFIGURATION_IN_DATABASE.md` C9a), and every tenant's, read
    // and kept current below. The UAC answers a carrier's 401/407 from the
    // platform's as they are then.
    let trunk_set = Arc::new(
        fcp_sbc_core::TrunkSet::platform_only(config.trunks.clone()).for_node_kind("voicemail"),
    );
    let trunk_cred_provider: Option<Arc<TrunkCredentialProvider>> = Some(Arc::new(
        TrunkCredentialProvider::following(Arc::clone(&trunk_set)),
    ));

    // 11. Create UAC for outbound calls
    let uac = create_uac(
        &config,
        Arc::clone(&transaction_manager_ref),
        Arc::clone(&dialog_manager_ref),
        dispatcher,
        trunk_cred_provider,
    )
    .await?;

    // 12. Create event bus
    let event_bus = Arc::new(InMemoryEventBus::new());
    info!("Event bus initialized (in-memory)");

    // Initialize Redis storage (if configured)
    #[cfg(feature = "storage-redis")]
    let redis_storage = if let Some(ref url) = config.storage.redis_url {
        match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        })
        .await
        {
            Ok(rs) => Some(rs),
            Err(e) => {
                warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                None
            }
        }
    } else {
        None
    };
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    // Made whenever there is a Redis, so `[cluster] enabled` joins and
    // leaves.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(|c: &VoicemailServerConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            fcp_cluster::advertised_address(c.http.bind_address, c.sip.local_ip.as_deref()),
            None,
        )
    });

    // Start cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    let _cluster_manager = {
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
                capabilities: vec!["voicemail".to_string(), "mwi".to_string()],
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
            let cm =
                fcp_cluster::ClusterManager::new(redis.clone(), member).with_event_publisher(
                    Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
                );
            cm.reconfigure((*membership.get()).clone());
            let _handle = cm.start();
            fcp_settings::client::follow_membership(cm.clone(), membership.clone());
            if config.cluster.enabled {
                info!("Cluster membership started");
            }
            Some(Arc::new(cm))
        } else {
            if config.cluster.enabled {
                warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            }
            None
        }
    };

    // 13. Trunk infrastructure (optional)
    //
    // The node routes by its own `[[trunks]]` — the platform's — and by every
    // tenant's, read from the database and kept current as they change
    // (`docs/TENANT_TRUNKS.md` §4). Either may be empty at startup and filled
    // later, so the provider always exists.
    let trunk_shutdown_tx: Option<tokio::sync::watch::Sender<bool>>;
    let outbound_route_provider: Option<Arc<dyn fcp_sip::OutboundRouteProvider>> = {
        let health = Arc::new(TrunkHealthMonitor::new(&config.trunks));
        let cps: Arc<dyn CpsChecker> = Arc::new(NoCpsLimit);
        // This node never releases a call it counted on a trunk, so it
        // counts none rather than filling the trunk's channels for good.
        let router = Arc::new(
            TrunkRouter::with_trunk_set(Arc::clone(&trunk_set), Arc::clone(&health), cps)
                .without_call_counting(),
        );

        // Read the tenants' trunks now, and again whenever they change
        fcp_sbc_core::spawn_trunk_refresh(
            Arc::clone(&trunk_set),
            Arc::clone(&dyn_storage),
            Arc::clone(&health),
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
            fcp_sbc_core::trunk_refresh::REFRESH_INTERVAL,
        )
        .await;

        // Every trunk the node routes by, the tenants' included, has the
        // health the call managers find, read from the cluster's Redis;
        // without it, the node probes them itself (#336).
        #[cfg(feature = "storage-redis")]
        let trunk_views = redis_storage.as_ref().map(|redis| {
            Arc::new(fcp_cluster::TrunkRegistry::new(
                redis.clone(),
                config.service.node_id.clone(),
            )) as Arc<dyn fcp_sbc_core::TrunkViews>
        });
        #[cfg(not(feature = "storage-redis"))]
        let trunk_views: Option<Arc<dyn fcp_sbc_core::TrunkViews>> = None;
        fcp_sbc_core::watch_trunk_health(
            Arc::clone(&health),
            Arc::clone(&trunk_set),
            Arc::clone(&uac),
            fcp_sbc_core::HealthAnnouncer::new(
                Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
                config.service.node_id.clone(),
            ),
            trunk_views,
        );

        // Keep the REGISTER bindings of every registering trunk this node
        // routes by — its own and the tenants' — one node to a trunk
        // (`docs/TENANT_TRUNKS.md` §8). The task runs whatever the node
        // starts with: a tenant's trunk arrives after startup.
        let trunk_registrar = Arc::new(TrunkRegistrar::new());
        {
            let (tx, rx) = tokio::sync::watch::channel(false);
            let ownership: Arc<dyn fcp_sbc_core::TrunkOwnership> = match _cluster_manager.as_ref() {
                Some(cm) => Arc::new(fcp_sbc_core::ClusterOwnership::new(Arc::clone(cm))),
                None => Arc::new(fcp_sbc_core::AloneOnThisNode),
            };
            tokio::spawn(fcp_sbc_core::run_trunk_registration(
                fcp_sbc_core::TrunkRegistrationContext {
                    registrar: Arc::clone(&trunk_registrar),
                    trunks: Arc::clone(&trunk_set),
                    health: Arc::clone(&health),
                    uac: Arc::clone(&uac),
                    ownership,
                    events: Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>),
                    node_id: config.service.node_id.clone(),
                    registers_link: false,
                },
                rx,
            ));
            trunk_shutdown_tx = Some(tx);
        }

        info!(
            platform_trunks = trunk_set.platform().len(),
            tenants_with_trunks = trunk_set.tenant_count(),
            "Trunk routing enabled"
        );
        Some(router as Arc<dyn fcp_sip::OutboundRouteProvider>)
    };

    // 14. Create media manager
    let media_manager = create_media_manager(&config).await?;
    // New calls take ports from `[media] rtp_port_start`..`rtp_port_end`
    // as they are now (`docs/LIVE_SETTINGS.md` L5).
    fcp_settings::client::follow_rtp_range(
        settings
            .section(|c: &VoicemailServerConfig| (c.media.rtp_port_start, c.media.rtp_port_end)),
        {
            let pools: Vec<_> = media_manager.port_pool().into_iter().collect();
            move |start, end| {
                let pools = pools.clone();
                async move { fcp_settings::client::set_pool_range(&pools, start, end).await }
            }
        },
    );

    // 15. Create CallManager for B2BUA call tracking
    let call_manager = Arc::new(fcp_sip::CallManager::with_storage_and_events(
        Arc::clone(&dyn_storage),
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
    ));

    // Its directories, made if they are missing: the recorder refuses a
    // directory that does not exist, so a message was never kept where
    // nothing had made them (a fresh volume — D8).
    for dir in [
        &config.voicemail.recordings_dir,
        &config.voicemail.greetings_dir,
    ] {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("cannot make the voicemail directory {dir}"))?;
    }

    // 16. Create VoicemailService
    let vm_config = voicemail_config(&config);

    let voicemail_service = {
        let service = VoicemailService::new(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::VoicemailStore>,
            Arc::clone(&media_manager),
            vm_config,
        );
        // The recognizer in the media manager's slot, made again when
        // `[stt]` changes (`docs/LIVE_SETTINGS.md` L3).
        Arc::new(service.with_stt_slot(media_manager.stt_slot().clone()))
    };

    info!("VoicemailService created");

    // 17. Create flow store and FlowCallHandler with voicemail service wired in
    // Each mailbox's flow is built here and held in memory, never written:
    // the stored ones belonged to no tenant, so no one could see or edit
    // them (`docs/DEEP_TESTING.md` D8). A mailbox's own call handling is a
    // flow of its tenant's, run by the call manager (its `flow_id`).
    let flow_store: Arc<dyn fcp_flow::FlowStore> =
        Arc::new(fcp_flow::BuiltinFlows::new(Arc::clone(&flow_store_db)));

    let local_uri = create_local_uri(&config)?;
    let contact_uri = local_uri.clone();
    let media_profile = MediaProfileBuilder::audio_only();
    let local_addr = config
        .sip
        .local_ip
        .clone()
        .or_else(|| config.media.public_ip.clone())
        .unwrap_or_else(|| derive_local_ip(&config.sip.udp_bind));

    let flow_handler = FlowCallHandler::new(
        Arc::clone(&flow_store),
        Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>),
        Some(Arc::clone(&media_manager)),
    )
    .with_call_manager(Arc::clone(&call_manager))
    .with_transaction_manager(Arc::clone(&transaction_manager_ref))
    .with_dialog_manager(Arc::clone(&dialog_manager_ref))
    .with_uris(local_uri.clone(), contact_uri)
    .with_media_profile(
        media_profile,
        local_addr.clone(),
        config.media.rtp_port_start,
    )
    .with_voicemail_service(Arc::clone(&voicemail_service));

    let flow_handler = Arc::new(flow_handler);

    // 18. Create programmatic voicemail flows for each route
    for route in &config.voicemail.routes {
        let flow_id = format!("vm-flow-{}", route.mailbox_id);
        let flow_def = build_voicemail_flow(
            &flow_id,
            &route.mailbox_id,
            &route.did,
            config.voicemail.max_message_duration,
            config.voicemail.play_beep,
        );

        // Only insert if the flow doesn't already exist (preserves user edits)
        if flow_store.get_flow(&flow_id).await?.is_none() {
            flow_store.insert_flow(flow_def).await.with_context(|| {
                format!("Failed to save voicemail flow for route {}", route.did)
            })?;
        }

        flow_handler
            .add_route(route.did.clone(), flow_id.clone())
            .await;

        info!(
            did = %route.did,
            mailbox_id = %route.mailbox_id,
            flow_id = %flow_id,
            "Voicemail route registered"
        );
    }

    // The mailbox a call no route matches reaches (live).
    route_default_mailbox(
        &flow_handler,
        &flow_store,
        config.voicemail.default_mailbox_id.as_deref(),
        &config.voicemail,
    )
    .await?;

    // Every tenant's mailboxes, routed by every name a call for one may
    // arrive under (`register_mailbox_routes`). Only the default tenant's
    // were once, so another tenant's mailboxes answered nothing after a
    // restart.
    {
        let tenants: Vec<fcp_core::TenantId> = match dyn_storage.list_tenants().await {
            Ok(tenants) => tenants.into_iter().map(|t| t.id).collect(),
            Err(e) => {
                warn!(error = %e, "Failed to list tenants; routing the default tenant's mailboxes only");
                vec![config.service.default_tenant_id]
            }
        };
        let mut auto_routes = 0u32;
        for tenant_id in &tenants {
            let extensions = match dyn_storage.list_extensions(tenant_id).await {
                Ok(exts) => exts,
                Err(e) => {
                    warn!(tenant_id = %tenant_id, error = %e, "Failed to list extensions for voicemail alias resolution");
                    Vec::new()
                }
            };
            let mailboxes = match dyn_storage.list_mailboxes(tenant_id).await {
                Ok(mailboxes) => mailboxes,
                Err(e) => {
                    warn!(tenant_id = %tenant_id, error = %e, "Failed to list mailboxes for auto-discovery");
                    continue;
                }
            };
            for mb in mailboxes.iter().filter(|mb| mb.enabled) {
                let flow_id = format!("vm-auto-{}", mb.id);
                let flow_def = build_voicemail_flow(
                    &flow_id,
                    &mb.id,
                    &mb.extension,
                    config.voicemail.max_message_duration,
                    config.voicemail.play_beep,
                );
                if let Err(e) = flow_store.hold_flow(flow_def).await {
                    warn!(mailbox_id = %mb.id, error = %e, "Failed to build the mailbox's flow");
                    continue;
                }
                register_mailbox_routes(mb, &flow_id, &flow_handler, &dyn_storage, &extensions)
                    .await;
                auto_routes += 1;
            }
        }
        info!(
            auto_routes,
            tenants = tenants.len(),
            "Auto-discovered mailbox routes from database"
        );
    }

    // Numbers' destinations (`docs/CONFIGURATION_IN_DATABASE.md` C9f2):
    // every tenant's numbers bound `voicemail`, routed to their owner's
    // mailbox beside the file's routes (none once they moved), read in the
    // background and again every 15 s.
    {
        let storage = Arc::clone(&dyn_storage);
        let flows = Arc::clone(&flow_store);
        let (max, beep) = (
            config.voicemail.max_message_duration,
            config.voicemail.play_beep,
        );
        let file = config
            .voicemail
            .routes
            .iter()
            .map(|r| (r.did.clone(), format!("vm-flow-{}", r.mailbox_id)))
            .collect();
        fcp_sip::number_routes::spawn(
            "Voicemail",
            Arc::clone(&flow_handler),
            file,
            Duration::from_secs(15),
            move || {
                let (storage, flows) = (Arc::clone(&storage), Arc::clone(&flows));
                async move { voicemail_numbers(&storage, &flows, max, beep).await }
            },
        );
    }

    // The number that reaches the voicemail access menu (live).
    route_access_extension(
        &flow_handler,
        &flow_store,
        config.voicemail.access_extension.as_deref(),
    )
    .await?;

    info!(
        voicemail_routes = config.voicemail.routes.len(),
        default_mailbox = config
            .voicemail
            .default_mailbox_id
            .as_deref()
            .unwrap_or("none"),
        access_extension = config
            .voicemail
            .access_extension
            .as_deref()
            .unwrap_or("none"),
        "Voicemail flow routes loaded"
    );

    // 18b. What this node accepts (`docs/CAPACITY_AND_SURVIVABILITY.md`
    // §5). Every limit is optional: a voicemail server that writes no
    // `[admission]` section keeps none, as it always did.
    let admission = Arc::new(fcp_sbc_core::AdmissionController::new(
        config.admission.resolve(),
    ));

    // 19. Create SipMessageHandler — flow_handler = Some(...)
    let handler = Arc::new(
        SipMessageHandler::new(
            Arc::clone(&transaction_manager_ref),
            Arc::clone(&dialog_manager_ref),
            local_uri,
            Some(MediaProfileBuilder::audio_only()),
            local_addr,
            config.media.rtp_port_start,
            None, // registrar = None
            None, // routing_service = None
            Arc::clone(&call_manager),
            Some(Arc::clone(&uac)),
            Some(Arc::clone(&dyn_storage)),
            Some(Arc::clone(&media_manager)),
            Some(fcp_core::config::MediaConfig {
                enabled: true,
                rtp_port_start: config.media.rtp_port_start,
                rtp_port_end: config.media.rtp_port_end,
                public_ip: config.media.public_ip.clone(),
                ..Default::default()
            }),
            Some(Arc::clone(&flow_handler)),
            config.b2bua.clone(),
            outbound_route_provider,
            None,          // No PBX handler
            None,          // No conference handler
            None,          // No queue handler
            None,          // presence_handler
            None,          // cluster_parking
            String::new(), // node_id
        )?
        .with_default_tenant_id(config.service.default_tenant_id)
        .with_admission(Some(
            Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>
        )),
    );
    // The call managers whose forwards say whose call they carry: this
    // server is reached at an address, which names no tenant
    // (`[sip] trusted_edges`, `docs/EDGE_SECURITY.md` §2.3).
    handler.set_trusted_edges(
        fcp_sip::emergency::TrustedEdges::parse(&config.sip.trusted_edges)
            .context("[sip] trusted_edges")?,
    );

    // 19b. How this node leaves service
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): the same sequence whether
    // it starts at `POST /drain` or at SIGTERM, with the messages already
    // spoken saved before the node stops.
    #[cfg(feature = "storage-redis")]
    let announcer = fcp_sbc_core::ClusterAnnouncer::maybe(_cluster_manager.clone());
    #[cfg(not(feature = "storage-redis"))]
    let announcer: Option<Arc<dyn fcp_sip::drain::DrainAnnouncer>> = None;
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        Arc::new(drain::CallersLeavingMessages::new(
            fcp_sip::drain::NodeCalls::new(Arc::clone(&handler), Arc::clone(&call_manager))
                .with_announcer(announcer),
            Arc::clone(&voicemail_service),
        )) as Arc<dyn fcp_sip::drain::DrainTarget>,
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
        config.service.node_id.clone(),
        config.service.drain_wait_secs,
    ));

    // 19c. Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let (calls, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "voicemail")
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
            ("recordings_dir", config.voicemail.recordings_dir.clone()),
            ("greetings_dir", config.voicemail.greetings_dir.clone()),
        ])
        .check(fcp_cluster::Check::tenants(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>
        ))
        .load(move || {
            let drain = Arc::clone(&calls);
            async move {
                std::collections::BTreeMap::from([(
                    "calls".to_string(),
                    drain.carrying().await as u64,
                )])
            }
        })
        .draining(move || leaving.is_draining())
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon());
        if let Some(events) = &config.events.server_url {
            beacon = beacon.check(fcp_cluster::Check::health("events", events));
        }
        let handle = beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

    // 20. Create and start TransportListener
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

    let listener_config = ListenerConfig {
        udp_bind: Some(udp_bind),
        tcp_bind: Some(tcp_bind),
        #[cfg(feature = "tls")]
        tls_bind: None,
        #[cfg(feature = "tls")]
        tls_cert: config.sip.tls_cert_path.clone(),
        #[cfg(feature = "tls")]
        tls_key: config.sip.tls_key_path.clone(),
        #[cfg(feature = "tls")]
        tls_client_ca: None,
        #[cfg(feature = "tls")]
        tls_client_auth: None,
        ws_bind,
        wss_bind,
        // `[sip] tls_cert_path` and `tls_key_path`, and the files they
        // name (L1).
        #[cfg(feature = "tls")]
        tls_source: Some({
            let sip = settings.section(|c: &VoicemailServerConfig| c.sip.clone());
            fcp_sip::listener::TlsSource::new(move || {
                let sip = sip.get();
                fcp_sip::listener::TlsFiles {
                    cert: sip.tls_cert_path.clone(),
                    key: sip.tls_key_path.clone(),
                    ..Default::default()
                }
            })
        }),
    };

    // What one source may send, and the peers that carry many parties'
    // traffic and are exempt (`docs/DEEP_TESTING.md` D2c).
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &VoicemailServerConfig| c.sip.max_messages_per_source),
    )?;
    let exemptions: Exemptions = {
        let members = _cluster_manager.as_ref().map(|cm| cm.sip_peer_check());
        Arc::new(move |sip: &config::SipSection| {
            let mut exempt = fcp_sip::ingress::Exemptions::new().networks(
                "[sip] trusted_sources",
                fcp_sip::emergency::TrustedEdges::parse(&sip.trusted_sources)
                    .context("[sip] trusted_sources")?,
            );
            if let Some(check) = &members {
                exempt = exempt.check("cluster members", Arc::clone(check));
            }
            exempt.install();
            Ok(())
        })
    };
    exemptions(&config.sip)?;

    let handler_dyn: Arc<dyn InboundMessageHandler> =
        Arc::clone(&handler) as Arc<dyn InboundMessageHandler>;
    let mut listener = TransportListener::new(listener_config, handler_dyn);
    listener
        .start()
        .await
        .context("Failed to start transport listeners")?;

    // 21. Spawn TCP response routing task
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
                tracing::error!("Failed to handle inbound TCP response: {}", e);
            }
        }
    });

    // 22. Spawn HTTP server (voicemail health routes)
    let vm_state = Arc::new(health::VoicemailState {
        replica: replica_health.clone(),
        call_manager: Arc::clone(&call_manager),
        flow_handler: Arc::clone(&flow_handler),
        dyn_storage: Arc::clone(&dyn_storage),
        start_time: Instant::now(),
        api_token: settings.section(|c: &VoicemailServerConfig| c.http.api_token.clone()),
        drain: Arc::clone(&drain),
    });
    let http_bind = settings.section(|c: &VoicemailServerConfig| c.http.bind_address);
    tokio::spawn(async move {
        if let Err(e) = health::run_http_server(http_bind, vm_state).await {
            tracing::error!(%e, "HTTP API server exited");
        }
    });

    // 23. Forward the node's events to the events server, and take the
    // admin's mailbox events from it: both started again when its address
    // or token changes (live).
    {
        let event_bus = Arc::clone(&event_bus);
        let node_id = config.service.node_id.clone();
        let tenant = config.service.default_tenant_id;
        let (max_duration, play_beep) = (
            config.voicemail.max_message_duration,
            config.voicemail.play_beep,
        );
        let (flow_store, flow_handler, storage) = (
            Arc::clone(&flow_store),
            Arc::clone(&flow_handler),
            Arc::clone(&dyn_storage),
        );
        fcp_settings::client::respawn(
            settings.section(|c: &VoicemailServerConfig| c.events.clone()),
            move |events: &config::EventsSection| {
                let url = events.server_url.clone()?;
                info!(events_url = %url, "Event forwarding enabled");
                let token = events.auth_token.clone();
                let forwarder = {
                    let (event_bus, url, token, node_id) = (
                        Arc::clone(&event_bus),
                        url.clone(),
                        token.clone(),
                        node_id.clone(),
                    );
                    tokio::spawn(async move {
                        if let Err(e) = run_event_forwarder(event_bus, &url, token, node_id).await {
                            tracing::error!(%e, "Event forwarder task failed");
                        }
                    })
                };
                // The mailbox lifecycle events the admin publishes.
                let ws_url = url
                    .trim_end_matches("/ingest")
                    .trim_end_matches('/')
                    .replace("http://", "ws://")
                    .replace("https://", "wss://");
                let ws_url = events_ws_url(&ws_url, &tenant.to_string());
                let (flow_store, flow_handler, storage) = (
                    Arc::clone(&flow_store),
                    Arc::clone(&flow_handler),
                    Arc::clone(&storage),
                );
                let subscriber = tokio::spawn(async move {
                    run_events_subscriber(
                        &ws_url,
                        token,
                        flow_store,
                        flow_handler,
                        storage,
                        tenant,
                        max_duration,
                        play_beep,
                    )
                    .await;
                });
                info!("Events subscriber started (listening for mailbox lifecycle events)");
                // One handle for both: aborting it stops each.
                Some(tokio::spawn(async move {
                    struct Both(tokio::task::JoinHandle<()>, tokio::task::JoinHandle<()>);
                    impl Drop for Both {
                        fn drop(&mut self) {
                            self.0.abort();
                            self.1.abort();
                        }
                    }
                    let both = Both(forwarder, subscriber);
                    std::future::pending::<()>().await;
                    drop(both);
                }))
            },
        );
    }

    // 24. Log startup summary
    info!(
        udp = %config.sip.udp_bind,
        tcp = %config.sip.tcp_bind,
        http = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        voicemail_routes = config.voicemail.routes.len(),
        default_mailbox = config.voicemail.default_mailbox_id.as_deref().unwrap_or("none"),
        trunks = trunk_set.platform().len(),
        events_forwarding = config.events.server_url.is_some(),
        "fcp-voicemail ready — listening for SIP INVITE messages"
    );

    // Live settings (docs/CONFIGURATION_IN_DATABASE.md C7): what the
    // node holds is told when the admin changes it.
    tokio::spawn(apply_live(
        settings.subscribe(),
        LiveParts {
            voicemail: Arc::clone(&voicemail_service),
            media: Arc::clone(&media_manager),
            replica: replica_health.clone(),
            admission: Arc::clone(&admission),
            handler: Arc::clone(&handler),
            flow_handler: Arc::clone(&flow_handler),
            flow_store: Arc::clone(&flow_store),
            drain: Arc::clone(&drain),
            exemptions: Arc::clone(&exemptions),
        },
    ));

    // 25. Wait for shutdown signal
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("Failed to register SIGTERM handler");

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("Received SIGINT (Ctrl+C), initiating graceful shutdown...");
        }
        _ = sigterm.recv() => {
            info!("Received SIGTERM, initiating graceful shutdown...");
        }
    }

    // 26. Graceful shutdown

    // Leave service before stopping (`docs/CAPACITY_AND_SURVIVABILITY.md`
    // §6): take no new calls, give the callers leaving a message until
    // `drain_wait_secs` to finish, then hang up what is left — saving each
    // message spoken so far. With `drain_wait_secs = 0` — the default —
    // this is what it always was.
    if drain.wait_secs() > 0 || drain.is_draining() {
        fcp_sip::drain::drain_for_shutdown(&drain).await;
    } else {
        drain.start().await;
    }

    // Shutdown cluster manager
    #[cfg(feature = "storage-redis")]
    if let Some(ref cm) = _cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    if let Some(tx) = trunk_shutdown_tx {
        let _ = tx.send(true);
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    listener.stop().await?;
    info!("Shutdown complete");
    Ok(())
}

/// Installs the sources exempt from the per-source SIP limit from
/// `[sip] trusted_sources`, with the cluster's members.
type Exemptions = Arc<dyn Fn(&config::SipSection) -> Result<()> + Send + Sync>;

/// What the node holds that a live change is applied to.
/// The voicemail service's settings: its limits, beep and default
/// greeting taken again when they change (`docs/LIVE_SETTINGS.md` L3).
fn voicemail_config(config: &VoicemailServerConfig) -> VoicemailConfig {
    VoicemailConfig {
        recordings_dir: PathBuf::from(&config.voicemail.recordings_dir),
        greetings_dir: PathBuf::from(&config.voicemail.greetings_dir),
        max_message_duration: config.voicemail.max_message_duration,
        max_messages_per_mailbox: config.voicemail.max_messages_per_mailbox,
        play_beep: config.voicemail.play_beep,
        default_greeting_path: config
            .voicemail
            .default_greeting_path
            .as_ref()
            .map(PathBuf::from),
        message_dirs: Vec::new(),
    }
}

/// The recognizer `[stt]` names, if any.
async fn build_stt(config: &VoicemailServerConfig) -> Result<Option<Arc<fcp_media::SttService>>> {
    match &config.stt {
        Some(stt) => Ok(Some(Arc::new(
            fcp_media::SttService::new(stt.clone())
                .await
                .context("speech recognition")?,
        ))),
        None => Ok(None),
    }
}

struct LiveParts {
    voicemail: Arc<VoicemailService>,
    media: Arc<fcp_media::MediaManager>,
    replica: fcp_storage_postgres::ReplicaHealth,
    admission: Arc<fcp_sbc_core::AdmissionController>,
    handler: Arc<SipMessageHandler>,
    flow_handler: Arc<FlowCallHandler>,
    flow_store: Arc<dyn fcp_flow::FlowStore>,
    drain: Arc<fcp_sip::drain::Drain>,
    exemptions: Exemptions,
}

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// Take each live setting as the admin changes it: admission, the B2BUA's
/// policy (read per call), the default mailbox and the access number, the
/// exempt sources and the drain's wait. The HTTP token is read per request
/// and the event tasks are started again by their own handle.
/// Restart-only settings never reach here changed: the client holds them
/// as the node started.
async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<VoicemailServerConfig>>,
    parts: LiveParts,
) {
    let mut was = settings.borrow_and_update().clone();
    while settings.changed().await.is_ok() {
        let now = settings.borrow_and_update().clone();
        if !same(&was.admission, &now.admission) {
            match parts.admission.update_config(now.admission.resolve()) {
                Ok(()) => info!("Admission limits changed"),
                Err(e) => warn!(error = %e, "[admission] not applied"),
            }
        }
        if !same(&was.b2bua, &now.b2bua) {
            parts.handler.set_b2bua_config(now.b2bua.clone());
            info!("B2BUA settings changed");
        }
        if was.media.codecs != now.media.codecs {
            parts.media.set_allowed_codecs(now.media.codecs.clone());
            info!(codecs = ?now.media.codecs, "The node's codecs changed, for calls from now");
        }
        if was.voicemail.default_mailbox_id != now.voicemail.default_mailbox_id {
            parts.flow_handler.remove_route("_default").await;
            if let Err(e) = route_default_mailbox(
                &parts.flow_handler,
                &parts.flow_store,
                now.voicemail.default_mailbox_id.as_deref(),
                &now.voicemail,
            )
            .await
            {
                warn!(error = %e, "[voicemail] default_mailbox_id not applied");
            }
        }
        if was.voicemail.access_extension != now.voicemail.access_extension {
            if let Some(old) = &was.voicemail.access_extension {
                parts.flow_handler.remove_route(old).await;
            }
            if let Err(e) = route_access_extension(
                &parts.flow_handler,
                &parts.flow_store,
                now.voicemail.access_extension.as_deref(),
            )
            .await
            {
                warn!(error = %e, "[voicemail] access_extension not applied");
            }
        }
        if was.sip.trusted_edges != now.sip.trusted_edges {
            match fcp_sip::emergency::TrustedEdges::parse(&now.sip.trusted_edges) {
                Ok(edges) => parts.handler.set_trusted_edges(edges),
                Err(e) => warn!(error = %e, "[sip] trusted_edges not applied"),
            }
        }
        if was.sip.trusted_sources != now.sip.trusted_sources {
            if let Err(e) = (parts.exemptions)(&now.sip) {
                warn!(error = %e, "[sip] trusted_sources not applied");
            }
        }
        if !same(&was.voicemail, &now.voicemail) {
            parts.voicemail.set_config(voicemail_config(&now));
        }
        if !same(&was.stt, &now.stt) {
            parts.media.stt_slot().rebuild("stt", build_stt(&now)).await;
        }
        parts
            .replica
            .set_max_lag(Duration::from_secs(now.storage.max_replica_lag_secs));
        parts.drain.set_wait_secs(now.service.drain_wait_secs);
        was = now;
    }
}

/// Route `_default` (a call no route matches) to `mailbox`'s flow, made
/// with the node's message length and beep.
async fn route_default_mailbox(
    flow_handler: &FlowCallHandler,
    flow_store: &Arc<dyn fcp_flow::FlowStore>,
    mailbox: Option<&str>,
    voicemail: &config::VoicemailSection,
) -> Result<()> {
    let Some(default_mailbox_id) = mailbox else {
        return Ok(());
    };
    let flow_id = format!("vm-flow-{}", default_mailbox_id);
    let flow_def = build_voicemail_flow(
        &flow_id,
        default_mailbox_id,
        "default",
        voicemail.max_message_duration,
        voicemail.play_beep,
    );
    if flow_store.get_flow(&flow_id).await?.is_none() {
        flow_store.insert_flow(flow_def).await?;
    }
    flow_handler
        .add_route("_default".to_string(), flow_id)
        .await;
    info!(
        default_mailbox_id = %default_mailbox_id,
        "Default voicemail route registered"
    );
    Ok(())
}

/// Route `extension` to the voicemail access menu.
async fn route_access_extension(
    flow_handler: &FlowCallHandler,
    flow_store: &Arc<dyn fcp_flow::FlowStore>,
    extension: Option<&str>,
) -> Result<()> {
    let Some(access_ext) = extension else {
        return Ok(());
    };
    let flow_id = "vm-access-flow";
    let flow_def = build_voicemail_access_flow(flow_id);
    flow_store
        .hold_flow(flow_def)
        .await
        .context("Failed to build the voicemail access flow")?;
    flow_handler
        .add_route(access_ext.to_string(), flow_id.to_string())
        .await;
    info!(
        extension = %access_ext,
        flow_id = %flow_id,
        "Voicemail access route registered"
    );
    Ok(())
}

/// The command line's and environment's overrides (`FCP_VOICEMAIL_*`):
/// pins, which win over the store (`docs/CONFIGURATION_IN_DATABASE.md`
/// §2.3).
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
        .set("storage.database_url", given(&cli.database_url))
        .set("http.api_token", given(&cli.api_token))
        .set("events.auth_token", given(&cli.events_auth_token))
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

/// Build a programmatic voicemail flow: Answer → Voicemail → Hangup
fn build_voicemail_flow(
    flow_id: &str,
    mailbox_id: &str,
    extension: &str,
    max_duration: u32,
    play_beep: bool,
) -> fcp_flow::FlowDefinition {
    use fcp_flow::{FlowDefinition, FlowNode, NodeType};

    let mut nodes = HashMap::new();

    nodes.insert(
        "answer".to_string(),
        FlowNode {
            id: "answer".to_string(),
            name: Some("Answer call".to_string()),
            node_type: NodeType::Answer {
                next: "voicemail".to_string(),
                on_error: None,
            },
        },
    );

    nodes.insert(
        "voicemail".to_string(),
        FlowNode {
            id: "voicemail".to_string(),
            name: Some(format!("Record voicemail for {}", extension)),
            node_type: NodeType::Voicemail {
                mailbox: mailbox_id.to_string(),
                is_busy: false,
                max_duration,
                play_beep,
                next_on_success: "hangup".to_string(),
                next_on_error: Some("hangup".to_string()),
            },
        },
    );

    nodes.insert(
        "hangup".to_string(),
        FlowNode {
            id: "hangup".to_string(),
            name: Some("Hang up".to_string()),
            node_type: NodeType::Hangup { reason: None },
        },
    );

    FlowDefinition {
        id: flow_id.to_string(),
        name: format!("Voicemail: {}", extension),
        description: Some(format!("Auto-generated voicemail flow for {}", extension)),
        version: 1,
        initial_node: "answer".to_string(),
        nodes,
        variables: HashMap::new(),
        tenant_id: None,
        enabled: true,
        created_at: None,
        updated_at: None,
    }
}

/// Build a programmatic voicemail access flow: Answer → VoicemailAccess → Hangup
///
/// The VoicemailAccess node handles the full IVR: PIN entry, message listing,
/// playback, save/delete — all within a single flow node.
fn build_voicemail_access_flow(flow_id: &str) -> fcp_flow::FlowDefinition {
    use fcp_flow::{FlowDefinition, FlowNode, NodeType};

    let mut nodes = HashMap::new();

    nodes.insert(
        "answer".to_string(),
        FlowNode {
            id: "answer".to_string(),
            name: Some("Answer call".to_string()),
            node_type: NodeType::Answer {
                next: "vm_access".to_string(),
                on_error: None,
            },
        },
    );

    nodes.insert(
        "vm_access".to_string(),
        FlowNode {
            id: "vm_access".to_string(),
            name: Some("Voicemail access IVR".to_string()),
            node_type: NodeType::VoicemailAccess {
                mailbox: "{{caller_extension}}".to_string(),
                max_pin_attempts: 3,
                next: "hangup".to_string(),
                on_auth_failure: Some("hangup".to_string()),
            },
        },
    );

    nodes.insert(
        "hangup".to_string(),
        FlowNode {
            id: "hangup".to_string(),
            name: Some("Hang up".to_string()),
            node_type: NodeType::Hangup { reason: None },
        },
    );

    FlowDefinition {
        id: flow_id.to_string(),
        name: "Voicemail Access".to_string(),
        description: Some("Auto-generated voicemail access IVR flow".to_string()),
        version: 1,
        initial_node: "answer".to_string(),
        nodes,
        variables: HashMap::new(),
        tenant_id: None,
        enabled: true,
        created_at: None,
        updated_at: None,
    }
}

/// Create a transport dispatcher with shared TCP pool.
async fn create_transport_dispatcher(
    config: &VoicemailServerConfig,
    tcp_pool: Arc<ConnectionPool>,
) -> Result<Arc<fcp_sip::transport::RealTransportDispatcher>> {
    use fcp_sip::transport::RealTransportDispatcher;

    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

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

    let dispatcher = RealTransportDispatcher::new_with_pool(Some(Arc::new(udp_socket)), tcp_pool);

    Ok(Arc::new(dispatcher))
}

/// Create a UAC for outbound calls.
async fn create_uac(
    config: &VoicemailServerConfig,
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
        // The handler's dialogs, so a call's B-leg goes when the call does.
        .dialog_manager(dialog_manager)
        .resolver(resolver)
        .dispatcher(dispatcher);

    if let Some(cred_provider) = credential_provider {
        builder = builder.credential_provider(cred_provider);
    }

    let integrated_uac = builder.build().context("Failed to build IntegratedUAC")?;

    Ok(Arc::new(SipUserAgentClient::new(Arc::new(integrated_uac))))
}

/// Create a local SIP URI from configuration.
fn create_local_uri(config: &VoicemailServerConfig) -> Result<SipUri> {
    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    if let Some(ref uri_str) = config.sip.local_uri {
        let uri = Uri::parse(uri_str).context("Failed to parse configured local_uri")?;
        return uri
            .as_sip()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Configured local_uri is not a SIP URI"));
    }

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
        format!("sip:voicemail@{}:{}", domain, bind_addr.port())
    } else {
        format!("sip:voicemail@{}", domain)
    };

    let uri = Uri::parse(&uri_str).context("Failed to parse local URI")?;
    uri.as_sip()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Not a SIP URI"))
}

/// Create a media manager from configuration.
async fn create_media_manager(
    config: &VoicemailServerConfig,
) -> Result<Arc<fcp_media::MediaManager>> {
    let media_config = MediaConfig {
        backend: BackendType::Embedded,
        rtp_port_start: config.media.rtp_port_start,
        rtp_port_end: config.media.rtp_port_end,
        public_ip: config.media.public_ip.clone(),
        recording_dir: config.voicemail.recordings_dir.clone(),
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
        rtp_ports = format!(
            "{}-{}",
            config.media.rtp_port_start, config.media.rtp_port_end
        ),
        "Media manager created"
    );

    Ok(Arc::new(manager))
}

/// Derive local IP from bind address string.
fn derive_local_ip(bind_addr: &str) -> String {
    if let Ok(addr) = bind_addr.parse::<std::net::SocketAddr>() {
        if !addr.ip().is_unspecified() {
            return addr.ip().to_string();
        }
    }
    auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
}

/// Auto-detect the local LAN IP by asking the OS which interface routes to the internet.
fn auto_detect_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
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

    let mut stream = event_bus
        .subscribe(EventFilter::new())
        .await
        .context("Failed to subscribe to event bus")?;

    info!(url = %events_url, "Event forwarder started");

    loop {
        match stream.next().await {
            Some(event) => {
                tracing::debug!(?event, "Forwarding event to events server");
                let client = client.clone();
                let url = events_url.to_string();
                let auth_token = auth_token.clone();
                let node_id = node_id.clone();
                tokio::spawn(async move {
                    // Which node raised it: the events server files it
                    // under this on its stream.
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
                match event_bus.subscribe(EventFilter::new()).await {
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

/// Subscribe to the events server WebSocket and handle mailbox lifecycle events.
async fn run_events_subscriber(
    ws_url: &str,
    auth_token: Option<String>,
    flow_store: Arc<dyn fcp_flow::FlowStore>,
    flow_handler: Arc<fcp_sip::flow_handler::FlowCallHandler>,
    storage: Arc<fcp_core::DynStorage>,
    tenant_id: fcp_core::TenantId,
    max_message_duration: u32,
    play_beep: bool,
) {
    use futures_util::StreamExt;

    loop {
        info!(url = %ws_url, "Connecting to events server WebSocket for mailbox events");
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
                            if let Ok(wrapper) = serde_json::from_str::<serde_json::Value>(&text) {
                                if wrapper.get("type").and_then(|t| t.as_str()) == Some("events") {
                                    if let Some(events) =
                                        wrapper.get("events").and_then(|e| e.as_array())
                                    {
                                        for event_val in events {
                                            if let Ok(event) =
                                                serde_json::from_value::<fcp_events::PlatformEvent>(
                                                    event_val.clone(),
                                                )
                                            {
                                                match event {
                                                    fcp_events::PlatformEvent::Voicemail(fcp_events::VoicemailEvent::MailboxCreated { ref mailbox_id, .. }) => {
                                                        info!(mailbox_id = %mailbox_id, "Received MailboxCreated event");
                                                        handle_mailbox_created(
                                                            mailbox_id,
                                                            &flow_store,
                                                            &flow_handler,
                                                            &storage,
                                                            tenant_id,
                                                            max_message_duration,
                                                            play_beep,
                                                        ).await;
                                                    }
                                                    fcp_events::PlatformEvent::Voicemail(fcp_events::VoicemailEvent::MailboxDeleted { ref mailbox_id, .. }) => {
                                                        info!(mailbox_id = %mailbox_id, "Received MailboxDeleted event");
                                                        let flow_id = format!("vm-auto-{}", mailbox_id);
                                                        flow_handler.remove_routes_for_flow(&flow_id).await;
                                                        let _ = flow_store.release_flow(&flow_id).await;
                                                        info!(mailbox_id = %mailbox_id, flow_id = %flow_id, "Removed voicemail routes");
                                                    }
                                                    fcp_events::PlatformEvent::Voicemail(fcp_events::VoicemailEvent::MailboxUpdated { ref mailbox_id, .. }) => {
                                                        info!(mailbox_id = %mailbox_id, "Received MailboxUpdated event");
                                                        // Re-register routes in case enabled/disabled changed
                                                        let flow_id = format!("vm-auto-{}", mailbox_id);
                                                        flow_handler.remove_routes_for_flow(&flow_id).await;
                                                        handle_mailbox_created(
                                                            mailbox_id,
                                                            &flow_store,
                                                            &flow_handler,
                                                            &storage,
                                                            tenant_id,
                                                            max_message_duration,
                                                            play_beep,
                                                        ).await;
                                                    }
                                                    _ => {} // Ignore other events
                                                }
                                            }
                                        }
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
                        _ => {}
                    }
                }
            }
            Err(e) => {
                warn!(%e, "Failed to connect to events server WebSocket");
            }
        }
        // Reconnect after a short delay
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// The numbers bound `voicemail` and the flow of their owner's mailbox
/// each reaches (`fcp_sip::number_routes`), the flow held for it.
async fn voicemail_numbers(
    storage: &Arc<fcp_core::DynStorage>,
    flows: &Arc<dyn fcp_flow::FlowStore>,
    max_message_duration: u32,
    play_beep: bool,
) -> anyhow::Result<std::collections::HashMap<String, String>> {
    use fcp_core::storage::VoicemailStore;
    let mut routes = std::collections::HashMap::new();
    for (binding, number) in
        fcp_sip::number_routes::bound_numbers(storage, fcp_core::BindingType::Voicemail).await?
    {
        let Some(owner) = binding.owner_user_id else {
            continue;
        };
        let Some(mb) = storage
            .get_mailbox_by_user(&owner)
            .await?
            .filter(|mb| mb.enabled)
        else {
            continue;
        };
        let flow_id = format!("vm-auto-{}", mb.id);
        flows
            .hold_flow(build_voicemail_flow(
                &flow_id,
                &mb.id,
                &mb.extension,
                max_message_duration,
                play_beep,
            ))
            .await?;
        for key in fcp_sip::number_routes::number_keys(&number.e164) {
            routes.insert(key, flow_id.clone());
        }
    }
    Ok(routes)
}

/// Handle a MailboxCreated (or MailboxUpdated) event: create flow and register routes.
/// Every name a call for `mb` may arrive under, routed to its flow: the
/// mailbox's id (what the call manager forwards to), its owner's SIP name
/// and extension, the mailbox's own extension, the extensions dialing the
/// owner, and the number on its line with the extensions dialing that.
/// Only the extensions dialing a number were routed once, so a call
/// forwarded as `1002` to a user's extension found no flow (`docs/DEEP_TESTING.md`
/// D8, findings 37–38).
async fn register_mailbox_routes(
    mb: &fcp_core::VoicemailMailbox,
    flow_id: &str,
    flow_handler: &Arc<fcp_sip::flow_handler::FlowCallHandler>,
    storage: &Arc<fcp_core::DynStorage>,
    extensions: &[fcp_core::Extension],
) {
    let mut keys = vec![mb.id.clone(), mb.extension.clone()];
    if let Ok(Some(user)) = storage.get_user_by_id(&mb.user_id).await {
        keys.push(user.sip_name().to_string());
        keys.extend(user.extension.clone());
    }
    let owner = mb.user_id.to_string();
    let mut e164 = None;
    let line = match &mb.line_binding_id {
        Some(id) => storage.get_line_binding(id).await,
        None => Ok(None),
    };
    let phone_number = match line {
        Ok(Some(lb)) => storage
            .get_phone_number(&lb.phone_number_id)
            .await
            .ok()
            .flatten(),
        _ => None,
    };
    if let Some(pn) = &phone_number {
        keys.push(pn.e164.clone());
        keys.extend(pn.e164.strip_prefix('+').map(str::to_string));
        e164 = Some(pn.e164.clone());
    }
    for ext in extensions.iter().filter(|ext| ext.enabled) {
        let dials_mailbox = match &ext.target {
            fcp_core::ExtensionTarget::User(user_id) => user_id.to_string() == owner,
            fcp_core::ExtensionTarget::PhoneNumber(pn_id) => {
                phone_number.as_ref().is_some_and(|pn| pn.id == *pn_id)
            }
            _ => false,
        };
        if dials_mailbox {
            keys.push(ext.number.clone());
        }
    }
    keys.retain(|k| !k.trim().is_empty());
    keys.sort();
    keys.dedup();
    for key in &keys {
        flow_handler
            .add_route(key.clone(), flow_id.to_string())
            .await;
    }
    info!(
        mailbox = %mb.id,
        extension = %mb.extension,
        e164 = ?e164,
        routes = ?keys,
        flow_id = %flow_id,
        "Registered voicemail routes"
    );
}

async fn handle_mailbox_created(
    mailbox_id: &str,
    flow_store: &Arc<dyn fcp_flow::FlowStore>,
    flow_handler: &Arc<fcp_sip::flow_handler::FlowCallHandler>,
    storage: &Arc<fcp_core::DynStorage>,
    tenant_id: fcp_core::TenantId,
    max_message_duration: u32,
    play_beep: bool,
) {
    use fcp_core::storage::ExtensionStore;

    let mb = match storage.get_mailbox(mailbox_id).await {
        Ok(Some(mb)) => mb,
        Ok(None) => {
            warn!(mailbox_id = %mailbox_id, "Mailbox not found in database");
            return;
        }
        Err(e) => {
            warn!(mailbox_id = %mailbox_id, error = %e, "Failed to look up mailbox");
            return;
        }
    };

    if !mb.enabled {
        info!(mailbox_id = %mailbox_id, "Mailbox is disabled, skipping route registration");
        return;
    }

    let flow_id = format!("vm-auto-{}", mb.id);
    let flow_def = build_voicemail_flow(
        &flow_id,
        &mb.id,
        &mb.extension,
        max_message_duration,
        play_beep,
    );

    // Built afresh and held in memory.
    if let Err(e) = flow_store.hold_flow(flow_def).await {
        warn!(flow_id = %flow_id, error = %e, "Failed to build the mailbox's flow");
        return;
    }

    let extensions = match storage.list_extensions(&tenant_id).await {
        Ok(exts) => exts,
        Err(e) => {
            warn!(error = %e, "Failed to list extensions for the mailbox's routes");
            Vec::new()
        }
    };
    register_mailbox_routes(&mb, &flow_id, flow_handler, storage, &extensions).await;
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
