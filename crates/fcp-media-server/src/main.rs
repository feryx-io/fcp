//! fcp-media-server — Standalone REST media processing server.
//!
//! Wraps forge-api's `ApiServer` with FCP-style TOML configuration,
//! CLI argument parsing, and structured tracing. Provides session
//! management, conferencing, WebRTC, AI integration, Prometheus
//! metrics, authentication, rate limiting, TLS, and graceful shutdown.
//!
//! This binary is pure HTTP/RTP — no SIP stack is included.

use anyhow::{Context, Result};
use clap::Parser;
use forge_api::ApiServer;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

mod config;

use config::MediaServerConfig;

/// FCP Media Server - Standalone Media Processing Engine
#[derive(Parser, Debug)]
#[command(
    name = "fcp-media",
    version,
    about = "Standalone media processing server for the Ferrous Communications Platform",
    long_about = "A REST media server wrapping forge-api with session management,\n\
                  conferencing, WebRTC, AI integration, Prometheus metrics,\n\
                  authentication, rate limiting, TLS, and graceful shutdown."
)]
struct Cli {
    /// Path to configuration file
    #[arg(
        short = 'c',
        long = "config",
        value_name = "FILE",
        help = "Path to TOML configuration file",
        env = "FCP_MEDIA_CONFIG"
    )]
    config: Option<std::path::PathBuf>,

    /// Log level override
    #[arg(
        short = 'l',
        long = "log-level",
        value_name = "LEVEL",
        help = "Override log level (trace, debug, info, warn, error)",
        env = "FCP_MEDIA_LOG_LEVEL"
    )]
    log_level: Option<String>,

    /// Log format
    #[arg(
        long = "log-format",
        value_name = "FORMAT",
        help = "Log format (json, pretty, compact)",
        env = "FCP_MEDIA_LOG_FORMAT"
    )]
    log_format: Option<String>,

    /// HTTP bind address override
    #[arg(
        long = "http-bind",
        value_name = "ADDR",
        help = "Override HTTP bind address (e.g., 0.0.0.0:8080)",
        env = "FCP_MEDIA_HTTP_BIND"
    )]
    http_bind: Option<String>,

    /// Public IP address for RTP/SDP media
    #[arg(
        long = "public-ip",
        value_name = "IP",
        help = "Public IP for RTP (required in Docker or behind NAT)",
        env = "FCP_MEDIA_PUBLIC_IP"
    )]
    public_ip: Option<String>,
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
        env = "FCP_MEDIA_DATABASE_URL",
        hide_env_values = true
    )]
    database_url: Option<String>,

    /// `[auth] tokens`, comma-separated from the environment, for a secret store or a compose
    /// `.env` to inject; wins over the file (`docs/SHIP_AND_OPERATE.md`
    /// phase 2).
    #[arg(
        long = "auth-tokens",
        value_name = "TOKEN",
        env = "FCP_MEDIA_AUTH_TOKENS",
        hide_env_values = true
    )]
    auth_tokens: Option<String>,

    /// `[settings] admin_url`: the admin this node fetches its settings
    /// from (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[arg(
        long = "settings-admin-url",
        value_name = "URL",
        env = "FCP_MEDIA_SETTINGS_ADMIN_URL"
    )]
    settings_admin_url: Option<String>,

    /// `[settings] token`: the admin's `[settings] node_token`.
    #[arg(
        long = "settings-token",
        value_name = "TOKEN",
        env = "FCP_MEDIA_SETTINGS_TOKEN",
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
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }

    // 1. Parse CLI arguments
    let cli = Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C7).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-media-server.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<MediaServerConfig>(
        "media",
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
        return fcp_settings::client::check_config::<MediaServerConfig>(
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

    let settings = fcp_settings::client::SettingsClient::<MediaServerConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on: forge-api's server is built from it
    // once, so every setting but the drift the beacon reports waits for
    // the next start (`docs/CONFIGURATION_IN_DATABASE.md` C7).
    let config: MediaServerConfig = (*settings.current()).clone();

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-media starting"
    );

    // 5. The database, for the beacon's check (`docs/SERVICES.md`).
    let database: Option<Arc<fcp_storage_postgres::PostgresStorage>> =
        if let Some(ref db_url) = config.storage.database_url {
            match fcp_storage_postgres::PostgresStorage::new(fcp_storage_postgres::PostgresConfig {
                connection_string: db_url.clone(),
                read_replica_url: config.storage.read_replica_url.clone(),
                max_replica_lag: Duration::from_secs(config.storage.max_replica_lag_secs),
                max_connections: config.storage.max_connections,
                connection_timeout: Duration::from_secs(30),
                encryption: None,
            })
            .await
            {
                Ok(storage) => {
                    info!("PostgreSQL connected");
                    Some(Arc::new(storage))
                }
                Err(e) => {
                    warn!(error = %e, "Failed to connect to PostgreSQL; the beacon reports it");
                    None
                }
            }
        } else {
            None
        };

    // The replica's lag threshold, taken when it changes
    // (`docs/LIVE_SETTINGS.md` L3); forge-api's server is built once.
    if let Some(database) = database.clone() {
        let mut lag = settings.section(|c: &MediaServerConfig| c.storage.max_replica_lag_secs);
        tokio::spawn(async move {
            while lag.changed().await.is_ok() {
                database.set_max_replica_lag(Duration::from_secs(*lag.get()));
            }
        });
    }

    // 6. Convert to ApiServerConfig
    let api_config = config::to_api_server_config(&config);

    // 6. Create ApiServer
    let server = ApiServer::new(api_config).await;
    follow_live(&settings, server.controls());
    // The HTTP listener follows `http.bind_address` (`docs/LIVE_SETTINGS.md`
    // L5): forge-api hands it over to be served here.
    let server = server.with_http_serve(Box::new({
        let address = settings.section(|c: &MediaServerConfig| c.http.bind_address);
        let https = settings.section(|c: &MediaServerConfig| (c.tls.enabled, c.tls.bind));
        let tls_files =
            settings.section(|c: &MediaServerConfig| (c.tls.cert.clone(), c.tls.key.clone()));
        move |listener, router, shutdown| {
            Box::pin(async move {
                let shutdown = fcp_settings::client::Shutdown::on(shutdown);
                // HTTPS on `[tls] bind` while `enabled` says so, following
                // both (`docs/LIVE_SETTINGS.md` L5).
                tokio::spawn({
                    let (router, shutdown) = (router.clone(), shutdown.clone());
                    let identity: Arc<tokio::sync::OnceCell<axum_server::tls_rustls::RustlsConfig>> =
                        Arc::new(tokio::sync::OnceCell::new());
                    fcp_settings::client::serve_following_by(
                        "https",
                        None,
                        (false, None),
                        https,
                        |(on, bind): &(bool, Option<std::net::SocketAddr>)| bind.filter(|_| *on),
                        fcp_settings::client::REBIND_GRACE,
                        move |listener, _, stop| {
                            let (router, shutdown, identity, tls_files) = (
                                router.clone(),
                                shutdown.clone(),
                                Arc::clone(&identity),
                                tls_files.clone(),
                            );
                            async move {
                                let made = identity
                                    .get_or_try_init(|| async { https_identity(tls_files) })
                                    .await;
                                let rustls = match made {
                                    Ok(rustls) => rustls.clone(),
                                    Err(e) => {
                                        tracing::error!(error = %format!("{e:#}"), "HTTPS cannot be served");
                                        fcp_core::live::report_rebuild("https", Some(format!("{e:#}")));
                                        shutdown.or(stop).await;
                                        return;
                                    }
                                };
                                let address = listener.local_addr().ok();
                                let server = match listener
                                    .into_std()
                                    .and_then(|l| axum_server::from_tcp_rustls(l, rustls))
                                {
                                    Ok(server) => server,
                                    Err(e) => {
                                        tracing::error!(error = %e, "The HTTPS listener could not start");
                                        fcp_core::live::report_rebuild("https", Some(e.to_string()));
                                        shutdown.or(stop).await;
                                        return;
                                    }
                                };
                                info!(address = ?address, "HTTPS API listening");
                                let handle = axum_server::Handle::new();
                                let stopping = handle.clone();
                                tokio::spawn(async move {
                                    tokio::select! {
                                        _ = shutdown.wait() => stopping.shutdown(),
                                        _ = stop => stopping.graceful_shutdown(None),
                                    }
                                });
                                if let Err(e) = server
                                    .handle(handle)
                                    .serve(router.into_make_service_with_connect_info::<std::net::SocketAddr>())
                                    .await
                                {
                                    tracing::error!(error = %e, "HTTPS server error");
                                }
                            }
                        },
                    )
                });
                fcp_settings::client::serve_following(
                    "http",
                    listener,
                    address,
                    fcp_settings::client::REBIND_GRACE,
                    move |listener, stop| {
                        let (router, shutdown) = (router.clone(), shutdown.clone());
                        async move {
                            if let Err(e) = axum::serve(
                                listener,
                                router
                                    .into_make_service_with_connect_info::<std::net::SocketAddr>(),
                            )
                            .with_graceful_shutdown(shutdown.or(stop))
                            .await
                            {
                                tracing::error!(%e, "The http listener failed");
                            }
                        }
                    },
                )
                .await;
                Ok(())
            })
        }
    }));

    // Initialize cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    // Membership, joined or left as `[cluster] enabled` says now
    // (`docs/LIVE_SETTINGS.md` L5): made whenever there is a Redis.
    let membership = settings.section(|c: &MediaServerConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            c.http.bind_address,
            None,
        )
    });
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
                        node_id: config.service.node_id.clone(),
                        node_type: config.service.service_type.clone(),
                        http_address: config.http.bind_address,
                        sip_address: "0.0.0.0:0".parse().unwrap(),
                        sip_tls_address: None,
                        capabilities: vec![
                            "media".to_string(),
                            "rtp".to_string(),
                            "transcoding".to_string(),
                            "recording".to_string(),
                        ],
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
                    let cm = fcp_cluster::ClusterManager::new(redis, member);
                    cm.reconfigure((*membership.get()).clone());
                    let _handle = cm.start();
                    fcp_settings::client::follow_membership(cm.clone(), membership.clone());
                    if config.cluster.enabled {
                        info!("Cluster membership started");
                    }
                    Some(cm)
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

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "media")
                .region(fcp_cluster::resolve_region(
                    config.cluster.region.as_deref(),
                ))
                .member(config.cluster.enabled)
                .http(config.http.bind_address),
        )
        .membership_now({
            let membership = membership.clone();
            move || (*membership.get()).clone()
        })
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([
            (
                "recording.base_dir",
                config.recording.base_dir.display().to_string(),
            ),
            (
                "recording.prompts_dir",
                config.recording.prompts_dir.display().to_string(),
            ),
        ]);
        if let Some(database) = &database {
            beacon = beacon.check(fcp_cluster::Check::database(database.ping_check()));
        }
        // The store's version each tick, and what this node applied.
        beacon = beacon.settings(settings.beacon());
        beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        })
    });

    info!(
        http = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        tls = config.tls.enabled,
        auth = !config.auth.disable_auth,
        "fcp-media ready — listening for API requests"
    );

    // 8. Serve with graceful shutdown on SIGINT/SIGTERM, for at most
    // `service.shutdown_timeout_secs` (live: read when the stop comes).
    let shutdown_limit = settings.section(|c: &MediaServerConfig| c.service.shutdown_timeout_secs);
    let shutdown_signal = async move {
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

        info!("Closing the API");
    };
    let shutdown = fcp_settings::client::Shutdown::on(shutdown_signal);

    let mut served = Ok(());
    let stopping = shutdown.clone();
    fcp_settings::client::within_shutdown_limit(
        async {
            served = server.serve_with_shutdown(stopping.wait()).await;
        },
        shutdown,
        || Duration::from_secs(*shutdown_limit.get()),
    )
    .await;
    served.context("API server error")?;

    // Shutdown cluster manager
    #[cfg(feature = "storage-redis")]
    if let Some(ref cm) = _cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    info!("Shutdown complete");
    Ok(())
}

fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// The command line's and environment's overrides (`FCP_MEDIA_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("media.public_ip", given(&cli.public_ip))
        .set("storage.database_url", given(&cli.database_url))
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

/// What forge-api's server takes while it runs (`docs/LIVE_SETTINGS.md`
/// L3): the tokens, CORS, the rate limit, the AI endpoints and the mixer's
/// buffer for the next request or room, and the HTTPS identity for the next
/// handshake, kept current with its settings and files. A change the server
/// refuses keeps what it has and fails the beacon's `rebuild` check.
fn follow_live(
    settings: &fcp_settings::client::SettingsClient<MediaServerConfig>,
    controls: forge_api::server::ApiControls,
) {
    fn follow<S, F>(mut section: fcp_settings::client::Settings<S>, apply: F)
    where
        S: Send + Sync + 'static,
        F: Fn(&S) -> Result<(), String> + Send + 'static,
    {
        tokio::spawn(async move {
            while section.changed().await.is_ok() {
                let result = apply(&section.get());
                if let Err(e) = &result {
                    warn!(error = %e, "a setting was not applied; the value in use is kept");
                }
                fcp_core::live::report_rebuild("http", result.err());
            }
        });
    }

    // New sessions take ports from the range as it is now (L5).
    let c = controls.clone();
    fcp_settings::client::follow_rtp_range(
        settings.section(|s: &MediaServerConfig| (s.media.rtp_port_start, s.media.rtp_port_end)),
        move |start, end| {
            let c = c.clone();
            async move { c.set_port_range(start, end).await }
        },
    );
    let c = controls.clone();
    follow(
        settings.section(|s: &MediaServerConfig| (s.auth.disable_auth, s.auth.tokens.clone())),
        move |(disable, tokens)| c.set_auth(*disable, tokens, &[]),
    );
    let c = controls.clone();
    follow(
        settings
            .section(|s: &MediaServerConfig| (s.http.enable_cors, s.http.allowed_origins.clone())),
        move |(enabled, origins)| c.set_cors(*enabled, origins),
    );
    let c = controls.clone();
    follow(
        settings.section(|s: &MediaServerConfig| {
            (s.http.rate_limit_requests, s.http.rate_limit_window_secs)
        }),
        move |(requests, window)| {
            c.set_rate_limit(*requests, Duration::from_secs(*window));
            Ok(())
        },
    );
    let c = controls.clone();
    follow(
        settings.section(|s: &MediaServerConfig| s.ai.allowed_endpoints.clone()),
        move |endpoints| {
            c.set_ai_allowed_endpoints(endpoints.clone());
            Ok(())
        },
    );
    let c = controls.clone();
    follow(
        settings.section(|s: &MediaServerConfig| s.media.mixer_max_buffer_frames),
        move |frames| {
            c.set_mixer_max_buffer_frames(*frames);
            Ok(())
        },
    );
}

/// The HTTPS identity from `[tls] cert` and `key`, rebuilt when the paths
/// or the files change (`docs/LIVE_SETTINGS.md` L1).
fn https_identity(
    tls: fcp_settings::client::Settings<(Option<PathBuf>, Option<PathBuf>)>,
) -> anyhow::Result<axum_server::tls_rustls::RustlsConfig> {
    let reloading = fcp_core::tls::Reloading::new(
        "https",
        move || (*tls.get()).clone(),
        |(cert, key): &(Option<PathBuf>, Option<PathBuf>)| {
            [cert, key].into_iter().flatten().cloned().collect()
        },
        |(cert, key): &(Option<PathBuf>, Option<PathBuf>)| {
            let (Some(cert), Some(key)) = (cert, key) else {
                anyhow::bail!("tls.enabled is true but tls.cert and tls.key are not both set");
            };
            https_config(cert, key)
        },
    )?;
    let rustls = axum_server::tls_rustls::RustlsConfig::from_config(reloading.current());
    let swap = rustls.clone();
    reloading
        .on_swap(move |config| swap.reload_from_config(config))
        .keep_for_process();
    Ok(rustls)
}

/// A rustls server config for HTTPS from PEM files.
fn https_config(cert: &Path, key: &Path) -> anyhow::Result<rustls::ServerConfig> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("certificate {}", cert.display()))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("certificate {}", cert.display()))?;
    let key =
        PrivateKeyDer::from_pem_file(key).with_context(|| format!("key {}", key.display()))?;
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("certificate and key")?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}
