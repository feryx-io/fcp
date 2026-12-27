//! fcp-presence-server — Standalone SIP presence server.
//!
//! Deploys presence independently of fcp-call-manager. Tracks user availability
//! via SUBSCRIBE/NOTIFY/PUBLISH, manages watcher subscriptions, and provides
//! a REST API for presence management.

// `fcp_presence::webhook` is deprecated in favour of `fcp-webhooks`; this server
// has not been migrated yet, so it still uses the older in-crate dispatcher.
#![allow(deprecated)]
use anyhow::{Context, Result};
use clap::Parser;
use fcp_events::filter::EventType;
use fcp_events::{EventFilter, EventPublisher, EventSubscriber, InMemoryEventBus};
use fcp_sip::exports::IntegratedUAC;
use fcp_sip::listener::{InboundMessageHandler, ListenerConfig, TransportListener};
use fcp_sip::presence::SipPresenceHandler;
use fcp_sip::transport::ConnectionPool;
use fcp_sip::uac::SipUserAgentClient;
use fcp_sip::{B2buaConfig, CallManager};
use sip_dns::SipResolver;
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use sip_transaction::TransactionManager;
use sip_transport::TransportKind as SipTransportKind;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

mod config;
mod drain;
mod http_api;
mod xcap_server;

use config::PresenceServerConfig;

/// CLI arguments for fcp-presence-server.
#[derive(Parser)]
#[command(
    name = "fcp-presence",
    version,
    about = "Standalone SIP presence server"
)]
struct Cli {
    /// Path to the TOML configuration file.
    #[arg(short, long)]
    config: Option<std::path::PathBuf>,

    /// Override log level (e.g., debug, info, warn, error).
    #[arg(long)]
    log_level: Option<String>,
    /// Load and validate the configuration, print it with every secret
    /// masked, and exit: 0 when the node would start, 1 when a startup
    /// rule refuses it, 2 when it does not parse.
    #[arg(long = "check-config")]
    pub check_config: bool,
    /// `[storage] database_url` from the environment, for a secret store or a compose
    /// `.env` to inject; wins over the file (`docs/SHIP_AND_OPERATE.md`
    /// phase 2).
    #[arg(
        long = "database-url",
        value_name = "URL",
        env = "FCP_PRESENCE_DATABASE_URL",
        hide_env_values = true
    )]
    database_url: Option<String>,

    /// `[http] api_token` from the environment, for a secret store or a compose
    /// `.env` to inject; wins over the file (`docs/SHIP_AND_OPERATE.md`
    /// phase 2).
    #[arg(
        long = "api-token",
        value_name = "TOKEN",
        env = "FCP_PRESENCE_API_TOKEN",
        hide_env_values = true
    )]
    api_token: Option<String>,

    /// `[settings] admin_url`: the admin this node fetches its settings
    /// from (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C6).
    #[arg(
        long = "settings-admin-url",
        value_name = "URL",
        env = "FCP_PRESENCE_SETTINGS_ADMIN_URL"
    )]
    settings_admin_url: Option<String>,

    /// `[settings] token`: the admin's `[settings] node_token`.
    #[arg(
        long = "settings-token",
        value_name = "TOKEN",
        env = "FCP_PRESENCE_SETTINGS_TOKEN",
        hide_env_values = true
    )]
    settings_token: Option<String>,
}

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    let cli = Cli::parse();

    // The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C6).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-presence-server.toml"),
        cli.check_config,
    )?;
    let (file_config, options) = fcp_settings::client::prepare::<PresenceServerConfig>(
        "presence",
        config_path,
        file_text.as_deref(),
        cli.check_config,
        |c| c.service.node_id.clone(),
        |c| c.settings.clone(),
        pins(&cli),
        cli.settings_admin_url.clone(),
        cli.settings_token.clone(),
    )?;
    if cli.check_config {
        return fcp_settings::client::check_config::<PresenceServerConfig>(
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
        init_tracing(&logging);
    }

    let settings = fcp_settings::client::SettingsClient::<PresenceServerConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`apply_live`); restart-only ones stay as they are
    // here until the next start.
    let mut config: PresenceServerConfig = (*settings.current()).clone();

    if config.sip.local_ip.is_none() {
        let bind_unspecified = config
            .sip
            .udp_bind
            .parse::<std::net::SocketAddr>()
            .map(|a| a.ip().is_unspecified())
            .unwrap_or(true);
        if bind_unspecified {
            if let Some(detected_ip) = auto_detect_local_ip() {
                config.sip.local_ip = Some(detected_ip);
            }
        }
    }

    if !set_transport_metrics(Arc::new(TracingTransportMetrics)) {
        warn!("transport metrics already configured");
    }

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-presence starting"
    );

    // Initialize storage
    let StorageResult {
        dyn_storage,
        history_store,
        replica: replica_health,
    } = initialize_storage(&config).await?;
    // The history kept for `[presence] history_days`, swept once an hour
    // (`docs/DEEP_TESTING_2.md` D6: it was kept for ever).
    {
        let days = settings.section(|c: &PresenceServerConfig| c.presence.history_days);
        let history = Arc::clone(&history_store);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                let days = *days.get();
                if days == 0 {
                    continue;
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let before = now.saturating_sub(u64::from(days) * 86_400);
                match history.prune_history_before(before).await {
                    Ok(0) => {}
                    Ok(n) => info!(changes = n, days, "Old presence history deleted"),
                    Err(e) => warn!(error = %e, "The presence history sweep failed"),
                }
            }
        });
    }
    // The replica's lag threshold, taken when it changes
    // (`docs/LIVE_SETTINGS.md` L4).
    {
        let replica = replica_health.clone();
        let mut lag = settings.section(|c: &PresenceServerConfig| c.storage.max_replica_lag_secs);
        tokio::spawn(async move {
            while lag.changed().await.is_ok() {
                replica.set_max_lag(Duration::from_secs(*lag.get()));
            }
        });
    }

    // Create PresenceConfig from our config
    let presence_config = presence_config(&config);

    // Create event bus for presence events + analytics
    let event_bus = Arc::new(fcp_events::InMemoryEventBus::new());

    // Create SIP infrastructure for SUBSCRIBE/PUBLISH/NOTIFY.
    let dialog_manager = Arc::new(fcp_sip::exports::DialogManager::new());
    let tcp_pool = Arc::new(ConnectionPool::new());
    let (client_tx, client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx).await;

    let dispatcher = create_transport_dispatcher(&config, Arc::clone(&tcp_pool)).await?;
    let transaction_manager = Arc::new(TransactionManager::new_with_pool(
        dispatcher.clone(),
        tcp_pool,
    ));
    let uac = create_uac(&config, Arc::clone(&transaction_manager), dispatcher).await?;
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    // Made whenever there is a Redis, so `[cluster] enabled` joins and
    // leaves.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(|c: &PresenceServerConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            fcp_cluster::advertised_address(c.http.bind_address, c.sip.local_ip.as_deref()),
            None,
        )
    });

    // Initialize cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    let _cluster_manager = {
        if let Some(ref url) = config.storage.redis_url {
            match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            })
            .await
            {
                Ok(redis) => {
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
                        capabilities: vec!["presence".to_string(), "blf".to_string()],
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
                    let cm = fcp_cluster::ClusterManager::new(redis, member).with_event_publisher(
                        event_bus.clone() as Arc<dyn fcp_events::EventPublisher>,
                    );
                    cm.reconfigure((*membership.get()).clone());
                    let _handle = cm.start();
                    fcp_settings::client::follow_membership(cm.clone(), membership.clone());
                    if config.cluster.enabled {
                        info!("Cluster membership started");
                    }
                    Some(Arc::new(cm))
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                    None
                }
            }
        } else {
            if config.cluster.enabled {
                tracing::warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            }
            None
        }
    };

    // Create PresenceManager
    let mut manager = fcp_presence::PresenceManager::new(
        presence_config,
        Some(event_bus.clone() as Arc<dyn fcp_events::EventPublisher>),
    );

    // Set up resource list store
    manager.set_resource_list_store(Arc::clone(dyn_storage.resource_list_store()));

    let call_manager = Arc::new(CallManager::with_storage_and_events(
        Arc::clone(&dyn_storage),
        Arc::clone(&event_bus) as Arc<dyn EventPublisher>,
    ));
    let local_uri = create_local_uri(&config)?;
    let local_addr = derive_local_addr(&config)?;
    // What this node accepts, and what a draining one grants
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5, §6). Every limit is
    // optional: a presence server that writes no `[admission]` section
    // keeps none, as it always did.
    let admission = Arc::new(fcp_sbc_core::AdmissionController::new(
        config.admission.resolve(),
    ));
    let node_admission: Arc<dyn fcp_sip::admission::NodeAdmission> = Arc::clone(&admission) as _;
    let concrete_presence_handler = Arc::new({
        let handler = SipPresenceHandler::new(
            manager.clone(),
            Arc::clone(&uac),
            config.service.default_tenant_id,
            config.presence.default_subscription_expiry_secs,
        )
        // Whose presence a request is about: its domain's tenant.
        .with_tenant_store(Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>)
        .with_identity(Arc::clone(&dyn_storage))
        .with_admission(Some(Arc::clone(&node_admission)))
        .with_digest_uri_check(config.sip.digest_uri_check);
        if config.sip.auth_enabled {
            handler.with_digest_auth(
                Arc::clone(&dyn_storage) as Arc<dyn fcp_core::CredentialStore>,
                config.sip.realm.clone(),
            )
        } else {
            handler
        }
    });
    let presence_handler: Arc<dyn fcp_sip::presence::PresenceHandler> =
        Arc::clone(&concrete_presence_handler) as Arc<dyn fcp_sip::presence::PresenceHandler>;
    let handler = Arc::new(
        fcp_sip::handler::SipMessageHandler::new(
            Arc::clone(&transaction_manager),
            Arc::clone(&dialog_manager),
            local_uri,
            None,
            local_addr,
            10000,
            None,
            None,
            call_manager,
            Some(Arc::clone(&uac)),
            Some(Arc::clone(&dyn_storage)),
            None,
            None,
            None,
            B2buaConfig::default(),
            None,
            None,
            None,
            None,
            Some(Arc::clone(&presence_handler)),
            None,
            config.service.node_id.clone(),
        )?
        .with_default_tenant_id(config.service.default_tenant_id)
        .with_admission(Some(Arc::clone(&node_admission))),
    );

    // How this node leaves service
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): the same sequence whether
    // it starts at `POST /drain` or at SIGTERM, and the watchers are what
    // it waits for.
    #[cfg(feature = "storage-redis")]
    let announcer =
        fcp_sbc_core::ClusterAnnouncer::maybe(_cluster_manager.as_ref().map(Arc::clone));
    #[cfg(not(feature = "storage-redis"))]
    let announcer: Option<Arc<dyn fcp_sip::drain::DrainAnnouncer>> = None;
    // Its drain on its own bus and, for the events server's webhooks and
    // SNMP traps (`fcpNodeDraining`, `fcpNodeDrained`), on the cluster's
    // Redis beside it.
    let drain_events: Arc<dyn fcp_events::EventPublisher> =
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>;
    #[cfg(feature = "storage-redis")]
    let drain_events: Arc<dyn fcp_events::EventPublisher> = match &config.storage.redis_url {
        Some(url) => Arc::new(fcp_events::Both::new(
            drain_events,
            fcp_storage_redis::event_bus::ClusterForward::connect(
                fcp_storage_redis::RedisConfig {
                    url: url.clone(),
                    ..Default::default()
                },
                config.service.node_id.clone(),
                fcp_cluster::resolve_region(config.cluster.region.as_deref()),
                fcp_events::is_drain,
            ),
        )),
        None => drain_events,
    };
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&node_admission),
        Arc::new(drain::Subscriptions::new(
            manager.clone(),
            Arc::clone(&concrete_presence_handler),
            announcer,
        )) as Arc<dyn fcp_sip::drain::DrainTarget>,
        drain_events,
        config.service.node_id.clone(),
        config.service.drain_wait_secs,
    ));

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let (load, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "presence")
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
        // The cluster's sign-in security (docs/SIGN_IN_SECURITY.md).
        .auth_blocks(fcp_sip::auth_block::control)
        .check(fcp_cluster::Check::tenants(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>
        ))
        .load(move || {
            let drain = Arc::clone(&load);
            async move {
                std::collections::BTreeMap::from([(
                    "subscriptions".to_string(),
                    drain.carrying().await as u64,
                )])
            }
        })
        .draining(move || leaving.is_draining())
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon());
        let handle = beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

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
        tls_bind: None,
        tls_cert: config.sip.tls_cert_path.clone(),
        tls_key: config.sip.tls_key_path.clone(),
        tls_client_ca: None,
        tls_client_auth: None,
        ws_bind,
        wss_bind,
        // `[sip] tls_cert_path` and `tls_key_path`, and the files they
        // name (L1).
        tls_source: Some({
            let sip = settings.section(|c: &PresenceServerConfig| c.sip.clone());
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
        settings.section(|c: &PresenceServerConfig| c.sip.max_messages_per_source),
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
    // A source that keeps failing authentication is blocked
    // (`docs/EDGE_SECURITY.md` §2.8).
    fcp_sip::auth_block::install(
        config.sip.max_auth_failures_per_source,
        config.sip.auth_block_secs,
    );

    let handler_dyn: Arc<dyn InboundMessageHandler> =
        Arc::clone(&handler) as Arc<dyn InboundMessageHandler>;
    let mut listener = TransportListener::new(listener_config, handler_dyn);
    listener
        .start()
        .await
        .context("Failed to start transport listeners")?;

    let handler_clone = Arc::clone(&handler);
    let mut client_rx = client_rx;
    tokio::spawn(async move {
        while let Some(packet) = client_rx.recv().await {
            let txn_transport = match packet.transport() {
                SipTransportKind::Udp => sip_transaction::TransportKind::Udp,
                SipTransportKind::Tcp => sip_transaction::TransportKind::Tcp,
                SipTransportKind::Tls => sip_transaction::TransportKind::Tls,
                SipTransportKind::Ws => sip_transaction::TransportKind::Ws,
                SipTransportKind::Wss => sip_transaction::TransportKind::Wss,
                SipTransportKind::Sctp => sip_transaction::TransportKind::Sctp,
                SipTransportKind::TlsSctp => sip_transaction::TransportKind::TlsSctp,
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

    // Redis clustering (if configured)
    #[cfg(feature = "redis")]
    if let Some(ref redis_config) = config.redis {
        setup_redis(&mut manager, redis_config, &config.service.node_id).await?;
    }

    // Start presence analytics consumer using durable shared storage.
    let _analytics_handle = fcp_presence::analytics::spawn_analytics_consumer(
        event_bus.clone() as Arc<dyn fcp_events::EventSubscriber>,
        Arc::clone(&history_store),
    );

    // Start webhook dispatcher (if configured and webhook feature enabled)
    #[cfg(feature = "webhook")]
    let webhook_dispatcher = {
        // Made always, delivering while `[webhooks] enabled`, its timings
        // and switch followed (`docs/LIVE_SETTINGS.md` L4).
        let wh = config.webhooks.clone().unwrap_or_default();
        let d = Arc::new(fcp_presence::webhook::WebhookDispatcher::new(
            wh.max_retries,
            wh.base_delay_ms,
            wh.max_delay_ms,
        ));
        d.configure(
            wh.enabled,
            wh.max_retries,
            wh.base_delay_ms,
            wh.max_delay_ms,
        );
        let _handle = fcp_presence::webhook::spawn_webhook_consumer(
            event_bus.clone() as Arc<dyn fcp_events::EventSubscriber>,
            Arc::clone(&d),
        );
        {
            let d = Arc::clone(&d);
            let mut section =
                settings.section(|c: &PresenceServerConfig| c.webhooks.clone().unwrap_or_default());
            tokio::spawn(async move {
                while section.changed().await.is_ok() {
                    let wh = section.get();
                    d.configure(
                        wh.enabled,
                        wh.max_retries,
                        wh.base_delay_ms,
                        wh.max_delay_ms,
                    );
                    info!(enabled = wh.enabled, "Webhook settings changed");
                }
            });
        }
        Some(d)
    };
    #[cfg(not(feature = "webhook"))]
    let _webhook_dispatcher: Option<()> = None;

    // Start background expiry cleanup and NOTIFY retry processing.
    let cleanup_manager = manager.clone();
    // Its interval read each time, so a change is taken at the next sweep.
    let cleanup_every =
        settings.section(|c: &PresenceServerConfig| c.presence.cleanup_interval_secs);
    let cleanup_presence_handler = Arc::clone(&presence_handler);
    let cleanup_concrete_handler = Arc::clone(&concrete_presence_handler);
    let mut shutdown_rx = manager.shutdown_receiver();
    tokio::spawn(async move {
        let mut retry_interval = tokio::time::interval(Duration::from_secs(10));
        let mut next_sweep =
            tokio::time::Instant::now() + Duration::from_secs((*cleanup_every.get()).max(1));
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(next_sweep) => {
                    next_sweep = tokio::time::Instant::now()
                        + Duration::from_secs((*cleanup_every.get()).max(1));
                    let expired = cleanup_manager.cleanup_expired_watchers();
                    if !expired.is_empty() {
                        if let Err(e) = cleanup_presence_handler
                            .send_terminated_notifies(&expired, "timeout")
                            .await
                        {
                            warn!(error = %e, "Failed to send terminated NOTIFYs for expired watchers");
                        }
                    }
                    cleanup_manager.cleanup_expired_subscriptions_from_store().await;
                    cleanup_manager.check_publish_expiry_warnings().await;
                    cleanup_manager.cleanup_expired_publishes().await;
                }
                _ = retry_interval.tick() => {
                    cleanup_concrete_handler.process_retry_queue().await;
                }
                _ = shutdown_rx.changed() => {
                    break;
                }
            }
        }
    });

    // Send NOTIFYs whenever presence state changes.
    {
        let event_bus_notify = Arc::clone(&event_bus);
        let notifier_handler = Arc::clone(&presence_handler);
        tokio::spawn(async move {
            run_presence_notifier(event_bus_notify, notifier_handler).await;
        });
    }

    // Start HTTP API
    let app_state = Arc::new(http_api::AppState {
        manager: manager.clone(),
        drain: Arc::clone(&drain),
        replica: replica_health,
        sip_handler: Some(Arc::clone(&concrete_presence_handler)),
        start_time: Instant::now(),
        api_token: settings.section(|c: &PresenceServerConfig| c.http.api_token.clone()),
        resource_list_store: Arc::clone(dyn_storage.resource_list_store()),
        tenant_store: Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>,
        default_tenant_id: config.service.default_tenant_id,
        history_store: Some(Arc::clone(&history_store)),
        #[cfg(feature = "webhook")]
        webhook_dispatcher,
    });

    // The routes, with XCAP under its root while `[xcap] enabled`, made
    // again when that changes (`docs/LIVE_SETTINGS.md` L4); each request
    // goes to the router as it is.
    let xcap = settings.section(|c: &PresenceServerConfig| match &c.xcap {
        // No `[xcap]`: on, at its default root.
        None => Some("/xcap-root".to_string()),
        Some(x) => x.enabled.then(|| x.root_path.clone()),
    });
    let current = fcp_core::live::Slot::new(http_api::router(
        Arc::clone(&app_state),
        xcap.get().as_deref(),
    ));
    {
        let (current, app_state, mut xcap) = (current.clone(), Arc::clone(&app_state), xcap);
        tokio::spawn(async move {
            while xcap.changed().await.is_ok() {
                let root = xcap.get();
                current.set(http_api::router(Arc::clone(&app_state), root.as_deref()));
                info!(xcap = ?root, "XCAP routes changed");
            }
        });
    }
    let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let router = current.get();
        async move {
            use tower::ServiceExt;
            match router.oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
    });
    let http_bind = config.http.bind_address;
    // The address followed (`docs/LIVE_SETTINGS.md` L5).
    let http_address = settings.section(|c: &PresenceServerConfig| c.http.bind_address);

    let http_handle = tokio::spawn(async move {
        let listener = tokio::net::TcpListener::bind(http_bind)
            .await
            .expect("Failed to bind HTTP listener");
        info!(bind = %http_bind, "HTTP API listening");
        fcp_settings::client::serve_following(
            "http",
            listener,
            http_address,
            fcp_settings::client::REBIND_GRACE,
            move |listener, stop| {
                let router = router.clone();
                async move {
                    let _ = axum::serve(listener, router)
                        .with_graceful_shutdown(stop)
                        .await;
                }
            },
        )
        .await;
    });

    // Log startup summary
    info!(
        udp = %config.sip.udp_bind,
        tcp = %config.sip.tcp_bind,
        http = %config.http.bind_address,
        storage = "postgres",
        redis = config.redis.is_some(),
        "fcp-presence ready"
    );

    // Live settings (docs/CONFIGURATION_IN_DATABASE.md C6): what the
    // server holds is told when the admin changes it.
    tokio::spawn(apply_live(
        settings.subscribe(),
        LiveParts {
            admission: Arc::clone(&admission),
            manager: manager.clone(),
            handler: Arc::clone(&concrete_presence_handler),
            storage: Arc::clone(&dyn_storage),
            drain: Arc::clone(&drain),
            exemptions: Arc::clone(&exemptions),
        },
    ));

    // Wait for shutdown signal
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("Failed to register SIGTERM handler")?;

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("Received SIGINT, shutting down...");
        }
        _ = sigterm.recv() => {
            info!("Received SIGTERM, shutting down...");
        }
    }

    // Leave service before stopping (`docs/CAPACITY_AND_SURVIVABILITY.md`
    // §6): take no new subscriptions, grant short ones so the watchers
    // still here come back on a node that is serving, and tell whoever is
    // left — `terminated;reason=probation` — at the deadline. With
    // `drain_wait_secs = 0` — the default — this is what it always was:
    // every watcher told at once.
    fcp_sip::drain::drain_for_shutdown(&drain).await;

    // Shutdown cluster manager
    #[cfg(feature = "storage-redis")]
    if let Some(ref cm) = _cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    manager.shutdown().await;
    listener.stop().await?;
    http_handle.abort();
    info!("Shutdown complete");

    Ok(())
}

/// Installs the sources exempt from the per-source SIP limit from
/// `[sip] trusted_sources`, with the cluster's members.
type Exemptions = Arc<dyn Fn(&config::SipSection) -> Result<()> + Send + Sync>;

/// What the server holds that a live change is applied to.
struct LiveParts {
    admission: Arc<fcp_sbc_core::AdmissionController>,
    manager: fcp_presence::PresenceManager,
    handler: Arc<SipPresenceHandler>,
    storage: Arc<fcp_core::storage::DynStorage>,
    drain: Arc<fcp_sip::drain::Drain>,
    exemptions: Exemptions,
}

/// The presence service's limits and timers, as `fcp-presence` takes them.
fn presence_config(config: &PresenceServerConfig) -> fcp_presence::PresenceConfig {
    fcp_presence::PresenceConfig {
        // The presence server is presence: always on (the call manager's
        // `[presence] enabled` switches its own).
        enabled: true,
        max_presentities: config.presence.max_presentities,
        max_subscriptions: config.presence.max_subscriptions,
        default_subscription_expiry_secs: config.presence.default_subscription_expiry_secs,
        cleanup_interval_secs: config.presence.cleanup_interval_secs,
        ..Default::default()
    }
}

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// Take each live setting as the admin changes it: admission, the presence
/// service's limits and the handler's default expiry, digest
/// authentication (on or off, its realm and URI check), the exempt sources,
/// the authentication block and the drain's wait. Restart-only settings
/// never reach here changed: the client holds them as the node started.
async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<PresenceServerConfig>>,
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
        if !same(&was.presence, &now.presence) {
            parts.manager.update_config(presence_config(&now));
            parts
                .handler
                .reconfigure(now.presence.default_subscription_expiry_secs);
            info!("Presence settings changed");
        }
        let auth = |c: &PresenceServerConfig| {
            (
                c.sip.auth_enabled,
                c.sip.realm.clone(),
                c.sip.digest_uri_check,
            )
        };
        if auth(&was) != auth(&now) {
            parts.handler.set_digest_auth(
                now.sip
                    .auth_enabled
                    .then(|| Arc::clone(&parts.storage) as Arc<dyn fcp_core::CredentialStore>),
                now.sip.realm.clone(),
                now.sip.digest_uri_check,
            );
            info!(
                auth = now.sip.auth_enabled,
                realm = %now.sip.realm,
                "SUBSCRIBE and PUBLISH authentication changed"
            );
        }
        if was.sip.trusted_sources != now.sip.trusted_sources {
            if let Err(e) = (parts.exemptions)(&now.sip) {
                warn!(error = %e, "[sip] trusted_sources not applied");
            }
        }
        if (
            was.sip.max_auth_failures_per_source,
            was.sip.auth_block_secs,
        ) != (
            now.sip.max_auth_failures_per_source,
            now.sip.auth_block_secs,
        ) {
            if let Some(control) = fcp_sip::auth_block::control() {
                control.configure(&fcp_core::sign_in_security::SipBlockSettings::from_toml(
                    now.sip.max_auth_failures_per_source,
                    now.sip.auth_block_secs,
                ));
            }
        }
        parts.drain.set_wait_secs(now.service.drain_wait_secs);
        was = now;
    }
}

/// The command line's and environment's overrides (`FCP_PRESENCE_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("storage.database_url", given(&cli.database_url))
        .set("http.api_token", given(&cli.api_token))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    pins
}

/// What the server keeps in Postgres.
struct StorageResult {
    dyn_storage: Arc<fcp_core::storage::DynStorage>,
    /// What `/ready` says about the read replica.
    replica: fcp_storage_postgres::ReplicaHealth,
    history_store: Arc<dyn fcp_core::storage::PresenceHistoryStore>,
}

/// Initialize PostgreSQL storage backend based on configuration.
async fn initialize_storage(config: &PresenceServerConfig) -> Result<StorageResult> {
    use fcp_storage_postgres::{PostgresConfig, PostgresStorage};

    let pg_config = PostgresConfig {
        connection_string: config.storage.database_url.clone(),
        read_replica_url: config.storage.read_replica_url.clone(),
        max_replica_lag: Duration::from_secs(config.storage.max_replica_lag_secs),
        max_connections: config.storage.max_connections,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    };

    let storage = PostgresStorage::new(pg_config)
        .await
        .context("Failed to initialize PostgreSQL storage")?;

    let storage = Arc::new(storage);

    info!("PostgreSQL storage initialized successfully");
    Ok(StorageResult {
        replica: fcp_storage_postgres::ReplicaHealth::of(storage.clone()),
        dyn_storage: Arc::new(fcp_core::storage::DynStorage::from_all_in_one(
            storage.clone(),
        )),
        history_store: storage,
    })
}

/// Set up Redis Pub/Sub for cross-node clustering.
#[cfg(feature = "redis")]
async fn setup_redis(
    manager: &mut fcp_presence::PresenceManager,
    redis_config: &config::RedisSection,
    node_id: &str,
) -> Result<()> {
    use fcp_presence::redis_pubsub::RedisPresencePubSub;

    let pubsub = RedisPresencePubSub::new(
        &redis_config.url,
        Some(
            redis_config
                .node_id
                .clone()
                .unwrap_or_else(|| node_id.to_string()),
        ),
    )?;
    info!(
        node_id = %pubsub.node_id(),
        redis_url = %redis_config.url,
        "Redis Pub/Sub initialized"
    );
    manager.set_pubsub(Arc::new(pubsub));

    // Start the pubsub listener
    let handle = manager.run_pubsub_listener().await?;
    info!("Redis Pub/Sub listener started");

    // Detach the handle (it runs until shutdown)
    drop(handle);

    Ok(())
}

fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// Create a transport dispatcher with a shared TCP pool.
async fn create_transport_dispatcher(
    config: &PresenceServerConfig,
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

/// Create a UAC for outbound NOTIFY delivery.
async fn create_uac(
    config: &PresenceServerConfig,
    transaction_manager: Arc<TransactionManager>,
    dispatcher: Arc<fcp_sip::transport::RealTransportDispatcher>,
) -> Result<Arc<SipUserAgentClient>> {
    let local_uri = create_local_uri(config)?;
    let local_addr = derive_local_addr(config)?;
    let resolver = Arc::new(SipResolver::from_system().context("Failed to create DNS resolver")?);

    let mut builder = IntegratedUAC::builder();
    builder = builder
        .local_uri(local_uri.as_str())?
        .local_addr(&local_addr)?
        .via_advertised_addr(&local_addr)?
        .transaction_manager(transaction_manager)
        .resolver(resolver)
        .dispatcher(dispatcher);

    let integrated_uac = builder.build().context("Failed to build IntegratedUAC")?;
    Ok(Arc::new(SipUserAgentClient::new(Arc::new(integrated_uac))))
}

fn create_local_uri(config: &PresenceServerConfig) -> Result<fcp_sip::exports::SipUri> {
    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    if let Some(ref uri_str) = config.sip.local_uri {
        let uri = fcp_sip::exports::Uri::parse(uri_str)
            .context("Failed to parse configured local_uri")?;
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
            .filter(|ip| !ip.is_empty())
            .cloned()
            .unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        bind_addr.ip().to_string()
    };

    let uri_str = if bind_addr.port() != 0 && bind_addr.port() != 5060 {
        format!("sip:presence@{}:{}", domain, bind_addr.port())
    } else {
        format!("sip:presence@{}", domain)
    };

    let uri = fcp_sip::exports::Uri::parse(&uri_str).context("Failed to parse local URI")?;
    uri.as_sip()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Not a SIP URI"))
}

fn derive_local_addr(config: &PresenceServerConfig) -> Result<String> {
    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;
    let port = if bind_addr.port() == 0 {
        5060
    } else {
        bind_addr.port()
    };

    let host = if let Some(ref local_ip) = config.sip.local_ip {
        local_ip.clone()
    } else if bind_addr.ip().is_unspecified() {
        auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        bind_addr.ip().to_string()
    };

    Ok(format!("{}:{}", host, port))
}

fn auto_detect_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:53").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_unspecified() || addr.ip().is_loopback() {
        return None;
    }
    Some(addr.ip().to_string())
}

async fn run_presence_notifier(
    event_bus: Arc<InMemoryEventBus>,
    presence_handler: Arc<dyn fcp_sip::presence::PresenceHandler>,
) {
    use fcp_events::PlatformEvent;

    let filter = EventFilter::new().types(vec![EventType::Presence]);
    let mut stream = match event_bus.subscribe(filter.clone()).await {
        Ok(stream) => stream,
        Err(e) => {
            tracing::error!(%e, "Failed to subscribe to event bus for presence NOTIFY");
            return;
        }
    };

    loop {
        match stream.next().await {
            Some(event) => match &event {
                PlatformEvent::Presence(fcp_events::PresenceEvent::StatusChanged {
                    aor,
                    tenant_id,
                    ..
                })
                | PlatformEvent::Presence(fcp_events::PresenceEvent::DialogChanged {
                    aor,
                    tenant_id,
                    ..
                }) => {
                    if let Err(e) = presence_handler.notify_watchers(aor, tenant_id).await {
                        warn!(aor = %aor, error = %e, "Failed to notify watchers");
                    }
                }
                _ => {}
            },
            None => {
                warn!("Presence NOTIFY stream ended, resubscribing...");
                tokio::time::sleep(Duration::from_millis(100)).await;
                match event_bus.subscribe(filter.clone()).await {
                    Ok(new_stream) => stream = new_stream,
                    Err(e) => warn!(error = %e, "Failed to resubscribe presence NOTIFY stream"),
                }
            }
        }
    }
}
