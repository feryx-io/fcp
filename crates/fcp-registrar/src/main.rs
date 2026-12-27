//! fcp-registrar — Standalone SIP registration server.
//!
//! Handles only SIP REGISTER requests with persistent storage.
//! Returns 405 Method Not Allowed for all other SIP methods.

use anyhow::{Context, Result};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::{
    extract::{Request, State},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use fcp_sip::registrar::FcpRegistrar;
use sip_core::Method;
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use sip_parse::{parse_request, parse_response};
use sip_transaction::{TransactionKey, TransactionManager, TransportContext};
use sip_transport::InboundPacket;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tracing::{info, warn};

mod cli;
mod config;
mod dispatcher;
mod storage;
mod transport;

use cli::Cli;
use config::RegistrarConfig;

/// Shared state for the HTTP health endpoint.
struct AppState {
    start_time: Instant,
    registrations_handled: AtomicU64,
    /// Leaving service (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    drain: Arc<fcp_sip::drain::Drain>,
    /// `[http] api_token`: what `/status` and `/drain` ask for. `None`
    /// only on a loopback bind, where configuration refuses to run
    /// without one otherwise. Live: the current value at each request.
    api_token: fcp_settings::client::Settings<Option<String>>,
    /// The read replica as of its last probe (`docs/DEPLOYMENT_GAPS.md` §1.7).
    replica: fcp_storage_postgres::ReplicaHealth,
}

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
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7).
    let (config_path, file_text) =
        fcp_core::config::check_stage(config::read_file(cli.config.as_deref()), cli.check_config)?;
    let file_config: RegistrarConfig = fcp_core::config::check_stage(
        match &file_text {
            Some(text) => fcp_settings::parse_file("registrar", text).with_context(|| {
                format!(
                    "Failed to parse config file: {}",
                    config_path.as_deref().unwrap_or(Path::new("")).display()
                )
            }),
            None => Ok(RegistrarConfig::default()),
        },
        cli.check_config,
    )?;
    let node_file = fcp_core::config::check_stage(
        match &file_text {
            Some(text) => fcp_settings::delivery::NodeFile::read(text),
            None => Ok(fcp_settings::delivery::NodeFile::none()),
        }
        .and_then(|file| {
            file.with_import_file(
                file_config.settings.import_file.as_deref(),
                config_path.as_deref(),
            )
        }),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let mut section = file_config.settings.clone();
    if let Some(v) = &cli.settings_admin_url {
        section.admin_url = Some(v.clone());
    }
    if let Some(v) = &cli.settings_token {
        section.token = Some(v.clone());
    }
    let options = fcp_settings::client::Options {
        kind: "registrar",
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
            fcp_settings::delivery::Keys::for_kind("registrar").map_err(anyhow::Error::msg)?;
        let composed = fcp_settings::delivery::compose(&keys, None, &options.file, &options.pins);
        let config: RegistrarConfig = fcp_core::config::check_stage(
            serde_json::from_value(composed.config)
                .map_err(|e| anyhow::anyhow!("the configuration does not read: {e}")),
            true,
        )?;
        fcp_core::config::check_stage(config::validate_config(&config), true)?;
        println!(
            "{}",
            fcp_core::config::masked_toml(&config).map_err(anyhow::Error::msg)?
        );
        let service = fcp_settings::service("registrar").expect("in the catalog");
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

    let settings = fcp_settings::client::SettingsClient::<RegistrarConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    let config = settings.current();

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-registrar starting"
    );

    // Set up observability
    if !set_transport_metrics(Arc::new(TracingTransportMetrics)) {
        warn!("transport metrics already configured");
    }

    // 4. Initialize storage
    let storage::StorageResult {
        dyn_storage,
        replica: replica_health,
    } = storage::initialize_storage(&config.storage).await?;
    // The replica's lag threshold, taken when it changes
    // (`docs/LIVE_SETTINGS.md` L4).
    {
        let replica = replica_health.clone();
        let mut lag = settings.section(|c: &RegistrarConfig| c.storage.max_replica_lag_secs);
        tokio::spawn(async move {
            while lag.changed().await.is_ok() {
                replica.set_max_lag(std::time::Duration::from_secs(*lag.get()));
            }
        });
    }

    // 5. Create FcpRegistrar: made again when a setting it holds changes
    // (`registrar.realm`, `digest_uri_check`, `service.default_tenant_id`,
    // `push`), and told `auth_enabled` in place.
    // The platform's push apps (C9e): the file's `[push]` until the
    // database answers, then the stored apps with it, read again on the
    // backstop (the registrar hears no events).
    let push_apps = Arc::new(fcp_core::push::PushApps::default());
    fcp_sbc_core::spawn_push_app_refresh(
        Arc::clone(&push_apps),
        Arc::clone(&dyn_storage),
        None,
        std::time::Duration::from_secs(15),
    );
    // Its registrations and its drain, for the rest of the platform: the
    // call managers forget a phone's old address when it registers here,
    // and the events server makes webhooks and traps of them. Without a
    // Redis they go nowhere.
    let events: Arc<dyn fcp_events::EventPublisher> = match &config.storage.redis_url {
        Some(url) => fcp_storage_redis::event_bus::ClusterForward::connect(
            fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            },
            config.service.node_id.clone(),
            fcp_core::region::resolve_region(None),
            |_| true,
        ),
        None => Arc::new(fcp_events::InMemoryEventBus::new()),
    };
    let (registrar_tx, registrar_rx) =
        tokio::sync::watch::channel(create_registrar(&config, &dyn_storage, &push_apps, &events));

    // 6. Create message channel
    let (tx, mut rx) = mpsc::channel::<InboundPacket>(1024);

    // 7. Start SIP transports
    let transport_config = transport::RegistrarTransportConfig {
        udp_bind: config.sip.udp_bind.clone(),
        tcp_bind: config.sip.tcp_bind.clone(),
        tls_bind: config
            .sip
            .tls_cert_path
            .as_ref()
            .zip(config.sip.tls_key_path.as_ref())
            .map(|_| config.sip.sips_bind.clone()),
        ws_bind: config.sip.ws_bind.clone(),
        wss_bind: config
            .sip
            .tls_cert_path
            .as_ref()
            .zip(config.sip.tls_key_path.as_ref())
            .and(config.sip.wss_bind.clone()),
        tls_cert_path: config.sip.tls_cert_path.clone(),
        tls_key_path: config.sip.tls_key_path.clone(),
        tls_source: Some({
            let sip = settings.section(|c: &RegistrarConfig| {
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
    // What one source may send, and the sources exempt
    // (`docs/DEEP_TESTING.md` D2c).
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &RegistrarConfig| c.sip.max_messages_per_source),
    )?;
    fcp_sip::ingress::Exemptions::new()
        .networks(
            "[sip] trusted_sources",
            fcp_sip::emergency::TrustedEdges::parse(&config.sip.trusted_sources)
                .map_err(|e| anyhow::anyhow!("[sip] trusted_sources: {e}"))?,
        )
        .install();
    // A source that keeps failing authentication is blocked
    // (`docs/EDGE_SECURITY.md` §2.8).
    fcp_sip::auth_block::install(
        config.sip.max_auth_failures_per_source,
        config.sip.auth_block_secs,
    );
    let (transport_dispatcher, _udp_socket) =
        transport::start_transports(&transport_config, tx).await?;

    // 8. Create transaction manager
    let transaction_mgr = Arc::new(TransactionManager::new(transport_dispatcher));

    // 8b. What this node accepts, and how it leaves service
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5, §6). Every limit is
    // optional: a registrar that writes no `[admission]` section keeps
    // none but REGISTERs per source (#314), from which `[sip]
    // trusted_sources` are exempt.
    let admission = Arc::new(fcp_sbc_core::AdmissionController::new(
        config.admission.resolve(),
    ));
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        Arc::new(RegisteredDevices {
            storage: Arc::clone(&dyn_storage) as Arc<dyn fcp_core::RegistrationStore>,
        }) as Arc<dyn fcp_sip::drain::DrainTarget>,
        Arc::clone(&events),
        config.service.node_id.clone(),
        config.service.drain_wait_secs,
    ));

    // Say this process is there (`docs/SERVICES.md`).
    // Live settings (docs/CONFIGURATION_IN_DATABASE.md §2.5): what the
    // registrar reads at start is taken again when the admin changes it.
    tokio::spawn(apply_live(
        settings.subscribe(),
        registrar_tx,
        Arc::clone(&push_apps),
        Arc::clone(&events),
        Arc::clone(&dyn_storage),
        Arc::clone(&admission),
        Arc::clone(&drain),
    ));

    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let (load, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let handle = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "registrar")
                .http(config.http.bind_address)
                .sip(&config.sip.udp_bind),
        )
        // The address as it is now (`docs/LIVE_SETTINGS.md` L5).
        .identity_now({
            let http = settings.section(|c: &RegistrarConfig| c.http.bind_address);
            move |i| i.http_address = Some(http.get().to_string())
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
                    "registrations".to_string(),
                    drain.carrying().await as u64,
                )])
            }
        })
        .draining(move || leaving.is_draining())
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon())
        .start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

    // 9. Spawn HTTP health server
    let app_state = Arc::new(AppState {
        start_time: Instant::now(),
        registrations_handled: AtomicU64::new(0),
        drain: Arc::clone(&drain),
        api_token: settings.section(|c: &RegistrarConfig| c.http.api_token.clone()),
        replica: replica_health,
    });
    let http_bind = settings.section(|c: &RegistrarConfig| c.http.bind_address);
    tokio::spawn(async move {
        if let Err(e) = run_health_server(http_bind, app_state).await {
            tracing::error!(%e, "HTTP health server exited");
        }
    });

    // 10. Spawn registration cleanup task
    let cleanup_storage: Arc<dyn fcp_core::RegistrationStore> = Arc::clone(&dyn_storage) as _;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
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

    info!(
        udp = %config.sip.udp_bind,
        tcp = %config.sip.tcp_bind,
        tls = %config.sip.sips_bind,
        ws = ?config.sip.ws_bind,
        wss = ?config.sip.wss_bind,
        http = %config.http.bind_address,
        auth = config.registrar.auth_enabled,
        realm = %config.registrar.realm,
        "fcp-registrar ready — listening for REGISTER requests"
    );

    let gate: Arc<dyn fcp_sip::admission::NodeAdmission> = Arc::clone(&admission) as _;

    // 11. Set up graceful shutdown signal handling
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("Failed to register SIGTERM handler");

    // 12. Main event loop
    loop {
        tokio::select! {
            Some(packet) = rx.recv() => {
                let registrar = registrar_rx.borrow().clone();
                handle_packet(&transaction_mgr, &registrar, &gate, packet).await;
            }
            _ = tokio::signal::ctrl_c() => {
                info!("Received SIGINT (Ctrl+C), initiating graceful shutdown...");
                break;
            }
            _ = sigterm.recv() => {
                info!("Received SIGTERM, initiating graceful shutdown...");
                break;
            }
        }
    }

    // Leave service before stopping (`docs/CAPACITY_AND_SURVIVABILITY.md`
    // §6): take no new registrations, and give the devices registered here
    // the wait to come back somewhere that is serving. With
    // `drain_wait_secs = 0` — the default — this is what it always was.
    if drain.wait_secs() > 0 || drain.is_draining() {
        fcp_sip::drain::drain_for_shutdown(&drain).await;
    } else {
        drain.start().await;
    }
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    info!("Shutdown complete");
    Ok(())
}

/// What a drain means to a registrar: the devices registered here
/// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
///
/// It carries no calls, so there is nothing to hang up. What a drain does
/// is stop taking new registrations, grant the ones it does take a minute
/// at most — the shared REGISTER gate does that from
/// `[admission] drain_register_expiry_secs` — and wait for the devices to
/// come back somewhere that is serving. They leave on their own as their
/// registrations lapse, which is why the wait watches the count rather
/// than ending anything.
struct RegisteredDevices {
    storage: Arc<dyn fcp_core::RegistrationStore>,
}

#[async_trait::async_trait]
impl fcp_sip::drain::DrainTarget for RegisteredDevices {
    async fn carrying(&self) -> usize {
        self.storage.registration_count().await.unwrap_or(0)
    }

    /// Nothing is ended: a registration that is not renewed expires, and
    /// the device is already registering elsewhere by then.
    async fn end_remaining(&self) -> usize {
        0
    }
}

/// Create the FcpRegistrar from configuration and storage.
fn create_registrar(
    config: &RegistrarConfig,
    storage: &Arc<fcp_core::DynStorage>,
    push_apps: &fcp_core::push::PushApps,
    events: &Arc<dyn fcp_events::EventPublisher>,
) -> Arc<FcpRegistrar> {
    // DynStorage implements RegistrationStore and CredentialStore directly
    let registration_store: Arc<dyn fcp_core::RegistrationStore> = Arc::clone(storage) as _;
    // Always provide credential store so auth can be toggled at runtime
    let credential_store: Option<Arc<dyn fcp_core::CredentialStore>> =
        Some(Arc::clone(storage) as _);
    let realm = Some(config.registrar.realm.clone());

    let registrar = FcpRegistrar::new(
        registration_store,
        credential_store,
        realm,
        config.registrar.auth_enabled,
    )
    .with_tenant_store(Arc::clone(storage) as _)
    .with_default_tenant_id(config.service.default_tenant_id)
    // Devices' own credentials, and who a credential may register as
    // (docs/ENTERPRISE_CALLING.md §3.8).
    .with_identity(Arc::clone(storage))
    .with_digest_uri_check(config.registrar.digest_uri_check)
    .with_expiry_limits(
        config.registrar.default_expires,
        config.registrar.min_expires,
        config.registrar.max_expires,
    )
    // Who took each registration, for the admin's Registrations page; a
    // flow is never named after this node, which relays no calls.
    .with_node_label(config.service.node_id.clone())
    .with_event_publisher(Arc::clone(events));
    // Phone apps the call managers can wake (docs/PUSH.md §2.1).
    Arc::new(match push_apps.effective(config.push.as_ref()) {
        Some(push) => registrar.with_push(push),
        None => registrar,
    })
}

/// Handle an incoming SIP packet from the transport layer.
async fn handle_packet(
    transaction_mgr: &Arc<TransactionManager>,
    registrar: &Arc<FcpRegistrar>,
    admission: &Arc<dyn fcp_sip::admission::NodeAdmission>,
    packet: InboundPacket,
) {
    // A source that kept failing authentication is told nothing until its
    // block ends (`docs/EDGE_SECURITY.md` §2.8).
    if !fcp_sip::auth_block::admit(packet.peer().ip()) {
        return;
    }
    // Try parsing as a request
    if let Some(req) = parse_request(packet.payload()) {
        let ctx = TransportContext::new(
            transport::map_transport(packet.transport()),
            packet.peer(),
            packet.stream().cloned(),
        );

        // ACK doesn't create a transaction
        if req.method() == &Method::Ack {
            let absorbed = match TransactionKey::from_request(&req, true) {
                Some(key) => {
                    transaction_mgr
                        .ack_received(&key.with_method(Method::Invite))
                        .await
                }
                None => false,
            };
            if !absorbed {
                transaction_mgr.success_ack_received(&req).await;
            }
            return;
        }

        let handle = transaction_mgr.receive_request(req.clone(), ctx).await;
        // The transaction layer answers a retransmission itself.
        if handle.is_retransmission() {
            return;
        }

        let registrar = Arc::clone(registrar);
        let admission = Arc::clone(admission);
        let peer = packet.peer();
        // The request's lines name its tenant once the registrar knows it
        // (`docs/LOG_VIEWER.md` L2).
        let span = tracing::info_span!(
            "sip",
            method = %req.method().as_str(),
            tenant_id = tracing::field::Empty,
        );
        tokio::spawn(tracing::Instrument::instrument(
            async move {
                dispatcher::dispatch_request(&req, handle, &registrar, Some(&admission), peer)
                    .await;
            },
            span,
        ));
        return;
    }

    // Try parsing as a response (pass to transaction manager)
    if let Some(response) = parse_response(packet.payload()) {
        transaction_mgr.receive_response(response).await;
        return;
    }

    // SIP keep-alive (CRLF per RFC 5626)
    if matches!(packet.payload().as_ref(), b"\r\n" | b"\r\n\r\n") {
        tracing::trace!(
            peer = %packet.peer(),
            "SIP keep-alive received"
        );
        return;
    }

    warn!(
        peer = %packet.peer(),
        len = packet.payload().len(),
        "Unparsable packet received"
    );
}

/// Initialize tracing subscriber based on configuration.
fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// The command line's and environment's overrides (`FCP_REGISTRAR_*`):
/// pins, which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    pins.set("logging.level", cli.log_level.clone())
        .set("logging.format", cli.log_format.clone())
        .set("sip.udp_bind", cli.sip_bind.clone())
        .set("sip.tcp_bind", cli.sip_bind.clone())
        .set("sip.sips_bind", cli.sips_bind.clone())
        .set("sip.ws_bind", cli.ws_bind.clone())
        .set("sip.wss_bind", cli.wss_bind.clone())
        .set(
            "sip.tls_cert_path",
            cli.tls_cert.as_ref().map(|p| p.display().to_string()),
        )
        .set(
            "sip.tls_key_path",
            cli.tls_key.as_ref().map(|p| p.display().to_string()),
        )
        .set("storage.database_url", cli.database_url.clone())
        .set("http.api_token", cli.api_token.clone())
        .set("settings.admin_url", cli.settings_admin_url.clone())
        .set("settings.token", cli.settings_token.clone());
    if let Some(bind) = &cli.http_bind {
        let addr: std::net::SocketAddr = bind
            .parse()
            .map_err(|e| anyhow::anyhow!("Invalid HTTP bind address '{}': {}", bind, e))?;
        pins.set("http.bind_address", Some(addr));
    }
    Ok(pins)
}

/// Take each live setting as the admin changes it: the registrar made
/// again for what it holds, authentication switched in place, admission,
/// the exempt sources, the authentication blocks and the drain's wait
/// changed. Restart-only settings never reach here changed: the client
/// holds them as the node started.
async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<RegistrarConfig>>,
    registrar: tokio::sync::watch::Sender<Arc<FcpRegistrar>>,
    push_apps: Arc<fcp_core::push::PushApps>,
    events: Arc<dyn fcp_events::EventPublisher>,
    storage: Arc<fcp_core::DynStorage>,
    admission: Arc<fcp_sbc_core::AdmissionController>,
    drain: Arc<fcp_sip::drain::Drain>,
) {
    let mut was = settings.borrow_and_update().clone();
    let mut apps_changed = push_apps.subscribe();
    // Apps read between the registrar's first build and this subscription
    // are not a change it would see: make it again once, then follow.
    apps_changed.mark_changed();
    loop {
        tokio::select! {
            changed = settings.changed() => if changed.is_err() { break },
            changed = apps_changed.changed() => {
                if changed.is_err() {
                    break;
                }
                apps_changed.borrow_and_update();
                registrar.send_replace(create_registrar(&was, &storage, &push_apps, &events));
                info!("Registrar made again with the stored push apps");
                continue;
            }
        }
        let now = settings.borrow_and_update().clone();
        let held = |c: &RegistrarConfig| {
            (
                c.registrar.realm.clone(),
                c.registrar.digest_uri_check,
                c.service.default_tenant_id,
                c.push
                    .as_ref()
                    .map(|p| (p.max_expires, format!("{:?}", p.payload))),
            )
        };
        if held(&was) != held(&now) {
            registrar.send_replace(create_registrar(&now, &storage, &push_apps, &events));
            info!(realm = %now.registrar.realm, "Registrar made again with its new settings");
        } else if was.registrar.auth_enabled != now.registrar.auth_enabled {
            let r = registrar.borrow().clone();
            if now.registrar.auth_enabled {
                r.enable_auth();
            } else {
                r.disable_auth();
            }
            info!(
                auth = now.registrar.auth_enabled,
                "REGISTER authentication switched"
            );
        }
        {
            let r = &now.registrar;
            registrar
                .borrow()
                .set_expiry_limits(r.default_expires, r.min_expires, r.max_expires);
        }
        if serde_json::to_value(&was.admission).ok() != serde_json::to_value(&now.admission).ok() {
            if let Err(e) = admission.update_config(now.admission.resolve()) {
                warn!(error = %e, "[admission] not applied");
            }
        }
        if was.sip.trusted_sources != now.sip.trusted_sources {
            match fcp_sip::emergency::TrustedEdges::parse(&now.sip.trusted_sources) {
                Ok(edges) => fcp_sip::ingress::Exemptions::new()
                    .networks("[sip] trusted_sources", edges)
                    .install(),
                Err(e) => warn!(error = %e, "[sip] trusted_sources not applied"),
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
        drain.set_wait_secs(now.service.drain_wait_secs);
        was = now;
    }
}

/// Run the HTTP health/status server. The probes — `/health`, `/ready` —
/// are open; the operator routes — `/status`, `/drain` — are behind
/// `[http] api_token`, as on every other binary
/// (`docs/DEPLOYMENT_GAPS.md` §1.3).
/// Serves on `bind_addr` and follows it (`docs/LIVE_SETTINGS.md` L5).
async fn run_health_server(
    bind_addr: fcp_settings::client::Settings<std::net::SocketAddr>,
    state: Arc<AppState>,
) -> Result<()> {
    let public = Router::new()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler));
    let protected = Router::new()
        .route("/status", get(status_handler))
        .route(
            "/drain",
            post(start_drain_handler).delete(stop_drain_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_api_token,
        ));
    let app = public.merge(protected).with_state(state);

    let address = bind_addr;
    let bind_addr = *address.get();
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    info!(%bind_addr, "HTTP health server started");
    fcp_settings::client::serve_following(
        "http",
        listener,
        address,
        fcp_settings::client::REBIND_GRACE,
        move |listener, stop| {
            let app = app.clone();
            async move {
                if let Err(e) = axum::serve(listener, app)
                    .with_graceful_shutdown(stop)
                    .await
                {
                    tracing::error!(%e, "The http listener failed");
                }
            }
        },
    )
    .await;
    Ok(())
}

async fn require_api_token(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let expected = state.api_token.get();
    let Some(expected_token) = expected.as_deref() else {
        return next.run(request).await;
    };

    let auth_header = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let token = auth_header.strip_prefix("Bearer ").unwrap_or(auth_header);

    // Compared in time that does not depend on how much of the token the
    // caller guessed right (`docs/EDGE_SECURITY.md` §2.6).
    if !token.is_empty() && fcp_core::secret::constant_time_eq(token, expected_token) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid or missing authentication token"})),
        )
            .into_response()
    }
}

async fn health_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "healthy",
        "service": "fcp-registrar"
    }))
}

async fn status_handler(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let uptime = state.start_time.elapsed();
    let registrations_handled = state.registrations_handled.load(Ordering::Relaxed);

    Json(serde_json::json!({
        "status": if state.drain.is_draining() { "draining" } else { "healthy" },
        "service": "fcp-registrar",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_seconds": uptime.as_secs(),
        "registrations_handled": registrations_handled,
        "draining": state.drain.is_draining(),
        "registrations_held": state.drain.carrying().await,
        "replica": state.replica.json(),
        // docs/SIGN_IN_SECURITY.md: this node's blocks (with every node's shared).
        "auth_block": fcp_sip::auth_block::json(),
    }))
}

/// Whether this node should be sent devices: `503` while it is draining,
/// so a load balancer or a DNS SRV weight stops choosing it
/// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). `/health` keeps answering
/// `200`, so a liveness probe does not kill the process mid-drain.
async fn ready_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    answer(fcp_sip::drain::ready_body(&state.drain).await)
}

/// Start a drain: this node grants short registrations so its devices come
/// back somewhere that is serving, and waits for them to go.
async fn start_drain_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    answer(fcp_sip::drain::start_body(&state.drain).await)
}

/// Call a drain off: the node registers devices normally again.
async fn stop_drain_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    answer(fcp_sip::drain::stop_body(&state.drain).await)
}

/// What the shared drain answered, as this router's response.
fn answer((code, body): (u16, serde_json::Value)) -> (StatusCode, Json<serde_json::Value>) {
    let code = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (code, Json(body))
}
