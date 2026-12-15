//! fcp-link: a site's link to its cloud (`docs/HYBRID_CONTROL_PLANE.md`
//! §3, phase 1). At a site — a tenant's own stack on the tenant's own
//! network — this process enrolls once, with the one-time token a tenant
//! administrator minted in the cloud, and holds the certificate and the
//! secret that enrollment gave in its state directory. From then on it
//! heartbeats what it finds at the site: its own release, and every node
//! of the site's cluster when it has the site's Redis. With the site's
//! Postgres (phase 3) it keeps that a copy of the tenant's configuration:
//! a snapshot from the cloud, then every change as the cloud journals it,
//! applied through the same storage crate the cloud writes with. Later
//! phases carry records up over the same link. It opens no inbound port
//! but its own health check, which also takes the site's pushes
//! (`POST /push`, `docs/PUSH.md` §2.4); every connection is to the cloud.

mod cli;
mod config;
mod events;
mod firmware;
mod link;
mod logs;
mod mail;
mod requests;
mod ship;
mod sync;

use anyhow::{Context, Result};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use std::sync::Arc;
use tokio::signal;
use tracing::{error, info, warn};

use crate::cli::Cli;
use crate::config::LinkFileConfig;
use crate::link::{Link, LinkStatus};

#[derive(Clone)]
struct AppState {
    link: Arc<Link>,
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
    // The file, the pins, and the settings delivered by the site's admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C8).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-link.toml"),
        cli.check_config,
    )?;
    let (file_config, options) = fcp_settings::client::prepare::<LinkFileConfig>(
        "link",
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
        return fcp_settings::client::check_config::<LinkFileConfig>(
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
    info!(
        version = env!("CARGO_PKG_VERSION"),
        service = "fcp-link",
        "Starting FCP Link"
    );
    let settings = fcp_settings::client::SettingsClient::<LinkFileConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on: the push token is read per push through
    // `settings`; the rest is restart-only and stays as it is here until
    // the next start.
    let config: LinkFileConfig = (*settings.current()).clone();

    let link = Arc::new(
        Link::new(
            settings.clone(),
            settings.section(|c: &LinkFileConfig| c.site.push_token.clone()),
        )
        .await?,
    );
    link.follow();
    let state = AppState {
        link: Arc::clone(&link),
    };
    let app = Router::new()
        .route("/health", get(health))
        .route("/status", get(status))
        .route("/push", post(push))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(config.health.bind_address)
        .await
        .with_context(|| format!("binding {}", config.health.bind_address))?;
    info!(bind = %config.health.bind_address, "Health check listening");
    // The address followed (`docs/LIVE_SETTINGS.md` L5).
    let health_address = settings.section(|c: &LinkFileConfig| c.health.bind_address);
    let health_task = tokio::spawn(async move {
        fcp_settings::client::serve_following(
            "health",
            listener,
            health_address,
            fcp_settings::client::REBIND_GRACE,
            move |listener, stop| {
                let app = app.clone();
                async move {
                    if let Err(e) = axum::serve(listener, app)
                        .with_graceful_shutdown(stop)
                        .await
                    {
                        error!(error = %e, "The health listener failed");
                    }
                }
            },
        )
        .await;
    });

    // Say this process is there, to the site's Redis (`docs/SERVICES.md`):
    // the site's admin lists it, and its link carries it up.
    let beacon = config.site.redis_url.as_ref().map(|url| {
        let watched = Arc::clone(&link);
        let beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "link")
                .http(config.health.bind_address),
        )
        // The address as it is now (`docs/LIVE_SETTINGS.md` L5).
        .identity_now({
            let http = settings.section(|c: &LinkFileConfig| c.health.bind_address);
            move |i| i.http_address = Some(http.get().to_string())
        })
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([
            ("link.state_dir", config.link.state_dir.clone()),
            (
                "site.firmware_dir",
                config.site.firmware_dir.clone().unwrap_or_default(),
            ),
        ])
        // The site admin's settings version each tick, and what this link
        // applied.
        .settings(settings.beacon())
        // The cloud: not required, a site goes on alone.
        .check(
            fcp_cluster::Check::new("cloud", false, move || {
                let status = watched.status();
                async move {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    let window = status.heartbeat_interval_secs.max(1) * 3;
                    match status.last_heartbeat_ok_at {
                        Some(at) if now.saturating_sub(at) <= window => Ok(()),
                        _ if !status.enrolled => Err("not enrolled".to_string()),
                        _ => Err(status
                            .last_heartbeat_error
                            .unwrap_or_else(|| "no heartbeat answered".to_string())),
                    }
                }
            })
            // Something the site depends on: lost is `fcpDependencyLost`.
            .dependency(),
        );
        beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        })
    });

    let run = Arc::clone(&link);
    let run_task = tokio::spawn(async move { run.run().await });

    shutdown_signal().await;
    info!("Shutdown signal received");
    run_task.abort();
    health_task.abort();
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }
    info!("Shutdown complete");
    Ok(())
}

async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    let status = state.link.status();
    Json(serde_json::json!({
        "status": "ok",
        "enrolled": status.enrolled,
        "link_up": status.last_heartbeat_ok_at.is_some(),
    }))
}

async fn status(State(state): State<AppState>) -> Json<LinkStatus> {
    Json(state.link.status())
}

/// POST /push — a push from one of the site's call managers, which holds
/// no keys: sent up the link for the cloud to send, and what came of it
/// passed back (`docs/PUSH.md` §2.4). Behind `[site] push_token`.
async fn push(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(push): Json<fcp_core::push::RelayedPush>,
) -> Response {
    let refuse = |status: StatusCode, error: &str| {
        (status, Json(serde_json::json!({ "error": error }))).into_response()
    };
    let Some(token) = state.link.push_token() else {
        return refuse(
            StatusCode::NOT_FOUND,
            "this link relays no pushes: set [site] push_token",
        );
    };
    let given = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if given != Some(token.as_str()) {
        return refuse(StatusCode::UNAUTHORIZED, "the push token is wrong");
    }
    match state.link.push(&push).await {
        Ok((status, body)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(body),
        )
            .into_response(),
        Err(e) => {
            warn!(error = %e, "A push could not be sent up the link");
            refuse(StatusCode::SERVICE_UNAVAILABLE, &format!("{e:#}"))
        }
    }
}

/// The command line's and environment's overrides (`FCP_LINK_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("link.enrollment_token", given(&cli.enrollment_token))
        .set("link.cloud_url", given(&cli.cloud_url))
        .set("link.link_url", given(&cli.link_url))
        .set("site.database_url", given(&cli.site_database_url))
        .set("site.push_token", given(&cli.push_token))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    pins
}

fn init_tracing(logging: &config::LoggingConfig) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, true) {
        eprintln!("logging: {e:#}");
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = signal::ctrl_c().await {
            warn!(error = %e, "Failed to listen for Ctrl-C");
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match signal::unix::signal(signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => warn!(error = %e, "Failed to listen for SIGTERM"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
