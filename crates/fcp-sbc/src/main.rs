//! fcp-sbc — Session Border Controller for the Ferrous Communications Platform.
//!
//! Enforces IP ACLs, message size limits, rate limiting, and admission control
//! before delegating to the inner B2BUA SipMessageHandler. Supports trunk
//! routing, health monitoring, and topology hiding.

use anyhow::{Context, Result};
use clap::Parser;
use fcp_sip::prelude::*;
use fcp_sip::registrar::FcpRegistrar;
use fcp_sip::service::{DialogService, TransactionService};
use fcp_sip::transport::ConnectionPool;
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

mod admin;
mod cli;
mod config;
mod drain;
mod enforcement;
mod health;
mod hmr_dispatcher;
mod hooks;
mod live;
mod local_capture;
mod metrics;
mod nat;
mod peer_trunks;
mod recording_store;
mod registration_store;
mod siprec;
mod slot;
mod srtp;
mod stir_shaken;
mod topology;

use cli::Cli;
use enforcement::SbcEnforcementHandler;
use fcp_sbc_core::admission::AdmissionController;
use fcp_sbc_core::health_probes;
use fcp_sbc_core::trunk_auth;
use fcp_sbc_core::trunk_health::TrunkHealthMonitor;
use fcp_sbc_core::trunk_registration::{self, TrunkRegistrar};
use fcp_sbc_core::trunk_router::TrunkRouter;
use fcp_sbc_core::CpsChecker;
use health::HealthState;
use hooks::SbcEventHooks;
use metrics::SbcRuntimeMetrics;
use registration_store::InMemoryRegistrationStore;

/// Each runtime worker's stack, as the call manager's: the SBC runs the
/// same call path (`fcp_sip`'s forking, plan and appearance steps), and a
/// debug build's frames overflowed tokio's 2 MiB default sending a call
/// down a site's flow (fcp-link's calls test). Eight leaves room.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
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
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C6).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-sbc.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (_file_config, options) = fcp_settings::client::prepare::<config::SbcDeployConfig>(
        "sbc",
        config_path,
        file_text.as_deref(),
        cli.check_config,
        |c| c.service.node_id.clone(),
        |c| c.settings.clone(),
        pins,
        cli.settings_admin_url.clone(),
        cli.settings_token.clone(),
    )?;

    // 3. The health listener's rule, checked before anything is bound so
    // `--check-config` sees it: a non-loopback bind needs the token. Both
    // are flags, not settings.
    let health_bind: std::net::SocketAddr = fcp_core::config::check_stage(
        cli.health_bind
            .parse()
            .context("Invalid health bind address"),
        cli.check_config,
    )?;
    fcp_core::config::check_stage(
        if !health_bind.ip().is_loopback() && cli.health_api_token.is_none() {
            Err(anyhow::anyhow!(
                "FCP_SBC_HEALTH_API_TOKEN or --health-api-token is required when --health-bind is non-loopback ({})",
                health_bind
            ))
        } else {
            Ok(())
        },
        cli.check_config,
    )?;
    if cli.check_config {
        return fcp_settings::client::check_config::<config::SbcDeployConfig>(
            &options,
            accept_config,
        );
    }

    // 4. Logging is bootstrap: the flags', before settings arrive.
    init_tracing(&cli.log_level, &cli.log_format);

    // The file's address list as it is, still checked once it has moved
    // to the table on a node taking its settings from the admin (C9d2).
    let file_acl = access_file_list(&options, "sbc", ACL_KEY);
    let settings = fcp_settings::client::SettingsClient::<config::SbcDeployConfig>::start(
        options,
        accept_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`live.rs`); restart-only ones stay as they are
    // here until the next start.
    let deploy_config = (*settings.current()).clone();
    let sbc_config = deploy_config.core.clone();

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %deploy_config.service.node_id,
        bind = %cli.bind,
        health_bind = %cli.health_bind,
        "fcp-sbc starting"
    );

    // Validate config (best-effort; warn but don't abort if external_domain empty)
    if let Err(e) = sbc_config.validate() {
        warn!(%e, "SBC configuration validation warning");
    }

    // 4a. Storage: CDRs, trunks, the sites' links and dial plans
    let (dyn_storage, replica_health): (
        Option<Arc<fcp_core::DynStorage>>,
        fcp_storage_postgres::ReplicaHealth,
    ) = if sbc_config.storage.enabled {
        let pg_config = fcp_storage_postgres::PostgresConfig {
            connection_string: sbc_config.storage.database_url.clone(),
            read_replica_url: sbc_config.storage.read_replica_url.clone(),
            max_replica_lag: Duration::from_secs(sbc_config.storage.max_replica_lag_secs),
            max_connections: 10,
            connection_timeout: std::time::Duration::from_secs(30),
            encryption: None,
        };
        // Lazily: a database that cannot be reached at start does not stop
        // the SBC, which runs on its last-known-good settings and saved
        // access rules until it can (docs/CONFIGURATION_IN_DATABASE.md C9d2).
        let pg_storage = fcp_storage_postgres::PostgresStorage::connect_lazy(pg_config)
            .await
            .context("Failed to initialize PostgreSQL storage for CDR")?;
        let pg_storage = Arc::new(pg_storage);
        // Dial plans, so an extension served at a site goes down its
        // link (docs/LOCATION_DIAL_PLANS.md L4).
        let storage = Arc::new(
            fcp_core::DynStorage::from_all_in_one(pg_storage.clone())
                .with_dial_plan_store(
                    pg_storage.clone() as Arc<dyn fcp_core::dial_plan::DialPlanStore>
                )
                .with_sign_in_security_store(
                    pg_storage.clone() as Arc<dyn fcp_core::sign_in_security::SignInSecurityStore>
                ),
        );
        info!(
            db = %fcp_core::config::url_for_log(&sbc_config.storage.database_url),
            "CDR storage initialized"
        );
        (
            Some(storage),
            fcp_storage_postgres::ReplicaHealth::of(pg_storage),
        )
    } else {
        (None, fcp_storage_postgres::ReplicaHealth::none())
    };

    // 4b. The SBC's access rules (docs/CONFIGURATION_IN_DATABASE.md C9d2),
    // read before any port opens: the table, else the copy saved beside the
    // settings file; neither, and the SBC does not start.
    let access_rules = fcp_sip::access_rules::AccessRules::start(
        "sbc",
        dyn_storage
            .as_ref()
            .and_then(|s| s.sign_in_security_store().cloned())
            .map(|store| {
                Arc::new(fcp_sip::access_rules::StoredAccessRules(store))
                    as Arc<dyn fcp_sip::access_rules::AccessRuleSource>
            }),
        Some(fcp_sip::access_rules::saved_path(
            settings.cache_file(),
            &deploy_config.service.node_id,
        )),
        settings.moved(ACL_KEY),
    )
    .await?
    .with_file(
        (settings.mode() == fcp_settings::client::Mode::Delivered)
            .then_some(file_acl)
            .flatten(),
    );
    if dyn_storage.is_some() {
        fcp_sbc_core::spawn_access_rule_refresh(
            Arc::clone(&access_rules),
            None,
            Duration::from_secs(15),
        );
    }

    // 4c. Warn about unsupported media feature flags
    if sbc_config.nat.enable_transcoding {
        info!("Codec transcoding enabled (forge-media pipeline)");
    }
    if sbc_config.nat.enable_dtmf {
        info!("DTMF support enabled (RFC 2833 relay + SIP INFO passthrough)");
    }

    if sbc_config.b2bua.session_timer.enabled {
        info!(
            session_expires = sbc_config.b2bua.session_timer.session_expires_secs,
            min_se = sbc_config.b2bua.session_timer.min_se_secs,
            "RFC 4028 session timer enforcement enabled"
        );
    } else {
        warn!(
            "RFC 4028 session timer enforcement is disabled — long-running \
             calls with dead endpoints will not be automatically cleaned up"
        );
    }

    // 5. Create UDP socket with SO_REUSEADDR
    let bind_addr: std::net::SocketAddr = cli.bind.parse().context("Invalid bind address")?;

    let domain = if bind_addr.is_ipv4() {
        socket2::Domain::IPV4
    } else {
        socket2::Domain::IPV6
    };

    // Without `Udp` in `[core] transports` this SBC does no UDP at all: no
    // socket, so the port is closed and nothing is sent over UDP.
    let serves_udp = sbc_config
        .transports
        .contains(&fcp_core::TransportType::Udp);
    let udp_socket = if serves_udp {
        let socket =
            socket2::Socket::new(domain, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))
                .context("Failed to create UDP socket")?;
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;

        // For IPv6: dual-stack when binding to [::], v6-only for specific addresses
        if bind_addr.is_ipv6() {
            let v6_only = !bind_addr.ip().is_unspecified();
            socket.set_only_v6(v6_only)?;
        }

        socket.bind(&bind_addr.into())?;
        let std_socket: std::net::UdpSocket = socket.into();
        Some(Arc::new(tokio::net::UdpSocket::from_std(std_socket)?))
    } else {
        None
    };

    // 6. Create TCP ConnectionPool
    let tcp_pool = Arc::new(ConnectionPool::new());
    let (client_tx, client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx).await;

    // 7. Create RealTransportDispatcher
    let dispatcher = Arc::new(fcp_sip::transport::RealTransportDispatcher::new_with_pool(
        udp_socket,
        Arc::clone(&tcp_pool),
    ));

    // Set up transport metrics
    if !set_transport_metrics(Arc::new(TracingTransportMetrics)) {
        warn!("transport metrics already configured");
    }

    // 7a. The trunks this node routes by: the platform's, kept in the
    // database for the SBC (its file's `[[core.trunks]]` on its file alone,
    // `docs/CONFIGURATION_IN_DATABASE.md` C9a), and — with storage — the
    // cloud's ends of the sites' links, whose registrations it takes and
    // whose numbers it reaches down them (`docs/HYBRID_CONTROL_PLANE.md`
    // §3.6). No tenant's carriers: the SBC routes by the platform's
    // trunks alone (`docs/TENANT_TRUNKS.md` §13.8). What is built from the
    // platform's is made again when they change (`live::spawn_trunk_watch`).
    let trunk_set = Arc::new(
        fcp_sbc_core::TrunkSet::platform_only(sbc_config.trunks.clone())
            .link_peers_only()
            .for_node_kind("sbc"),
    );
    let peers: peer_trunks::PeerSlot = crate::slot::Slot::new(Arc::new(
        peer_trunks::PeerTrunks::of(&trunk_set.platform_trunks()),
    ));

    // 7b. Header manipulation: the engine while it is on, made again when
    // the settings or the trunks change (`live.rs`); the egress dispatcher
    // always wraps the transport and passes messages through while it is
    // off.
    let hmr_engine = crate::slot::Slot::new(
        live::header_engine(
            &sbc_config,
            &trunk_set.platform_trunks(),
            &trunk_set.header_rules(),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?,
    );
    let effective_dispatcher: Arc<dyn TransportDispatcher> =
        Arc::new(hmr_dispatcher::HmrTransportDispatcher::new(
            Arc::clone(&dispatcher) as Arc<dyn TransportDispatcher>,
            hmr_engine.clone(),
            peers.clone(),
        ));

    // 7c. STIR/SHAKEN: the verifier and the signer while it is on, made
    // again when the settings change; the signing dispatcher always wraps
    // the transport (after HMR, before the TransactionManager) and signs
    // nothing while there is no signer.
    let stir_metrics = Some(Arc::new(stir_shaken::StirMetrics::new()));
    let (verifier, signer) =
        live::stir_parts(&sbc_config.stir_shaken).map_err(|e| anyhow::anyhow!("{e}"))?;
    let stir_verifier = crate::slot::Slot::new(verifier);
    let stir_signer = crate::slot::Slot::new(signer);
    let effective_dispatcher: Arc<dyn TransportDispatcher> =
        Arc::new(stir_shaken::StirTransportDispatcher::new(
            effective_dispatcher,
            stir_signer.clone(),
            peers.clone(),
            Arc::clone(stir_metrics.as_ref().expect("made above")),
        ));

    // 8. Create TransactionManager (uses effective dispatcher for HMR + STIR egress)
    let transaction_manager =
        TransactionManager::new_with_pool(effective_dispatcher.clone(), tcp_pool);
    let transaction_service = TransactionService::new(transaction_manager);
    let transaction_manager_ref = Arc::clone(transaction_service.manager());

    // 9. Create DialogManager
    let dialog_manager = DialogManager::new();
    let dialog_service = DialogService::new(dialog_manager);
    let dialog_manager_ref = Arc::clone(dialog_service.manager());

    // 10. Create UAC
    let local_addr = derive_local_addr(&cli.bind);
    let local_uri = create_local_uri(&cli.bind)?;

    let resolver = Arc::new(SipResolver::from_system().context("Failed to create DNS resolver")?);
    let credential_provider = Arc::new(trunk_auth::TrunkCredentialProvider::following(Arc::clone(
        &trunk_set,
    )));
    let integrated_uac = IntegratedUAC::builder()
        .local_uri(local_uri.as_str())?
        .local_addr(&local_addr)?
        .via_advertised_addr(&local_addr)?
        .transaction_manager(Arc::clone(&transaction_manager_ref))
        // The handler's dialogs, so a call's B-leg goes when the call does.
        .dialog_manager(Arc::clone(&dialog_manager_ref))
        .resolver(resolver)
        .dispatcher(Arc::clone(&effective_dispatcher))
        .credential_provider(credential_provider)
        .build()
        .context("Failed to build IntegratedUAC")?;
    let uac = Arc::new(SipUserAgentClient::new(Arc::new(integrated_uac)));

    // 11. Create AdmissionController, TrunkHealthMonitor, SbcRuntimeMetrics FIRST
    let admission = Arc::new(AdmissionController::new(sbc_config.admission.clone()));
    let trunk_health = Arc::new(TrunkHealthMonitor::new(&sbc_config.trunks));
    // Per-address counting as `[core.metrics]` says, and live after
    // (`docs/SETTINGS_AUDIT.md` §3).
    let sbc_metrics = Arc::new(SbcRuntimeMetrics::new_with_config(&sbc_config.metrics));

    // 11b. Create TrunkRegistrar and shutdown channel for graceful de-registration
    let trunk_registrar = Arc::new(TrunkRegistrar::new());
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    // 12. Compute effective media IP and create media stack for NAT/SDP rewriting
    //     (moved before hooks so LocalCaptureManager can use media_manager)
    let local_ip = derive_local_ip(&cli.bind);
    let effective_ip = nat::effective_media_ip(&sbc_config.nat, &local_ip);

    // The media manager is made whether or not the relay is on, which
    // `[core.nat] enabled` and `rewrite_sdp` decide per call
    // (`docs/LIVE_SETTINGS.md` L4); it binds nothing until a call is
    // anchored. Off, a manager that cannot be made is only warned of.
    let relay_on = sbc_config.nat.enabled && sbc_config.nat.rewrite_sdp;
    let media_manager = match fcp_media::MediaManager::new(nat::build_fcp_media_config(
        &sbc_config.nat,
        &effective_ip,
    ))
    .await
    {
        Ok(manager) => Some(Arc::new(manager)),
        Err(e) if !relay_on => {
            warn!(error = %e, "No media relay: it cannot be made, and turning it on needs a restart");
            None
        }
        Err(e) => {
            return Err(e).context("Failed to create media manager for NAT/SDP rewriting");
        }
    };
    let media_config = (relay_on && media_manager.is_some())
        .then(|| nat::build_fcp_core_media_config(&sbc_config.nat, &effective_ip));
    let has_media_manager = media_manager.is_some();
    // New calls take ports from `[core.nat] rtp_port_start`..`rtp_port_end`
    // as they are now (`docs/LIVE_SETTINGS.md` L5).
    fcp_settings::client::follow_rtp_range(
        settings.section(|c: &config::SbcDeployConfig| {
            (c.core.nat.rtp_port_start, c.core.nat.rtp_port_end)
        }),
        {
            let pools: Vec<_> = media_manager.iter().filter_map(|m| m.port_pool()).collect();
            move |start, end| {
                let pools = pools.clone();
                async move { fcp_settings::client::set_pool_range(&pools, start, end).await }
            }
        },
    );
    let local_ip_for_live = local_ip.clone();
    let media_manager_for_live = media_manager.clone();

    // 12a. What is recorded and where to (`docs/CONFIGURATION_IN_DATABASE.md`
    // C9d3): the platform's `siprec` rows, read now and kept current, beside
    // the file's of other names until they move.
    let siprec_targets = Arc::new(siprec::Targets::new(sbc_config.siprec.clone()));
    if let Some(storage) = &dyn_storage {
        let targets = Arc::clone(&siprec_targets);
        fcp_sbc_core::spawn_siprec_refresh(
            Arc::clone(storage),
            None,
            Duration::from_secs(15),
            move |rows| {
                if targets.set_stored(&rows) {
                    info!(
                        rows = rows.len(),
                        "SIPREC servers and rules changed; recording goes by them now"
                    );
                }
            },
        )
        .await;
    }

    // Recording store and local capture manager: made with the media relay,
    // whether or not local capture is on, which is read per call
    // (`docs/LIVE_SETTINGS.md` L4).
    let (recording_store, local_capture) = match &media_manager {
        Some(media) => {
            let store = Arc::new(recording_store::RecordingStore::new());
            let capture = local_capture::LocalCaptureManager::new(
                sbc_config.siprec.clone(),
                Arc::clone(&siprec_targets),
                Arc::clone(media),
                Arc::clone(&store),
            );
            (Some(store), Some(Arc::new(capture)))
        }
        None => {
            if sbc_config.siprec.local_capture_enabled {
                warn!("[core.siprec] local_capture_enabled needs the media relay ([core.nat] enabled and rewrite_sdp): nothing is recorded locally");
            }
            (None, None)
        }
    };

    if sbc_config.siprec.local_capture_enabled {
        info!(
            recording_dir = %sbc_config.siprec.recording_dir,
            format = %sbc_config.siprec.recording_format,
            "Local call recording enabled"
        );
    }

    // 12b. The SIPREC recorder, which records by the policy as it is.
    let siprec_recorder = Arc::new(siprec::SiprecRecorder::new(Arc::clone(&siprec_targets)));

    // 12b2. The quality tracker (needed by hooks AND TrunkRouter), made
    // always and recording while LCR or per-trunk metrics are on (L4).
    let quality_tracker = {
        let trunk_names: Vec<String> = trunk_set
            .platform()
            .iter()
            .map(|t| t.name.clone())
            .collect();
        let tracker = fcp_sbc_core::TrunkQualityTracker::new(
            &trunk_names,
            sbc_config.lcr.quality_window_secs,
        );
        tracker.set_enabled(sbc_config.lcr.enabled || sbc_config.metrics.per_trunk_metrics);
        Some(Arc::new(tracker))
    };

    // 12c. Create event hooks so call/registration lifecycle updates admission/metrics/trunk health
    let sbc_hooks: Arc<dyn fcp_events::EventPublisher> = {
        let hooks = SbcEventHooks::with_recorder(
            Arc::clone(&admission),
            Arc::clone(&sbc_metrics),
            Arc::clone(&siprec_recorder),
            Some(Arc::clone(&trunk_health)),
            local_capture.clone(),
        );
        // Wire quality tracker into hooks if available
        let hooks = if let Some(ref qt) = quality_tracker {
            hooks.with_quality(Arc::clone(qt))
        } else {
            hooks
        };
        let hooks: Arc<dyn fcp_events::EventPublisher> = Arc::new(hooks);
        // What the rest of the platform must hear from the SBC — its
        // trunks and its drain — goes to the cluster's Redis as well, for
        // the events server's webhooks and SNMP traps. Its calls do not:
        // the call manager it hands them to announces them.
        #[cfg(feature = "storage-redis")]
        let hooks: Arc<dyn fcp_events::EventPublisher> = match &deploy_config.redis_url {
            Some(url) => Arc::new(fcp_events::Both::new(
                hooks,
                fcp_storage_redis::event_bus::ClusterForward::connect(
                    fcp_storage_redis::RedisConfig {
                        url: url.clone(),
                        ..Default::default()
                    },
                    deploy_config.service.node_id.clone(),
                    fcp_cluster::resolve_region(deploy_config.cluster.region.as_deref()),
                    hooks::for_the_cluster,
                ),
            )),
            None => hooks,
        };
        hooks
    };

    let call_manager = match &dyn_storage {
        Some(storage) => {
            let mut manager = fcp_sip::CallManager::with_storage_and_events(
                Arc::clone(storage),
                Arc::clone(&sbc_hooks),
            );
            // The CDR pipeline's node side (docs/CDR_PIPELINE.md §4.1).
            if let Some(billing) = manager.billing().cloned() {
                let processor = Arc::new(fcp_sip::CallManager::processor(
                    storage,
                    &billing,
                    Some(Arc::clone(&sbc_hooks) as Arc<dyn fcp_events::EventPublisher>),
                ));
                // The SBC keeps no Redis: its records are stored locally.
                let writer = fcp_cdr::start_node(&sbc_config.storage.cdr, Some(processor), None)
                    .context("Failed to start the CDR spool")?;
                // `[cdr]` is live (`docs/LIVE_SETTINGS.md` L2).
                fcp_settings::client::follow_cdr(
                    settings.section(|c: &config::SbcDeployConfig| c.core.storage.cdr.clone()),
                    writer.clone(),
                );
                manager.set_cdr_writer(writer);
            }
            Arc::new(manager)
        }
        None => Arc::new(fcp_sip::CallManager::with_events(Arc::clone(&sbc_hooks))),
    };

    // 12e. Create registrar with event publishing so registration lifecycle
    //      updates admission counters (registration_added / registration_removed)
    // The platform's trunks and the sites' links, read now and kept
    // current (7a).
    if let Some(storage) = &dyn_storage {
        fcp_sbc_core::spawn_trunk_refresh(
            Arc::clone(&trunk_set),
            Arc::clone(storage),
            Arc::clone(&trunk_health),
            None,
            Duration::from_secs(15),
        )
        .await;
    }
    let reg_store: Arc<dyn fcp_core::RegistrationStore> =
        Arc::new(InMemoryRegistrationStore::default());
    // The registrar takes the sites' links: each REGISTER is challenged
    // against the link accounts minted at enrollment. With no storage
    // there are no sites, and nothing registers here.
    let site_accounts = Arc::new(fcp_sip::link_peers::SiteAccounts::new(
        Arc::clone(&trunk_set) as Arc<dyn fcp_sip::trunk_ingress::InboundTrunks>,
        sbc_config.external_domain.clone(),
    ));
    let registrar = Arc::new(
        FcpRegistrar::with_events(
            reg_store,
            Some(Arc::clone(&site_accounts) as Arc<dyn fcp_core::CredentialStore>),
            Some(sbc_config.external_domain.clone()),
            Arc::clone(&sbc_hooks),
            true,
        )
        .with_default_tenant_id(sbc_config.default_tenant_id),
    );

    // 13. Create TrunkRouter with LCR support (provides outbound routing when registrar lookup fails)
    //
    // The SBC is the platform's own edge: it routes by the trunks in its
    // configuration, not by a tenant's (`docs/TENANT_TRUNKS.md` §13.8).
    let trunk_router = {
        if sbc_config.lcr.enabled {
            info!(
                routes = sbc_config.lcr.routes.len(),
                strategy = ?sbc_config.lcr.load_balance_strategy,
                max_failover = sbc_config.lcr.max_failover_attempts,
                "LCR routing enabled"
            );
        }
        let router = TrunkRouter::with_trunk_set(
            Arc::clone(&trunk_set),
            Arc::clone(&trunk_health),
            Arc::clone(&admission) as Arc<dyn CpsChecker>,
        );
        // The node's `[lcr]`, set again when the settings change.
        router.set_lcr(sbc_config.lcr.clone(), quality_tracker.clone());
        Arc::new(router)
    };

    let trunk_router_for_live = Arc::clone(&trunk_router);

    // 14. Create RateLimiterSet from sip-ratelimit config, and size the
    // per-source ingress limits the same way.
    sip_transport::set_ingress_tracked_sources(sbc_config.security.max_tracked_sources);
    let rate_limiter = Arc::new(
        live::rate_limiter_set(
            &sbc_config.rate_limit,
            sbc_config.security.max_tracked_sources,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?,
    );

    // 15. Create SipMessageHandler (with B2buaConfig from SbcConfig)
    let media_profile = Some(MediaProfileBuilder::audio_only());
    let handler = Arc::new(
        SipMessageHandler::new(
            Arc::clone(&transaction_manager_ref),
            Arc::clone(&dialog_manager_ref),
            local_uri,
            media_profile,
            effective_ip,
            sbc_config.nat.rtp_port_start,
            Some(Arc::clone(&registrar)),
            None, // no routing service
            Arc::clone(&call_manager),
            Some(Arc::clone(&uac)),
            dyn_storage.clone(),
            media_manager,
            media_config,
            None, // no flow handler
            sbc_config.b2bua.clone(),
            Some(Arc::clone(&trunk_router) as Arc<dyn fcp_sip::OutboundRouteProvider>),
            None, // No PBX handler
            None, // No conference handler
            None, // No queue handler
            None, // presence_handler
            None, // cluster_parking
            deploy_config.service.node_id.clone(),
        )?
        .with_default_tenant_id(sbc_config.default_tenant_id)
        // The sites' links: whose REGISTER binds which site, and where a
        // site's calls come from (`docs/HYBRID_CONTROL_PLANE.md` §3.6).
        .with_inbound_trunks(Some(
            Arc::clone(&trunk_set) as Arc<dyn fcp_sip::trunk_ingress::InboundTrunks>
        ))
        .with_trusted_edges(fcp_sip::emergency::TrustedEdges::parse(
            &sbc_config.e911.trusted_edges,
        )?)
        // An SBC stands in front of phones: it tells the call manager where
        // each caller is (docs/E911_BLOCK_2.md §6.2).
        .with_client_address_vouching(sbc_config.e911.vouch_client_address),
    );
    // The policy's calls are recorded by the handler's recorder, as a call
    // manager records (`docs/SIPREC.md` S3): forked at the relay, to the
    // servers this SBC runs.
    siprec_recorder.attach(Arc::clone(handler.call_recorder()));
    handler.install_recording_hooks();

    // 19. What is built from the platform's trunks — the peer map ingress
    //     trunk identification and STIR/SHAKEN go by, the header rules and
    //     the quality tracker's trunks — made again as they change.
    live::spawn_trunk_watch(
        Arc::clone(&trunk_set),
        settings.subscribe(),
        peers.clone(),
        hmr_engine.clone(),
        quality_tracker.clone(),
    );

    // 19c. Create SbcEnforcementHandler (wraps SipMessageHandler)
    let link_peers = handler.link_peers();
    let enforcement_handler = Arc::new(
        SbcEnforcementHandler::new(
            Arc::clone(&handler) as Arc<dyn InboundMessageHandler>,
            sbc_config.security.clone(),
            Arc::clone(&rate_limiter),
            Arc::clone(&admission),
            Arc::clone(&sbc_metrics),
            Arc::clone(&dispatcher),
            None,
            peers.clone(),
            None,
            stir_metrics.clone(),
        )
        .with_hmr_slot(hmr_engine.clone())
        .with_stir_verifier_slot(stir_verifier.clone())
        .with_access_rules(Arc::clone(&access_rules)),
    );

    // 20. The TLS and WebSocket listeners: the settings', which the flags
    // pin (`pins`).
    let tls_bind_str = sbc_config.tls_bind.as_deref();
    let tls_cert = sbc_config.tls_cert.as_deref();
    let tls_key = sbc_config.tls_key.as_deref();
    let ws_bind_str = sbc_config.ws_bind.as_deref();
    let wss_bind_str = sbc_config.wss_bind.as_deref();

    let tls_bind_addr: Option<std::net::SocketAddr> = match tls_bind_str {
        Some(s) => Some(s.parse().context("Invalid TLS bind address")?),
        None => None,
    };
    let ws_bind_addr: Option<std::net::SocketAddr> = match ws_bind_str {
        Some(s) => Some(s.parse().context("Invalid WS bind address")?),
        None => None,
    };
    let wss_bind_addr: Option<std::net::SocketAddr> = match wss_bind_str {
        Some(s) => Some(s.parse().context("Invalid WSS bind address")?),
        None => None,
    };

    // Create TransportListener (wired to SbcEnforcementHandler). UDP and
    // TCP on `--bind` only when `[core] transports` lists them.
    let serves = |t: fcp_core::TransportType| sbc_config.transports.contains(&t);
    let listener_config = ListenerConfig {
        udp_bind: serves(fcp_core::TransportType::Udp).then_some(bind_addr),
        tcp_bind: serves(fcp_core::TransportType::Tcp).then_some(bind_addr),
        #[cfg(feature = "tls")]
        tls_bind: tls_bind_addr,
        #[cfg(feature = "tls")]
        tls_cert: tls_cert.map(|s| s.to_string()),
        #[cfg(feature = "tls")]
        tls_key: tls_key.map(|s| s.to_string()),
        #[cfg(feature = "tls")]
        tls_client_ca: None,
        #[cfg(feature = "tls")]
        tls_client_auth: None,
        ws_bind: ws_bind_addr,
        wss_bind: wss_bind_addr,
        // `[core] tls_cert` and `tls_key`, and the files they name (L1).
        #[cfg(feature = "tls")]
        tls_source: Some({
            let core = settings.section(|c: &config::SbcDeployConfig| {
                (c.core.tls_cert.clone(), c.core.tls_key.clone())
            });
            fcp_sip::listener::TlsSource::new(move || {
                let (cert, key) = (*core.get()).clone();
                fcp_sip::listener::TlsFiles {
                    cert,
                    key,
                    ..Default::default()
                }
            })
        }),
    };
    // What one source may send, and the peers that carry many parties'
    // traffic and are exempt (`docs/DEEP_TESTING.md` D2c): installed now,
    // and again with the cluster's members once membership starts.
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &config::SbcDeployConfig| c.core.security.max_messages_per_source),
    )?;
    // The cluster's members, once membership starts.
    let cluster_peers: crate::slot::Slot<Option<fcp_sip::ingress::SourceCheck>> =
        crate::slot::Slot::default();
    let exemptions: live::InstallExemptions = {
        let trunk_set = Arc::clone(&trunk_set);
        let sites = Arc::clone(&link_peers.0);
        let cluster_peers = cluster_peers.clone();
        Arc::new(move |core: &fcp_sbc_core::SbcConfig| {
            let trusted_sources =
                fcp_sip::emergency::TrustedEdges::parse(&core.security.trusted_sources)
                    .context("[core.security] trusted_sources")?;
            let trusted_edges = fcp_sip::emergency::TrustedEdges::parse(&core.e911.trusted_edges)
                .context("[core.e911] trusted_edges")?;
            let sites = Arc::clone(&sites);
            let mut exempt = fcp_sip::ingress::Exemptions::new()
                .networks("[core.security] trusted_sources", trusted_sources)
                .networks("[core.e911] trusted_edges", trusted_edges)
                .trunks(Arc::clone(&trunk_set) as Arc<dyn fcp_sip::trunk_ingress::InboundTrunks>)
                .check("bound sites", Arc::new(move |ip| sites.has_address(ip)));
            if let Some(check) = cluster_peers.get() {
                exempt = exempt.check("cluster members", check);
            }
            exempt.install();
            Ok(())
        })
    };
    exemptions(&sbc_config)?;
    // A source that keeps failing authentication is blocked
    // (`docs/EDGE_SECURITY.md` §2.8).
    fcp_sip::auth_block::install(
        sbc_config.security.max_auth_failures_per_source,
        sbc_config.security.auth_block_secs,
    );

    let enforcement_for_tcp = Arc::clone(&enforcement_handler);
    let enforcement_for_live = Arc::clone(&enforcement_handler);
    let handler_dyn: Arc<dyn InboundMessageHandler> =
        enforcement_handler as Arc<dyn InboundMessageHandler>;
    let mut listener = TransportListener::new(listener_config, handler_dyn);
    listener
        .start()
        .await
        .context("Failed to start transport listeners")?;

    // Spawn TCP response routing task — routes through enforcement handler
    // so that TCP inbound messages get ACL/rate-limit/admission checks.
    // SIP responses bypass enforcement automatically (see enforcement.rs).
    let enforcement_clone = enforcement_for_tcp;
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
            if let Err(e) = enforcement_clone
                .handle_inbound(
                    txn_transport,
                    packet.peer(),
                    packet.payload().clone(),
                    packet.stream().cloned(),
                    packet.peer_identity().cloned(),
                )
                .await
            {
                tracing::error!("Failed to handle TCP message: {}", e);
            }
        }
    });

    // 21. Spawn health HTTP server (its bind and token were checked in 4a)

    // Initialize cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    // This node's health address, from its command line: what peers reach.
    #[cfg(feature = "storage-redis")]
    let sbc_http_address = fcp_cluster::advertised_address(
        cli.health_bind
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:8080".parse().unwrap()),
        Some(&local_ip),
    );
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(move |c: &config::SbcDeployConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            sbc_http_address,
            None,
        )
    });
    let _cluster_manager = if deploy_config.cluster.enabled {
        if let Some(ref url) = deploy_config.redis_url {
            match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            })
            .await
            {
                Ok(redis) => {
                    let member = fcp_cluster::ClusterMember {
                        heartbeat: None,
                        node_id: deploy_config.service.node_id.clone(),
                        node_type: "sbc".to_string(),
                        http_address: fcp_cluster::advertised_address(
                            cli.health_bind
                                .parse()
                                .unwrap_or_else(|_| "0.0.0.0:8080".parse().unwrap()),
                            Some(&local_ip),
                        ),
                        sip_address: fcp_cluster::advertised_address(bind_addr, Some(&local_ip)),
                        sip_tls_address: None,
                        capabilities: vec!["sbc".to_string(), "trunking".to_string()],
                        active_calls: 0,
                        started_at: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        version: env!("CARGO_PKG_VERSION").to_string(),
                        public_url: None,
                        capacity: None,
                        draining: false,
                        region: fcp_cluster::resolve_region(
                            deploy_config.cluster.region.as_deref(),
                        ),
                        video_budget: Vec::new(),
                        registering_trunks: Vec::new(),
                        view: None,
                    };
                    let cm = fcp_cluster::ClusterManager::new(redis, member);
                    cm.reconfigure((*membership.get()).clone());
                    let _handle = cm.start();
                    fcp_settings::client::follow_membership(cm.clone(), membership.clone());
                    info!("Cluster membership started");
                    Some(Arc::new(cm))
                }
                Err(e) => {
                    warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                    None
                }
            }
        } else {
            warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            None
        }
    } else {
        None
    };

    if let Some(cm) = &_cluster_manager {
        cluster_peers.set(Some(cm.sip_peer_check()));
        exemptions(&settings.current().core)?;
    }

    // 21b. Leaving service without dropping calls
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): the same sequence the call
    // manager runs, from the same place, whether it starts at `POST /drain`
    // or at SIGTERM.
    let node_id = deploy_config.service.node_id.clone();
    let drain_target = Arc::new(drain::NodeCalls::new(
        Arc::clone(&call_manager),
        Some(Arc::clone(&uac)),
        Arc::clone(&dialog_manager_ref),
        #[cfg(feature = "storage-redis")]
        _cluster_manager.clone(),
    ));
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        drain_target as Arc<dyn fcp_sip::drain::DrainTarget>,
        Arc::clone(&sbc_hooks),
        node_id,
        deploy_config.service.drain_wait_secs,
    ));

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = deploy_config.redis_url.as_ref().map(|url| {
        let (load, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&deploy_config.service.node_id, "sbc")
                .region(fcp_cluster::resolve_region(
                    deploy_config.cluster.region.as_deref(),
                ))
                .member(deploy_config.cluster.enabled)
                .http(fcp_cluster::advertised_address(
                    cli.health_bind
                        .parse()
                        .unwrap_or_else(|_| "0.0.0.0:8080".parse().unwrap()),
                    Some(&local_ip),
                ))
                .sip(fcp_cluster::advertised_address(bind_addr, Some(&local_ip))),
        )
        .membership_now({
            let membership = membership.clone();
            move || (*membership.get()).clone()
        })
        // The cluster's sign-in security (docs/SIGN_IN_SECURITY.md).
        .auth_blocks(fcp_sip::auth_block::control)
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
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon());
        // Failing while the SBC runs on its saved access rules (C9d2).
        let access = Arc::clone(&access_rules);
        beacon = beacon.check(fcp_cluster::Check::new("access_rules", false, move || {
            let access = Arc::clone(&access);
            async move { access.check() }
        }));
        if let Some(storage) = &dyn_storage {
            beacon = beacon.check(fcp_cluster::Check::tenants(
                Arc::clone(storage) as Arc<dyn fcp_core::storage::TenantStore>
            ));
        }
        let handle = beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

    let health_state = Arc::new(HealthState {
        admission: Arc::clone(&admission),
        health_monitor: Arc::clone(&trunk_health),
        metrics: Arc::clone(&sbc_metrics),
        call_manager: Arc::clone(&call_manager),
        trunk_set: Arc::clone(&trunk_set),
        trunk_registrar: Some(Arc::clone(&trunk_registrar)),
        uac: Some(Arc::clone(&uac)),
        dialog_manager: Arc::clone(&dialog_manager_ref),
        recording_store,
        quality_tracker: quality_tracker.clone(),
        trunk_router: Some(Arc::clone(&trunk_router)),
        stir_metrics: stir_metrics.clone(),
        stir_verifier: stir_verifier.clone(),
        hmr: hmr_engine.clone(),
        siprec: Some(Arc::clone(&siprec_targets)),
        api_token: cli.health_api_token.clone(),
        drain: Arc::clone(&drain),
        replica: replica_health.clone(),
        link_peers: Some(link_peers),
    });
    tokio::spawn(async move {
        if let Err(e) = health::run_health_server(health_bind, health_state).await {
            tracing::error!(%e, "SBC health server exited");
        }
    });

    // 22. Spawn metrics snapshot background task
    let metrics_admission = Arc::clone(&admission);
    let metrics_ref = Arc::clone(&sbc_metrics);
    // Its interval read each time, so a change is taken at the next one.
    let snapshot_every =
        settings.section(|c: &config::SbcDeployConfig| c.core.metrics.snapshot_interval_secs);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs((*snapshot_every.get()).max(1))).await;
            let cps = metrics_admission.current_cps();
            let calls = metrics_admission.concurrent_calls();
            let regs = metrics_admission.concurrent_registrations();
            metrics_ref.update_snapshot(cps, calls, regs);
        }
    });

    // Spawn trunk health OPTIONS probe task
    let probe_monitor = Arc::clone(&trunk_health);
    let probe_uac = Arc::clone(&uac);
    let probe_trunks = Arc::clone(&trunk_set);
    let probe_hooks = Arc::clone(&sbc_hooks);
    let probe_node = deploy_config.service.node_id.clone();
    tokio::spawn(async move {
        health_probes::run_health_probes(
            probe_monitor,
            probe_trunks,
            probe_uac,
            fcp_sbc_core::HealthAnnouncer::new(probe_hooks, probe_node),
        )
        .await;
    });

    // Spawn trunk registration task (maintains REGISTER bindings for trunks
    // that require registration with their remote peers)
    {
        // The SBC is the platform's edge and routes by the platform's
        // trunks alone (`docs/TENANT_TRUNKS.md` §13.8), so it is the only
        // node that loaded them: it owns every binding it holds.
        let ctx = fcp_sbc_core::TrunkRegistrationContext {
            registrar: Arc::clone(&trunk_registrar),
            trunks: Arc::clone(&trunk_set),
            health: Arc::clone(&trunk_health),
            uac: Arc::clone(&uac),
            ownership: Arc::new(fcp_sbc_core::AloneOnThisNode),
            events: Some(Arc::clone(&sbc_hooks)),
            node_id: deploy_config.service.node_id.clone(),
            registers_link: false,
        };
        let reg_shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            trunk_registration::run_trunk_registration(ctx, reg_shutdown).await;
        });
    }

    if sbc_config.stir_shaken.enabled {
        let platform = trunk_set.platform();
        let verify_trunks = platform
            .iter()
            .filter(|t| t.stir_shaken.verify_mode != fcp_sbc_core::StirVerifyMode::Disabled)
            .count();
        let sign_trunks = platform
            .iter()
            .filter(|t| t.stir_shaken.sign_mode != fcp_sbc_core::StirSignMode::Disabled)
            .count();
        info!(
            signing = stir_signer.get().is_some(),
            verify_trunks = verify_trunks,
            sign_trunks = sign_trunks,
            "STIR/SHAKEN enabled (RFC 8224/8225/8588)"
        );
    }

    // 22b. Live settings (docs/CONFIGURATION_IN_DATABASE.md C6): what
    // the SBC holds is told when the admin changes it.
    live::spawn(
        settings.subscribe(),
        live::Parts {
            admission: Arc::clone(&admission),
            handler: Arc::clone(&handler),
            enforcement: Arc::clone(&enforcement_for_live),
            hmr: hmr_engine.clone(),
            stir_verifier: stir_verifier.clone(),
            stir_signer: stir_signer.clone(),
            trunk_router: Arc::clone(&trunk_router_for_live),
            quality: quality_tracker.clone(),
            drain: Arc::clone(&drain),
            exemptions: Arc::clone(&exemptions),
            trunk_set: Arc::clone(&trunk_set),
            registrar: Arc::clone(&registrar),
            site_accounts: Arc::clone(&site_accounts),
            siprec: Arc::clone(&siprec_targets),
            local_capture: local_capture.clone(),
            replica: replica_health.clone(),
            local_ip: local_ip_for_live,
            media_manager: media_manager_for_live,
            has_media_manager,
            metrics: Arc::clone(&sbc_metrics),
        },
    );

    let on_bind = |t: fcp_core::TransportType| {
        if sbc_config.transports.contains(&t) {
            cli.bind.clone()
        } else {
            "off".to_string()
        }
    };
    info!(
        udp = %on_bind(fcp_core::TransportType::Udp),
        tcp = %on_bind(fcp_core::TransportType::Tcp),
        tls = ?tls_bind_str,
        ws = ?ws_bind_str,
        wss = ?wss_bind_str,
        health = %cli.health_bind,
        trunks = trunk_set.platform().len(),
        "fcp-sbc ready — listening for SIP messages"
    );

    // 23. Wait for shutdown signal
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

    // Leave service first (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): tell
    // the cluster, stop taking calls, wait for the ones this node is
    // relaying, and end what is left with a BYE that says why. With
    // `drain_wait_secs = 0` — the default — this is what the SBC always
    // did: it stops where it stands, having said it is going.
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

    // 24. Graceful shutdown — signal registration task to de-register trunks,
    //     then wait briefly for de-registration before stopping the listener.
    let _ = shutdown_tx.send(true);
    if trunk_registrar.has_registerable_trunks() {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    listener.stop().await?;
    info!("Shutdown complete");
    Ok(())
}

/// Initialize tracing subscriber.
/// The SBC's address list key, moved to `sip_source_rules` (C9d2).
const ACL_KEY: &str = "core.security.signaling_acl";

/// A node's file's address list under `key`, as its file (or import file)
/// sets it.
pub(crate) fn access_file_list(
    options: &fcp_settings::client::Options,
    kind: &str,
    key: &str,
) -> Option<fcp_sip::edge::IpAcl> {
    let content = options.file.moved_content(kind).ok()?;
    serde_json::from_value(content.get(key)?.clone()).ok()
}

fn init_tracing(level: &str, format: &str) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(level, format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// Create a local SIP URI from the bind address.
fn create_local_uri(bind_str: &str) -> Result<SipUri> {
    let bind_addr: std::net::SocketAddr = bind_str.parse().context("Invalid bind address")?;
    let ip = if bind_addr.ip().is_unspecified() {
        auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        bind_addr.ip().to_string()
    };

    let uri_str = if bind_addr.port() != 5060 && bind_addr.port() != 0 {
        format!("sip:sbc@{}:{}", ip, bind_addr.port())
    } else {
        format!("sip:sbc@{}", ip)
    };

    let uri = Uri::parse(&uri_str).context("Failed to parse local URI")?;
    uri.as_sip()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Not a SIP URI"))
}

/// Derive a local address string for UAC configuration.
fn derive_local_addr(bind_str: &str) -> String {
    if let Ok(addr) = bind_str.parse::<std::net::SocketAddr>() {
        let ip = if addr.ip().is_unspecified() {
            auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
        } else {
            addr.ip().to_string()
        };
        let port = if addr.port() == 0 { 5060 } else { addr.port() };
        format!("{}:{}", ip, port)
    } else {
        "127.0.0.1:5060".to_string()
    }
}

/// Derive local IP string from bind address.
fn derive_local_ip(bind_str: &str) -> String {
    if let Ok(addr) = bind_str.parse::<std::net::SocketAddr>() {
        if !addr.ip().is_unspecified() {
            return addr.ip().to_string();
        }
    }
    auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
}

/// The SBC's startup check, for the settings client: its own checks only
/// warn (`SbcConfig::validate`), so a delivered configuration is never
/// refused for them; what cannot be applied is refused by `live.rs`,
/// which keeps what was.
fn accept_config(_config: &config::SbcDeployConfig) -> Result<()> {
    Ok(())
}

/// The command line's and environment's overrides (`FCP_SBC_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3). The
/// SIP and health binds, the health token and the log are flags alone, not
/// settings.
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("core.tls_bind", given(&cli.tls_bind))
        .set("core.tls_cert", given(&cli.tls_cert))
        .set("core.tls_key", given(&cli.tls_key))
        .set("core.ws_bind", given(&cli.ws_bind))
        .set("core.wss_bind", given(&cli.wss_bind))
        .set("core.storage.database_url", given(&cli.database_url))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    Ok(pins)
}

/// Auto-detect the local LAN IP.
fn auto_detect_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:53").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_unspecified() || addr.ip().is_loopback() {
        return None;
    }
    Some(addr.ip().to_string())
}
