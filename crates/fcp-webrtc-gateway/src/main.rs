//! fcp-webrtc-gw — WebRTC-to-SIP gateway.
//!
//! Puts browsers in conference rooms and on SIP calls: each session owns a
//! WebRTC peer connection (forge-webrtc) and a SIP leg (siphon-rs
//! IntegratedUAC) and relays media between them — audio in the codec both
//! sides negotiated (G.722 or G.711, no transcoding), video packets, and
//! RTCP feedback.
//!
//! The gateway exposes a unified HTTP API:
//! - `/v1/rooms/{room}/join`, `/v1/rooms/*` — room joins (this binary)
//! - `/v1/calls/*` — SIP calls (this binary)
//! - `/v1/webrtc/connections/{id}/answer`, `/ice-candidate` — the browser's
//!   half of a session's signalling (from forge-api)
//! - `/health`, `/v1/sessions`, `/v1/metrics` — from forge-api
//! - `/ready`, `/status`, `/drain` — leaving service
//!   (`docs/CAPACITY_AND_SURVIVABILITY.md` §6)

use anyhow::{Context, Result};
use axum::middleware as axum_middleware;
use axum_server::tls_rustls::RustlsConfig;
use clap::Parser;
use fcp_sip::listener::{InboundMessageHandler, ListenerConfig, TransportListener};
use fcp_sip::prelude::*;
use fcp_sip::transport::ConnectionPool;
use fcp_webrtc_gateway::config::{self, GatewayConfig};
use fcp_webrtc_gateway::inbound::GatewayInboundHandler;
use fcp_webrtc_gateway::placement::ConferencePlacement;
use fcp_webrtc_gateway::session::{SessionConfig, SessionManager};
use fcp_webrtc_gateway::{http_api, sip_client};
use forge_api::middleware::{self, auth::AuthConfig, RateLimiter};
use forge_api::routes;
use forge_api::routes::prometheus::MetricsHandle;
use forge_api::routes::sessions::AppState;
use forge_engine::{SessionManager as ForgeSessionManager, SessionManagerConfig};
use forge_rtp::{PortPool, PortPoolConfig};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceBuilder;
use tracing::info;

/// FCP WebRTC Gateway - Browser-to-SIP Call Bridge
#[derive(Parser, Debug)]
#[command(
    name = "fcp-webrtc-gw",
    version,
    about = "WebRTC-to-SIP gateway for the Ferrous Communications Platform",
    long_about = "Bridges browser WebRTC connections to SIP phones.\n\
                  Provides REST API for WebRTC management and SIP call control\n\
                  with Opus ↔ G.711 media transcoding."
)]
struct Cli {
    /// Path to configuration file
    #[arg(
        short = 'c',
        long = "config",
        value_name = "FILE",
        help = "Path to TOML configuration file",
        env = "FCP_WEBRTC_GW_CONFIG"
    )]
    config: Option<std::path::PathBuf>,

    /// Log level override
    #[arg(
        short = 'l',
        long = "log-level",
        value_name = "LEVEL",
        help = "Override log level (trace, debug, info, warn, error)",
        env = "FCP_WEBRTC_GW_LOG_LEVEL"
    )]
    log_level: Option<String>,

    /// Log format
    #[arg(
        long = "log-format",
        value_name = "FORMAT",
        help = "Log format (json, pretty, compact)",
        env = "FCP_WEBRTC_GW_LOG_FORMAT"
    )]
    log_format: Option<String>,

    /// HTTP bind address override
    #[arg(
        long = "http-bind",
        value_name = "ADDR",
        help = "Override HTTP bind address (e.g., 0.0.0.0:8080)",
        env = "FCP_WEBRTC_GW_HTTP_BIND"
    )]
    http_bind: Option<String>,

    /// SIP bind address override
    #[arg(
        long = "sip-bind",
        value_name = "ADDR",
        help = "Override SIP UDP bind address (e.g., 0.0.0.0:5060)",
        env = "FCP_WEBRTC_GW_SIP_BIND"
    )]
    sip_bind: Option<String>,

    /// Public IP address for RTP/SDP
    #[arg(
        long = "public-ip",
        value_name = "IP",
        help = "Public IP for RTP and SIP (required behind NAT)",
        env = "FCP_WEBRTC_GW_PUBLIC_IP"
    )]
    public_ip: Option<String>,
    /// Load and validate the configuration, print it with every secret
    /// masked, and exit: 0 when the node would start, 1 when a startup
    /// rule refuses it, 2 when it does not parse.
    #[arg(long = "check-config")]
    pub check_config: bool,
    /// `[auth] tokens`, comma-separated from the environment, for a secret store or a compose
    /// `.env` to inject; wins over the file (`docs/SHIP_AND_OPERATE.md`
    /// phase 2).
    #[arg(
        long = "auth-tokens",
        value_name = "TOKEN",
        env = "FCP_WEBRTC_GW_AUTH_TOKENS",
        hide_env_values = true
    )]
    auth_tokens: Option<String>,

    /// `[settings] admin_url`: the admin this node fetches its settings
    /// from (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[arg(
        long = "settings-admin-url",
        value_name = "URL",
        env = "FCP_WEBRTC_GW_SETTINGS_ADMIN_URL"
    )]
    settings_admin_url: Option<String>,

    /// `[settings] token`: the admin's `[settings] node_token`.
    #[arg(
        long = "settings-token",
        value_name = "TOKEN",
        env = "FCP_WEBRTC_GW_SETTINGS_TOKEN",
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
    // rustls 0.23 needs the process to choose a crypto provider before
    // any TLS configuration is built (the HTTPS listener's is); with more
    // than one provider in the dependency graph it will not guess.
    fcp_sip::transport::ensure_crypto_provider();

    // 1. Parse CLI arguments
    let cli = Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C7).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-webrtc-gateway.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<GatewayConfig>(
        "webrtc-gateway",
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
        return fcp_settings::client::check_config::<GatewayConfig>(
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

    let settings = fcp_settings::client::SettingsClient::<GatewayConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`apply_live`, and the handles read per request);
    // restart-only ones stay as they are here until the next start.
    let mut config: GatewayConfig = (*settings.current()).clone();

    // Auto-detect local IP if needed
    if config.sip.local_ip.is_none() {
        let bind_unspecified = config
            .sip
            .udp_bind
            .parse::<std::net::SocketAddr>()
            .map(|a| a.ip().is_unspecified())
            .unwrap_or(true);
        if bind_unspecified {
            if let Some(detected_ip) = sip_client::auto_detect_local_ip() {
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
        Some(ip) => fcp_sip::self_reach::warn_if_unreachable(ip, "fcp-webrtc-gateway").await,
        None => None,
    };

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-webrtc-gw starting"
    );

    // 5. Build forge-api AppState directly (gives us access to WebRtcManager).
    //    The media port range is split: the lower half feeds the relay (ICE
    //    sockets and SIP-side RTP), the upper half forge-api's own media
    //    sessions, so the two pools never bind the same port.
    let (relay_ports, forge_ports) =
        split_port_range(config.media.rtp_port_start, config.media.rtp_port_end)?;
    let relay_range = format!("{}-{}", relay_ports.min_port, relay_ports.max_port);
    let forge_range = format!("{}-{}", forge_ports.min_port, forge_ports.max_port);
    let session_manager_config = SessionManagerConfig {
        port_pool_config: forge_ports,
        ..Default::default()
    };
    let session_manager = ForgeSessionManager::new(session_manager_config, None);
    let forge_pool = session_manager.port_pool();
    let relay_pool = PortPool::new(relay_ports);
    let metrics_handle = Arc::new(MetricsHandle::init());
    let conference_bridge = Arc::new(forge_conference::ConferenceBridge::default());
    let core_event_bus = Arc::new(forge_core::EventBus::new());

    let app_state = Arc::new(AppState::new(
        session_manager,
        metrics_handle,
        conference_bridge,
        std::path::PathBuf::from("/var/lib/fcp/webrtc-gw/recordings"),
        std::path::PathBuf::from("/var/lib/fcp/webrtc-gw/prompts"),
        forge_core::config::default_ai_allowed_endpoints(),
        core_event_bus,
    ));

    // 6. Create SIP stack
    let tcp_pool = Arc::new(ConnectionPool::new());
    let (client_tx, _client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx).await;

    let dispatcher =
        sip_client::create_transport_dispatcher(&config, Arc::clone(&tcp_pool)).await?;

    if let Some(ip) = unreachable_ip {
        dispatcher.advertise_to_siblings(ip);
    }
    let transaction_manager = TransactionManager::new_with_pool(dispatcher.clone(), tcp_pool);
    let transaction_manager_ref = Arc::new(transaction_manager);

    let uac = sip_client::create_uac(&config, transaction_manager_ref.clone(), dispatcher).await?;

    // 7. Determine public IP for SDP
    let public_ip = config
        .media
        .public_ip
        .clone()
        .unwrap_or_else(|| sip_client::derive_local_ip(&config.sip.udp_bind));

    // 8. Cluster membership and conference placement (if configured)
    #[cfg(feature = "storage-redis")]
    let mut cluster_placement = None;
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(|c: &GatewayConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            fcp_cluster::advertised_address(c.http.bind_address, c.sip.local_ip.as_deref()),
            c.http.public_url.clone(),
        )
    });
    #[cfg(feature = "storage-redis")]
    let _cluster_manager = if config.cluster.enabled {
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
                        capabilities: vec!["webrtc".to_string(), "oap_session".to_string()],
                        active_calls: 0,
                        started_at: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        version: env!("CARGO_PKG_VERSION").to_string(),
                        capacity: None,
                        draining: false,
                        // Where a draining peer sends its browsers
                        // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
                        public_url: config.http.public_url.clone(),
                        region: fcp_cluster::resolve_region(config.cluster.region.as_deref()),
                        video_budget: Vec::new(),
                        registering_trunks: Vec::new(),
                        view: None,
                    };
                    let cm = Arc::new(fcp_cluster::ClusterManager::new(redis.clone(), member));
                    cm.reconfigure((*membership.get()).clone());
                    let _handle = cm.start();
                    fcp_settings::client::follow_membership((*cm).clone(), membership.clone());
                    info!("Cluster membership started");
                    cluster_placement = Some(fcp_webrtc_gateway::placement::ClusterPlacement {
                        registry: fcp_cluster::ConferenceRegistry::new(
                            redis,
                            config.service.node_id.clone(),
                        ),
                        members: Arc::clone(cm.members_map()),
                        capacity: parking_lot::RwLock::new(config.conference.node_capacity),
                        region: Box::new({
                            let cm = (*cm).clone();
                            move || cm.region()
                        }),
                        tenant_id: parking_lot::RwLock::new(config.conference.tenant_id.clone()),
                    });
                    Some(cm)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                    None
                }
            }
        } else {
            tracing::warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            None
        }
    } else {
        None
    };

    let placement = {
        let server_uri = config.conference.server_uri.as_deref();
        #[cfg(feature = "storage-redis")]
        let placement = match cluster_placement.take() {
            Some(cluster) => ConferencePlacement::with_cluster(server_uri, cluster),
            None => ConferencePlacement::static_only(server_uri),
        };
        #[cfg(not(feature = "storage-redis"))]
        let placement = ConferencePlacement::static_only(server_uri);
        Arc::new(placement)
    };
    if !placement.is_configured() {
        tracing::warn!(
            "no conference server configured ([conference] server_uri or a cluster); room joins will fail"
        );
    }

    // 8b. Emergency numbers (`docs/CONFIGURATION_IN_DATABASE.md` C9f2):
    // the file's `[e911]` lists (the defaults once they moved) and every
    // tenant's, from the admin that delivers this node's settings, read in
    // the background and again every 15 s.
    let emergency_numbers =
        fcp_webrtc_gateway::emergency::EmergencyNumbers::new(config.e911.lists());
    match (
        settings.mode(),
        config
            .settings
            .admin_url
            .as_deref()
            .filter(|u| !u.trim().is_empty()),
    ) {
        (fcp_settings::client::Mode::Delivered, Some(admin_url)) => {
            fcp_webrtc_gateway::emergency::spawn_fetch(
                emergency_numbers.clone(),
                admin_url.to_string(),
                config.settings.token.clone().unwrap_or_default(),
                Duration::from_secs(15),
            );
        }
        _ => info!("Emergency numbers: the file's [e911] lists alone (no admin delivers settings)"),
    }

    // 9. Sessions: the peer connections, SIP legs and relays.
    let session_cfg = session_config(&config, &public_ip, &emergency_numbers);
    // What this node accepts, and what it refuses
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional:
    // a gateway that writes no `[admission]` section keeps none, as it
    // always did.
    let admission = Arc::new(fcp_sbc_core::AdmissionController::new(
        config.admission.resolve(),
    ));
    // Where a browser is sent when this node leaves service (§6): a
    // serving gateway from the cluster, or nowhere in particular, which
    // tells the browser to come back where it is.
    #[cfg(feature = "storage-redis")]
    let handover: Arc<dyn fcp_webrtc_gateway::session::HandoverAdvice> =
        match _cluster_manager.as_ref() {
            Some(cm) => Arc::new(fcp_webrtc_gateway::drain::ClusterHandover::new(Arc::clone(
                cm,
            ))),
            None => Arc::new(fcp_webrtc_gateway::drain::NoHandover),
        };
    #[cfg(not(feature = "storage-redis"))]
    let handover: Arc<dyn fcp_webrtc_gateway::session::HandoverAdvice> =
        Arc::new(fcp_webrtc_gateway::drain::NoHandover);

    let mut session_manager = SessionManager::new(
        uac,
        app_state.webrtc_manager.clone(),
        relay_pool.clone(),
        Arc::clone(&placement),
        session_cfg,
    )
    .with_admission(Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>)
    .with_handover(handover);
    // Session records (docs/CDR_PIPELINE.md): through the spool to the
    // Redis stream, the only sink a node without a database has.
    #[cfg(feature = "storage-redis")]
    if let Some(writer) = start_cdr(&config).await? {
        session_manager = session_manager.with_cdr(cdr_settings(&config, writer));
    }
    let sessions = Arc::new(session_manager);
    // New sessions take ports from `[media] rtp_port_start`..`rtp_port_end`
    // as they are now, split the same way (`docs/LIVE_SETTINGS.md` L5).
    fcp_settings::client::follow_rtp_range(
        settings.section(|c: &GatewayConfig| (c.media.rtp_port_start, c.media.rtp_port_end)),
        move |start, end| {
            let (relay_pool, forge_pool) = (relay_pool.clone(), forge_pool.clone());
            async move {
                let (relay, forge) = split_port_range(start, end).map_err(|e| e.to_string())?;
                relay_pool.set_range(relay).await;
                forge_pool.set_range(forge).await;
                Ok(())
            }
        },
    );

    // How this node leaves service (`docs/CAPACITY_AND_SURVIVABILITY.md`
    // §6): the same sequence whether it starts at `POST /drain` or at
    // SIGTERM. The browsers in rooms are told where to go as they poll;
    // whatever is left at the deadline is hung up.
    #[cfg(feature = "storage-redis")]
    let announcer =
        fcp_sbc_core::ClusterAnnouncer::maybe(_cluster_manager.as_ref().map(Arc::clone));
    #[cfg(not(feature = "storage-redis"))]
    let announcer: Option<Arc<dyn fcp_sip::drain::DrainAnnouncer>> = None;
    // Its drain, for the events server's webhooks and SNMP traps
    // (`fcpNodeDraining`, `fcpNodeDrained`). Without a Redis it goes
    // nowhere.
    #[cfg(feature = "storage-redis")]
    let drain_events: Arc<dyn fcp_events::EventPublisher> = match &config.storage.redis_url {
        Some(url) => fcp_storage_redis::event_bus::ClusterForward::connect(
            fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            },
            config.service.node_id.clone(),
            fcp_cluster::resolve_region(config.cluster.region.as_deref()),
            fcp_events::is_drain,
        ),
        None => Arc::new(fcp_events::InMemoryEventBus::new()),
    };
    #[cfg(not(feature = "storage-redis"))]
    let drain_events: Arc<dyn fcp_events::EventPublisher> =
        Arc::new(fcp_events::InMemoryEventBus::new());
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        Arc::new(fcp_webrtc_gateway::drain::GatewaySessions::new(
            Arc::clone(&sessions),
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
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "webrtc_gateway")
                .region(fcp_cluster::resolve_region(
                    config.cluster.region.as_deref(),
                ))
                .member(config.cluster.enabled)
                .http(fcp_cluster::advertised_address(
                    config.http.bind_address,
                    config.sip.local_ip.as_deref(),
                ))
                .sip(&config.sip.udp_bind)
                .public_url(config.http.public_url.clone()),
        )
        .membership_now({
            let membership = membership.clone();
            move || (*membership.get()).clone()
        })
        .load(move || {
            let drain = Arc::clone(&load);
            async move {
                std::collections::BTreeMap::from([(
                    "sessions".to_string(),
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

    // What this node is carrying, in the heartbeat: a draining peer picks
    // the emptiest gateway to hand its browsers to, and conference
    // placement reads the same field
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §7).
    #[cfg(feature = "storage-redis")]
    if let Some(cm) = _cluster_manager.as_ref().map(Arc::clone) {
        let sessions = Arc::clone(&sessions);
        let every = Duration::from_secs(config.cluster.heartbeat_interval_secs.max(1));
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                cm.update_active_calls(sessions.live_count().await);
            }
        });
    }

    // 10. Inbound SIP: responses to our INVITEs, BYE from the far end.
    let sip_bind: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid SIP UDP bind address")?;
    // What one source may send, and the peers that carry many parties'
    // traffic and are exempt (`docs/DEEP_TESTING.md` D2c).
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &GatewayConfig| c.sip.max_messages_per_source),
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

    let inbound: Arc<dyn InboundMessageHandler> = Arc::new(GatewayInboundHandler::new(
        transaction_manager_ref,
        Arc::clone(&sessions),
    ));
    let mut sip_listener = TransportListener::new(
        ListenerConfig {
            udp_bind: Some(sip_bind),
            tcp_bind: None,
            tls_bind: None,
            tls_cert: None,
            tls_key: None,
            tls_client_ca: None,
            tls_client_auth: None,
            ws_bind: None,
            wss_bind: None,
            tls_source: None,
        },
        inbound,
    );
    sip_listener
        .start()
        .await
        .context("Failed to start the SIP listener")?;

    // 11. Build combined router: forge-api's routes behind its operator
    //     auth; the gateway's own routes behind theirs (operator or session
    //     token, the join page open); rate limiting and tracing over both.
    // The operator tokens are read per request on both, so a change at
    // the admin is taken at once (live).
    let operator_tokens = settings.section(|c: &GatewayConfig| c.auth.tokens.clone());
    let forge_auth = operator_tokens.clone();
    let forge_router = routes::create_router().with_state(app_state).layer(
        ServiceBuilder::new()
            .layer(axum_middleware::from_fn(
                move |mut request: axum::extract::Request, next: axum_middleware::Next| {
                    request
                        .extensions_mut()
                        .insert(AuthConfig::new(forge_auth.get().iter().cloned()));
                    next.run(request)
                },
            ))
            .layer(axum_middleware::from_fn(middleware::auth::auth_middleware)),
    );
    let gateway_router = http_api::routes(http_api::ApiState {
        sessions: Arc::clone(&sessions),
        drain: Arc::clone(&drain),
        operator_tokens,
        trusted_proxies: settings.section(|c: &GatewayConfig| c.http.trusted_proxies.clone()),
        public_join: settings.section(|c: &GatewayConfig| c.http.public_join),
        serve_join_page: settings.section(|c: &GatewayConfig| c.http.serve_join_page),
    });
    let combined_router = forge_router
        .merge(gateway_router)
        .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024));

    // The rate limiter, made again when its window or count changes
    // (`docs/LIVE_SETTINGS.md` L3): each request takes the one in the
    // slot, a new one starting its counts afresh.
    let new_limiter = |c: &GatewayConfig| {
        RateLimiter::new(
            c.http.rate_limit_requests,
            Duration::from_secs(c.http.rate_limit_window_secs),
            Vec::new(),
        )
    };
    let rate_limiter = fcp_core::live::Slot::new(new_limiter(&config));
    {
        let (rate_limiter, mut limits) = (
            rate_limiter.clone(),
            settings.section(|c: &GatewayConfig| {
                (c.http.rate_limit_requests, c.http.rate_limit_window_secs)
            }),
        );
        tokio::spawn(async move {
            while limits.changed().await.is_ok() {
                let (requests, window) = *limits.get();
                rate_limiter.set(RateLimiter::new(
                    requests,
                    Duration::from_secs(window),
                    Vec::new(),
                ));
            }
        });
    }
    let middleware_stack = ServiceBuilder::new()
        .layer(axum_middleware::from_fn(
            move |mut request: axum::extract::Request, next: axum_middleware::Next| {
                request.extensions_mut().insert(rate_limiter.get());
                next.run(request)
            },
        ))
        .layer(axum_middleware::from_fn(
            middleware::rate_limit::rate_limit_middleware,
        ))
        .layer(middleware::tracing_layer());
    let mut app = combined_router.layer(middleware_stack);

    // CORS judged per request by `[http] enable_cors` and `allowed_origins`
    // as they are now (live): off, or an origin not listed, gets no
    // `Access-Control-Allow-Origin`.
    if config.http.enable_cors && config.http.allowed_origins.is_empty() {
        info!("CORS enabled with empty allowlist; browser cross-origin requests will be blocked");
    }
    let cors =
        settings.section(|c: &GatewayConfig| (c.http.enable_cors, c.http.allowed_origins.clone()));
    app = app.layer(
        tower_http::cors::CorsLayer::new()
            .allow_origin(tower_http::cors::AllowOrigin::predicate(
                move |origin: &axum::http::HeaderValue, _| {
                    let (enabled, origins) = &*cors.get();
                    *enabled
                        && origins
                            .iter()
                            .any(|o| o == "*" || o.as_bytes() == origin.as_bytes())
                },
            ))
            .allow_methods(tower_http::cors::Any)
            .allow_headers(tower_http::cors::Any),
    );

    info!(
        http = %config.http.bind_address,
        sip = %config.sip.udp_bind,
        public_ip = %public_ip,
        relay_ports = %relay_range,
        forge_ports = %forge_range,
        conference = ?config.conference.server_uri,
        srtp = config.conference.srtp,
        "fcp-webrtc-gw ready"
    );
    info!(
        "  Rooms API:  http://{}/v1/rooms/{{room}}/join",
        config.http.bind_address
    );
    if config.http.serve_join_page {
        info!("  Join page:  http://{}/join", config.http.bind_address);
    }
    info!("  Calls API:  http://{}/v1/calls", config.http.bind_address);
    info!(
        "  WebRTC API: http://{}/v1/webrtc/connections/{{id}}/answer",
        config.http.bind_address
    );
    info!("  Health:     http://{}/health", config.http.bind_address);
    info!(
        "  Ready:      http://{}/ready  (503 while draining)",
        config.http.bind_address
    );

    // Live settings (docs/CONFIGURATION_IN_DATABASE.md C7): what the
    // gateway holds is told when the admin changes it.
    tokio::spawn(apply_live(
        settings.subscribe(),
        LiveParts {
            admission: Arc::clone(&admission),
            drain: Arc::clone(&drain),
            exemptions: Arc::clone(&exemptions),
            sessions: Arc::clone(&sessions),
            placement: Arc::clone(&placement),
            public_ip: public_ip.clone(),
            emergency: emergency_numbers.clone(),
        },
    ));

    // 12. Serve with graceful shutdown, for at most
    // `service.shutdown_timeout_secs` (live: read when the stop comes).
    let shutdown_limit = settings.section(|c: &GatewayConfig| c.service.shutdown_timeout_secs);
    let shutdown_notify = Arc::new(Notify::new());
    let shutdown_task = {
        let shutdown_notify = Arc::clone(&shutdown_notify);
        let drain = Arc::clone(&drain);
        tokio::spawn(async move {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("Failed to register SIGTERM handler");

            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    info!("Received SIGINT (Ctrl+C), initiating graceful shutdown...");
                }
                _ = sigterm.recv() => {
                    info!("Received SIGTERM, initiating graceful shutdown...");
                }
            }

            // Leave service before the HTTP server stops
            // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): take no new
            // sessions, and let the browsers in rooms read — from the
            // status they are already polling — that they should join
            // another node. That polling is why the drain runs while the
            // server is still answering. With `drain_wait_secs = 0` —
            // the default — this is what it always was.
            if drain.wait_secs() > 0 || drain.is_draining() {
                fcp_sip::drain::drain_for_shutdown(&drain).await;
            } else {
                drain.start().await;
            }

            info!("Closing the HTTP API");
            shutdown_notify.notify_waiters();
        })
    };

    // Served on `http.bind_address` over TLS when `tls.enabled` says so,
    // following both (`docs/LIVE_SETTINGS.md` L5): a move is served beside
    // the old address for its grace; TLS turned on or off serves the same
    // address again the other way.
    let listening = settings.section(|c: &GatewayConfig| (c.http.bind_address, c.tls.enabled));
    let shutdown =
        fcp_settings::client::Shutdown::on(Arc::clone(&shutdown_notify).notified_owned());
    let listener = tokio::net::TcpListener::bind(config.http.bind_address)
        .await
        .context("Failed to bind HTTP listener")?;
    // The certificate, made the first time TLS is on and kept current with
    // the files after (L1).
    let tls_files = settings.section(|c: &GatewayConfig| {
        let path = |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| p.display().to_string());
        (path(&c.tls.cert), path(&c.tls.key))
    });
    let tls: Arc<tokio::sync::OnceCell<RustlsConfig>> = Arc::new(tokio::sync::OnceCell::new());
    if config.tls.enabled {
        tls.get_or_try_init(|| tls_config(tls_files.clone()))
            .await?;
        info!("HTTPS API listening on {}", config.http.bind_address);
    } else {
        info!("HTTP API listening on {}", config.http.bind_address);
    }
    let stopping = shutdown.clone();
    let serving = fcp_settings::client::serve_following_by(
        "http",
        Some(listener),
        (config.http.bind_address, config.tls.enabled),
        listening,
        |(address, _): &(std::net::SocketAddr, bool)| Some(*address),
        fcp_settings::client::REBIND_GRACE,
        move |listener, (_, secure), stop| {
            let (app, tls, tls_files, shutdown) = (
                app.clone(),
                Arc::clone(&tls),
                tls_files.clone(),
                shutdown.clone(),
            );
            async move {
                if !secure {
                    fcp_core::live::report_rebuild("https", None);
                    if let Err(e) = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                    )
                    .with_graceful_shutdown(shutdown.or(stop))
                    .await
                    {
                        tracing::error!(error = %e, "HTTP server error");
                    }
                    return;
                }
                let rustls = match tls.get_or_try_init(|| tls_config(tls_files)).await {
                    Ok(rustls) => rustls.clone(),
                    Err(e) => {
                        // Nothing served until the settings change: the
                        // listener is not ended, which would be shutdown.
                        tracing::error!(error = %e, "HTTPS cannot be served");
                        fcp_core::live::report_rebuild("https", Some(format!("{e:#}")));
                        shutdown.or(stop).await;
                        return;
                    }
                };
                fcp_core::live::report_rebuild("https", None);
                let server = match listener
                    .into_std()
                    .and_then(|l| axum_server::from_tcp_rustls(l, rustls))
                {
                    Ok(server) => server,
                    Err(e) => {
                        tracing::error!(error = %e, "The HTTPS listener could not start");
                        return;
                    }
                };
                let handle = axum_server::Handle::new();
                let stopping = handle.clone();
                tokio::spawn(async move {
                    // Moved: its connections finish (cut after the grace's
                    // own wait). Shut down: at once, as before.
                    tokio::select! {
                        _ = shutdown.wait() => stopping.shutdown(),
                        _ = stop => stopping.graceful_shutdown(None),
                    }
                });
                if let Err(e) = server
                    .handle(handle)
                    .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                    .await
                {
                    tracing::error!(error = %e, "HTTPS server error");
                }
            }
        },
    );
    fcp_settings::client::within_shutdown_limit(serving, stopping, || {
        Duration::from_secs(*shutdown_limit.get())
    })
    .await;

    shutdown_task.abort();

    sip_listener.stop().await.ok();

    // Shutdown cluster manager
    #[cfg(feature = "storage-redis")]
    if let Some(ref cm) = _cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    // The last sessions' records leave before we do.
    if let Some(writer) = sessions.cdr_writer() {
        writer.flush(Duration::from_secs(5)).await;
    }
    info!("Shutdown complete");
    Ok(())
}

/// The media port range in two halves: the relay's (ICE sockets and
/// SIP-side RTP) and forge-api's media sessions'.
fn split_port_range(start: u16, end: u16) -> Result<(PortPoolConfig, PortPoolConfig)> {
    anyhow::ensure!(
        end > start,
        "media port range {start}-{end}: rtp_port_end must be above rtp_port_start"
    );
    let mid = start + (end - start) / 2;
    let mid = mid & !1;
    let relay = PortPoolConfig::new(start & !1, mid - 1)
        .map_err(|e| anyhow::anyhow!("relay media port range: {e}"))?;
    let forge = PortPoolConfig::new(mid, end)
        .map_err(|e| anyhow::anyhow!("forge-api media port range: {e}"))?;
    Ok((relay, forge))
}

/// HTTPS from `[tls] cert` and `key`, kept current with the settings and
/// the files they name (`docs/LIVE_SETTINGS.md` L1).
async fn tls_config(
    tls: fcp_settings::client::Settings<(Option<String>, Option<String>)>,
) -> Result<RustlsConfig> {
    let (cert, key) = (*tls.get()).clone();
    cert.as_ref()
        .context("tls.enabled is true but tls.cert is not configured")?;
    key.as_ref()
        .context("tls.enabled is true but tls.key is not configured")?;
    let reloading =
        fcp_sip::listener::reloading_https_config("https", move || (*tls.get()).clone())
            .context("Failed to load TLS config")?;
    let rustls = RustlsConfig::from_config(reloading.current());
    let swap = rustls.clone();
    reloading
        .on_swap(move |config| swap.reload_from_config(config))
        .keep_for_process();
    Ok(rustls)
}

fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// What a session takes from the settings when it starts: made again when
/// they change (`docs/LIVE_SETTINGS.md` L3). The public address and the
/// SIP identity are the node's own, taken at startup.
fn session_config(
    config: &GatewayConfig,
    public_ip: &str,
    emergency: &fcp_webrtc_gateway::emergency::EmergencyNumbers,
) -> SessionConfig {
    SessionConfig {
        public_ip: public_ip.to_string(),
        local_uri: sip_client::local_uri_string(config),
        stun_servers: config.webrtc.stun_servers.clone(),
        turn_servers: config
            .webrtc
            .turn_servers
            .iter()
            .map(|t| forge_webrtc::TurnServer::new(&t.uri, &t.username, &t.password))
            .collect(),
        gather_timeout: Duration::from_millis(config.webrtc.gather_timeout_ms),
        ice_timeout: Duration::from_secs(config.webrtc.ice_timeout_secs),
        invite_timeout: Duration::from_secs(config.conference.invite_timeout_secs),
        inactivity_timeout: Duration::from_secs(config.webrtc.inactivity_timeout_secs),
        srtp: config.conference.srtp,
        browser_ice_servers: config
            .webrtc
            .browser_ice_servers
            .iter()
            .map(|s| fcp_webrtc_gateway::session::IceServer {
                urls: s.urls.clone(),
                username: s.username.clone(),
                credential: s.credential.clone(),
            })
            .collect(),
        outbound_proxy: config.sip.outbound_proxy.clone(),
        emergency: emergency.clone(),
    }
}

/// What the gateway's session records name besides the writer.
#[cfg(feature = "storage-redis")]
fn cdr_settings(
    config: &GatewayConfig,
    writer: fcp_sip::CdrWriter,
) -> fcp_webrtc_gateway::session::CdrSettings {
    fcp_webrtc_gateway::session::CdrSettings {
        writer,
        node_id: config.service.node_id.clone(),
        region: config
            .cluster
            .region
            .clone()
            .or_else(|| std::env::var("FCP_REGION").ok()),
        default_tenant: config
            .conference
            .tenant_id
            .as_deref()
            .and_then(|t| t.parse().ok()),
    }
}

/// `[cdr]` as it is now on the gateway (`docs/LIVE_SETTINGS.md` L3): a
/// writer started when it comes to name a spool shipping to the stream,
/// the one running changed in place (a new directory a new spool, the old
/// shipped out), none from when it stops naming one.
#[cfg(feature = "storage-redis")]
async fn follow_cdr(
    sessions: &fcp_webrtc_gateway::session::SessionManager,
    config: &GatewayConfig,
) {
    let wanted = config.cdr.spool_dir.is_some()
        && config.cdr.sink == fcp_cdr::SinkKind::Stream
        && config.storage.redis_url.is_some();
    let result = match (wanted, sessions.cdr_writer()) {
        (true, Some(writer)) => fcp_cdr::reconfigure(&writer, &config.cdr)
            .map(|()| sessions.set_cdr(Some(cdr_settings(config, writer))))
            .map_err(|e| e.to_string()),
        (true, None) => match start_cdr(config).await {
            Ok(Some(writer)) => {
                sessions.set_cdr(Some(cdr_settings(config, writer)));
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) => Err(format!("{e:#}")),
        },
        (false, Some(_)) => {
            sessions.set_cdr(None);
            info!("[cdr] names no spool now: session records are no longer written");
            Ok(())
        }
        (false, None) => Ok(()),
    };
    if let Err(e) = &result {
        tracing::warn!(error = %e, "[cdr] not applied");
    }
    fcp_core::live::report_rebuild("cdr", result.err());
}

/// The gateway's CDR writer, when `[cdr]` asks for one: a spool shipping
/// to the Redis stream. Anything else is refused with a warning, since the
/// gateway has no database to store records itself.
#[cfg(feature = "storage-redis")]
async fn start_cdr(
    config: &fcp_webrtc_gateway::config::GatewayConfig,
) -> anyhow::Result<Option<fcp_sip::CdrWriter>> {
    let cdr = &config.cdr;
    if cdr.spool_dir.is_none() {
        return Ok(None);
    }
    if cdr.sink != fcp_cdr::SinkKind::Stream {
        tracing::warn!("[cdr] spool_dir is set but sink is not \"stream\": the gateway has no database, so it writes no session records");
        return Ok(None);
    }
    let Some(url) = &config.storage.redis_url else {
        tracing::warn!("[cdr] sink = \"stream\" needs storage.redis_url; no session records");
        return Ok(None);
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: url.clone(),
        ..Default::default()
    })
    .await
    .context("Failed to connect to Redis for the CDR stream")?;
    let stream: std::sync::Arc<dyn fcp_cdr::sink::Sink> =
        std::sync::Arc::new(fcp_storage_redis::cdr_stream::RedisCdrStream::new(
            redis,
            config.service.node_id.clone(),
            Duration::from_secs(24 * 3600),
        ));
    let writer =
        fcp_cdr::start_node(cdr, None, Some(stream)).context("Failed to start the CDR spool")?;
    Ok(Some(writer))
}

/// Installs the sources exempt from the per-source SIP limit from
/// `[sip] trusted_sources`, with the cluster's members.
type Exemptions = Arc<dyn Fn(&config::SipSection) -> Result<()> + Send + Sync>;

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// Take each live setting as the admin changes it: admission, the exempt
/// sources and the drain's wait. The operator tokens, trusted proxies and
/// join switches are read per request. Restart-only settings never reach
/// here changed: the client holds them as the node started.
struct LiveParts {
    admission: Arc<fcp_sbc_core::AdmissionController>,
    drain: Arc<fcp_sip::drain::Drain>,
    exemptions: Exemptions,
    sessions: Arc<SessionManager>,
    placement: Arc<ConferencePlacement>,
    public_ip: String,
    emergency: fcp_webrtc_gateway::emergency::EmergencyNumbers,
}

async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<GatewayConfig>>,
    parts: LiveParts,
) {
    let LiveParts {
        admission,
        drain,
        exemptions,
        sessions,
        placement,
        public_ip,
        emergency,
    } = parts;
    let mut was = settings.borrow_and_update().clone();
    while settings.changed().await.is_ok() {
        let now = settings.borrow_and_update().clone();
        // `docs/LIVE_SETTINGS.md` L3: what a session takes when it starts,
        // where a room join goes, and where session records go.
        if !same(&was.webrtc, &now.webrtc)
            || !same(&was.conference, &now.conference)
            || was.sip.outbound_proxy != now.sip.outbound_proxy
        {
            sessions.set_config(session_config(&now, &public_ip, &emergency));
        }
        if !same(&was.conference, &now.conference) {
            placement.set(
                now.conference.server_uri.as_deref(),
                now.conference.node_capacity,
                now.conference.tenant_id.clone(),
            );
        }
        #[cfg(feature = "storage-redis")]
        if !same(&was.cdr, &now.cdr) || was.conference.tenant_id != now.conference.tenant_id {
            follow_cdr(&sessions, &now).await;
        }
        if !same(&was.admission, &now.admission) {
            match admission.update_config(now.admission.resolve()) {
                Ok(()) => info!("Admission limits changed"),
                Err(e) => tracing::warn!(error = %e, "[admission] not applied"),
            }
        }
        if was.sip.trusted_sources != now.sip.trusted_sources {
            if let Err(e) = exemptions(&now.sip) {
                tracing::warn!(error = %e, "[sip] trusted_sources not applied");
            }
        }
        drain.set_wait_secs(now.service.drain_wait_secs);
        was = now;
    }
}

/// The command line's and environment's overrides (`FCP_WEBRTC_GW_*`):
/// pins, which win over the store (`docs/CONFIGURATION_IN_DATABASE.md`
/// §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("sip.udp_bind", given(&cli.sip_bind))
        .set("sip.local_ip", given(&cli.public_ip))
        .set("media.public_ip", given(&cli.public_ip))
        .set(
            "auth.tokens",
            given(&cli.auth_tokens).map(|v| split_tokens(&v)),
        )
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

/// A comma-separated list from the environment, as a token list.
fn split_tokens(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
