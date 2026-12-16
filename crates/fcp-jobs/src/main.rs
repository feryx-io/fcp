//! FCP Jobs - Async job processing service
//!
//! This service processes background jobs asynchronously using a Redis-backed queue.
//! It supports multiple job types, retry logic, and priority queuing.

mod archive;
mod cdr;
mod cli;
mod config;
mod job;
mod queue;
mod worker;

use anyhow::{Context, Result};
use axum::{extract::State, http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use clap::Parser;
use std::sync::Arc;
use tokio::signal;
use tower_http::trace::TraceLayer;
use tracing::{error, info, warn};

use crate::cli::Cli;
use crate::config::JobsConfig;
use crate::queue::JobQueue;
use crate::worker::WorkerPool;

/// A role made again when its settings change (live,
/// `docs/CONFIGURATION_IN_DATABASE.md` C8): whether it runs is decided at
/// startup, what it runs with is not.
type Role<R> = Arc<tokio::sync::RwLock<Option<Arc<R>>>>;

/// Application state shared across handlers
#[derive(Clone)]
struct AppState {
    config: fcp_settings::client::Settings<JobsConfig>,
    queue: Arc<JobQueue>,
    worker_pool: Arc<WorkerPool>,
    cdr: Role<cdr::CdrRole>,
    cdr_archive: Role<archive::CdrArchiveRole>,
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

    // The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C8).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-jobs.toml"),
        cli.check_config,
    )?;
    let pins = pins(&cli);
    let (file_config, options) = fcp_settings::client::prepare::<JobsConfig>(
        "jobs",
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
        return fcp_settings::client::check_config::<JobsConfig>(&options, no_checks);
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
        init_logging(&logging.level, &logging.format)?;
    }

    let settings =
        fcp_settings::client::SettingsClient::<JobsConfig>::start(options, no_checks).await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings`; restart-only ones stay as they are here until
    // the next start.
    let config: JobsConfig = (*settings.current()).clone();

    info!(
        service = "fcp-jobs",
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "Starting FCP Jobs service"
    );

    // Connect to Redis and create job queue
    let queue = JobQueue::new(
        &config.redis.url,
        config.redis.queue_prefix.clone(),
        config.redis.connection_timeout,
    )
    .await
    .context("Failed to create job queue")?;

    // Create worker pool
    let worker_pool = WorkerPool::new(
        queue.clone(),
        settings.section(|c: &JobsConfig| c.workers.clone()),
        settings.section(|c: &JobsConfig| c.retry.clone()),
    );

    // Start workers
    let worker_handles = worker_pool.start().await;
    let worker_pool = Arc::new(worker_pool);
    // The count followed (`docs/LIVE_SETTINGS.md` L4).
    {
        let pool = Arc::clone(&worker_pool);
        let mut count = settings.section(|c: &JobsConfig| c.workers.count);
        tokio::spawn(async move {
            while count.changed().await.is_ok() {
                // The count this change carries: another section may not
                // have been told yet.
                pool.resize_to(*count.get());
                info!(workers = *count.get(), "Worker count changed");
            }
        });
    }

    // The CDR processor role (docs/CDR_PIPELINE.md)
    let cdr_role = if config.cdr.enabled {
        Some(Arc::new(
            cdr::CdrRole::start(&config)
                .await
                .context("Failed to start the CDR processor")?,
        ))
    } else {
        None
    };

    // The CDR archive role (docs/CDR_PIPELINE.md §13, phase 5)
    let archive_role = if config.cdr_archive.enabled {
        Some(Arc::new(
            archive::CdrArchiveRole::start(&config)
                .await
                .context("Failed to start the CDR archive")?,
        ))
    } else {
        None
    };

    // Create application state
    let state = AppState {
        config: settings.section(|c: &JobsConfig| c.clone()),
        queue: Arc::new(queue),
        worker_pool: Arc::clone(&worker_pool),
        cdr: Arc::new(tokio::sync::RwLock::new(cdr_role.clone())),
        cdr_archive: Arc::new(tokio::sync::RwLock::new(archive_role.clone())),
    };
    // A role is made again with its section when that changes, started
    // when it comes to be enabled and stopped when it no longer is
    // (`docs/LIVE_SETTINGS.md` L4).
    remake_on_change(
        settings.section(|c: &JobsConfig| c.cdr.clone()),
        settings.clone(),
        Arc::clone(&state.cdr),
        "CDR processor",
        |config| config.cdr.enabled,
        |config| Box::pin(async move { cdr::CdrRole::start(&config).await }),
        |role| Box::pin(async move { role.stop().await }),
    );
    remake_on_change(
        settings.section(|c: &JobsConfig| c.cdr_archive.clone()),
        settings.clone(),
        Arc::clone(&state.cdr_archive),
        "CDR archive",
        |config| config.cdr_archive.enabled,
        |config| Box::pin(async move { archive::CdrArchiveRole::start(&config).await }),
        |role| Box::pin(async move { role.stop() }),
    );

    // The health listener, started and stopped with `health.enabled`
    // (`docs/LIVE_SETTINGS.md` L4). At startup a bind that fails stops the
    // node, as before; later, it is said on the beacon.
    let health_app = Router::new()
        .route("/health", get(health_handler))
        .route("/status", get(status_handler))
        .route("/metrics", get(metrics_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());
    // Its address followed too (`docs/LIVE_SETTINGS.md` L5).
    let shutdown = fcp_settings::client::Shutdown::on(shutdown_signal());
    let serve_health = {
        let address = settings.section(|c: &JobsConfig| c.health.bind_address);
        let shutdown = shutdown.clone();
        move |listener: tokio::net::TcpListener| {
            let (app, shutdown) = (health_app.clone(), shutdown.clone());
            tokio::spawn(fcp_settings::client::serve_following(
                "health",
                listener,
                address.clone(),
                fcp_settings::client::REBIND_GRACE,
                move |listener, stop| {
                    let (app, shutdown) = (app.clone(), shutdown.clone());
                    async move {
                        if let Err(e) = axum::serve(listener, app)
                            .with_graceful_shutdown(shutdown.or(stop))
                            .await
                        {
                            error!(error = %e, "Health check server error");
                        }
                    }
                },
            ))
        }
    };
    let bind_addr = config.health.bind_address;
    let server = Arc::new(tokio::sync::Mutex::new(if config.health.enabled {
        info!(bind_address = %bind_addr, "Starting health check server");
        let listener = tokio::net::TcpListener::bind(bind_addr)
            .await
            .with_context(|| format!("Failed to bind to {}", bind_addr))?;
        Some(serve_health(listener))
    } else {
        None
    }));
    {
        let server = Arc::clone(&server);
        let mut health = settings.section(|c: &JobsConfig| c.health.clone());
        tokio::spawn(async move {
            while health.changed().await.is_ok() {
                let now = health.get();
                let bind_addr = now.bind_address;
                let mut running = server.lock().await;
                match (now.enabled, running.is_some()) {
                    (true, false) => match tokio::net::TcpListener::bind(bind_addr).await {
                        Ok(listener) => {
                            info!(bind_address = %bind_addr, "Health check server started");
                            *running = Some(serve_health(listener));
                            fcp_core::live::report_rebuild("health", None);
                        }
                        Err(e) => {
                            let error = format!("cannot bind {bind_addr}: {e}");
                            warn!(error = %error, "Health check server not started");
                            fcp_core::live::report_rebuild("health", Some(error));
                        }
                    },
                    (false, true) => {
                        if let Some(handle) = running.take() {
                            handle.abort();
                        }
                        info!("Health check server stopped");
                        fcp_core::live::report_rebuild("health", None);
                    }
                    _ => {}
                }
            }
        });
    }

    // Say this process is there (`docs/SERVICES.md`).
    let mut beacon = fcp_cluster::ServiceBeacon::new(
        fcp_cluster::ServiceIdentity::new(&config.service.node_id, "jobs")
            .http(config.health.bind_address),
    )
    // The address as it is now (`docs/LIVE_SETTINGS.md` L5).
    .identity_now({
        let http = settings.section(|c: &JobsConfig| c.health.bind_address);
        move |i| i.http_address = Some(http.get().to_string())
    })
    // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
    .disks([(
        "cdr_archive.work_dir",
        config
            .cdr_archive
            .work_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    )]);
    let queue = Arc::clone(&state.queue);
    let cdr = Arc::clone(&state.cdr);
    beacon = beacon.load(move || {
        let queue = Arc::clone(&queue);
        let cdr = Arc::clone(&cdr);
        async move {
            let mut load = std::collections::BTreeMap::new();
            if let Ok(stats) = queue.get_stats().await {
                load.insert("jobs_queued".to_string(), stats.total_pending() as u64);
                load.insert("jobs_failed".to_string(), stats.failed as u64);
            }
            // The CDR stream this node processes, for the admin's
            // thresholds (docs/SNMP.md §2.4).
            let source = cdr.read().await.as_ref().map(|r| Arc::clone(&r.source));
            if let Some(source) = source {
                use fcp_cdr::consumer::RecordSource;
                if let Ok(s) = source.status().await {
                    load.insert("cdr_stream_length".to_string(), s.length);
                    load.insert("cdr_stream_pending".to_string(), s.pending);
                    load.insert("cdr_dead_letters".to_string(), s.dead_letters);
                }
            }
            load
        }
    });
    if let Some(role) = &cdr_role {
        beacon = beacon.check(fcp_cluster::Check::database(role.database.ping_check()));
    }
    // The store's version each tick, and what this node applied.
    beacon = beacon.settings(settings.beacon());
    let beacon = beacon.start(fcp_storage_redis::RedisConfig {
        url: config.redis.url.clone(),
        ..Default::default()
    });

    info!("FCP Jobs service started successfully");

    // Wait for shutdown signal
    shutdown.wait().await;

    info!("Shutdown signal received, stopping workers");

    // Shutdown worker pool
    state
        .worker_pool
        .shutdown(settings.current().workers.shutdown_timeout)
        .await;

    // Wait for workers to finish
    for handle in worker_handles {
        let _ = handle.await;
    }

    // Finish the CDR batch in hand; what is unacknowledged stays in the
    // stream for the next consumer.
    if let Some(role) = state.cdr.read().await.clone() {
        role.stop().await;
    }
    if let Some(role) = state.cdr_archive.read().await.clone() {
        role.stop();
    }

    beacon.shutdown().await;

    // Shutdown health check server
    if let Some(handle) = server.lock().await.take() {
        handle.abort();
    }

    info!("FCP Jobs service shutdown complete");
    Ok(())
}

type Boxed<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Make `role` again whenever `section` changes: the old one stopped (its
/// batch in hand finished), a new one started from the whole configuration
/// of the moment when `enabled` says so. A new one that cannot start leaves
/// none running, said on the beacon's `rebuild` check, and is tried again
/// at the next change.
fn remake_on_change<S, R>(
    mut section: fcp_settings::client::Settings<S>,
    settings: fcp_settings::client::SettingsClient<JobsConfig>,
    role: Role<R>,
    name: &'static str,
    enabled: fn(&JobsConfig) -> bool,
    start: fn(JobsConfig) -> Boxed<'static, Result<R>>,
    stop: fn(Arc<R>) -> Boxed<'static, ()>,
) where
    S: Send + Sync + 'static,
    R: Send + Sync + 'static,
{
    tokio::spawn(async move {
        while section.changed().await.is_ok() {
            let config = (*settings.current()).clone();
            let old = role.write().await.take();
            if let Some(old) = old {
                stop(old).await;
            }
            if !enabled(&config) {
                info!(role = name, "Settings changed: the role is off");
                fcp_core::live::report_rebuild(name, None);
                continue;
            }
            match start(config).await {
                Ok(new) => {
                    info!(role = name, "Settings changed: the role was made again");
                    *role.write().await = Some(Arc::new(new));
                    fcp_core::live::report_rebuild(name, None);
                }
                Err(e) => {
                    let error = format!("{e:#}");
                    error!(role = name, error = %error, "Settings changed: the role could not be made again");
                    fcp_core::live::report_rebuild(name, Some(error));
                }
            }
        }
    });
}

/// fcp-jobs has no startup checks of its own beyond reading.
fn no_checks(_: &JobsConfig) -> Result<()> {
    Ok(())
}

/// The command line's and environment's overrides (`FCP_JOBS_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("workers.count", cli.workers)
        .set("redis.url", given(&cli.redis_url))
        .set("cdr.database_url", given(&cli.database_url))
        .set("cdr_archive.database_url", given(&cli.database_url))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    pins
}

/// Initialize tracing/logging
fn init_logging(level: &str, format: &str) -> Result<()> {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    fcp_cluster::logging::init(level, format, true)
}

/// Health check endpoint
async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, "OK")
}

/// Status endpoint with queue and worker statistics
async fn status_handler(State(state): State<AppState>) -> impl IntoResponse {
    let stats = match state.queue.get_stats().await {
        Ok(stats) => stats,
        Err(e) => {
            error!(error = %e, "Failed to get queue stats");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "error": "Failed to get queue stats"
                })),
            )
                .into_response();
        }
    };

    let config = state.config.get();
    let status = serde_json::json!({
        "status": "operational",
        "service": "fcp-jobs",
        "version": env!("CARGO_PKG_VERSION"),
        "node_id": config.service.node_id,
        "workers": {
            "total": state.worker_pool.worker_count(),
            "active": state.worker_pool.active_workers(),
        },
        "queue": {
            "pending": {
                "critical": stats.critical_pending,
                "high": stats.high_pending,
                "normal": stats.normal_pending,
                "low": stats.low_pending,
                "total": stats.total_pending(),
            },
            "completed": stats.completed,
            "failed": stats.failed,
        },
        "cdr": match state.cdr.read().await.clone() {
            Some(role) => role.status().await,
            None => serde_json::Value::Null,
        },
        "cdr_archive": match state.cdr_archive.read().await.clone() {
            Some(role) => role.status().await,
            None => serde_json::Value::Null,
        },
        "config": {
            "max_retries": config.retry.max_retries,
            "job_timeout_secs": config.workers.job_timeout.as_secs(),
            "poll_interval_secs": config.workers.poll_interval.as_secs(),
        }
    });

    (StatusCode::OK, Json(status)).into_response()
}

/// Prometheus text: the CDR processor's and the archive's counters, for
/// the roles that run here.
async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    let node = state.config.get().service.node_id.clone();
    let mut body = match state.cdr.read().await.clone() {
        Some(role) => role.metrics(&node).await,
        None => String::new(),
    };
    if let Some(role) = state.cdr_archive.read().await.clone() {
        body.push_str(&role.metrics(&node).await);
    }
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        body,
    )
}

/// Graceful shutdown signal handler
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
        _ = ctrl_c => {
            info!("Received Ctrl+C signal");
        }
        _ = terminate => {
            info!("Received SIGTERM signal");
        }
    }

    info!("Initiating graceful shutdown");
}
