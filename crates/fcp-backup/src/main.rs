//! `fcp-backup`: the platform's database and files to restic repositories
//! off the box, as the admin sets them up (`docs/SCHEDULED_BACKUPS.md`).
//!
//! Every `[backup] poll_secs` it asks for each destination's scheduled run
//! that has come due, then claims and carries out every requested run (a
//! test, "Back up now", or the schedule's), one at a time, and says how
//! each went: on its row, and as `system.backup_completed` or
//! `system.backup_failed`.

mod api;
mod config;
mod files;
mod restic;
mod restore_system;
mod runner;

use anyhow::{Context, Result};
use clap::Parser;
use fcp_core::backup::{schedule_due, BackupRun, BackupRunKind, BackupRunState, BackupStore};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tracing::{error, info, warn};

#[derive(Parser, Debug)]
#[command(name = "fcp-backup", version = env!("CARGO_PKG_VERSION"))]
struct Cli {
    /// The TOML configuration.
    #[arg(
        short = 'c',
        long = "config",
        value_name = "PATH",
        env = "FCP_BACKUP_CONFIG"
    )]
    config: String,
    /// Load and validate the configuration, print it with every secret
    /// masked, and exit.
    #[arg(long = "check-config")]
    check_config: bool,
    /// `[storage] database_url`, from the environment.
    #[arg(
        long = "database-url",
        env = "FCP_BACKUP_DATABASE_URL",
        hide_env_values = true
    )]
    database_url: Option<String>,
    /// `[events] auth_token`, from the environment.
    #[arg(
        long = "events-auth-token",
        env = "FCP_BACKUP_EVENTS_AUTH_TOKEN",
        hide_env_values = true
    )]
    events_auth_token: Option<String>,
    /// `[events] server_url`, from the environment: a pin, for a node that
    /// reaches the events server by another address than the services do.
    #[arg(long = "events-server-url", env = "FCP_BACKUP_EVENTS_SERVER_URL")]
    events_server_url: Option<String>,
    /// `[http] token`, the admin's bearer token, from the environment.
    #[arg(
        long = "api-token",
        env = "FCP_BACKUP_API_TOKEN",
        hide_env_values = true
    )]
    api_token: Option<String>,
    /// `[settings] admin_url`: the admin this node fetches its settings
    /// from (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[arg(
        long = "settings-admin-url",
        value_name = "URL",
        env = "FCP_BACKUP_SETTINGS_ADMIN_URL"
    )]
    settings_admin_url: Option<String>,
    /// `[settings] token`: the admin's `[settings] node_token`.
    #[arg(
        long = "settings-token",
        value_name = "TOKEN",
        env = "FCP_BACKUP_SETTINGS_TOKEN",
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
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C8).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(Some(std::path::Path::new(&cli.config)), "fcp-backup.toml"),
        cli.check_config,
    )?;
    let (file_config, options) = fcp_settings::client::prepare::<config::BackupConfig>(
        "backup",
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
        return fcp_settings::client::check_config::<config::BackupConfig>(
            &options,
            config::validate,
        );
    }
    // Logging is bootstrap: the file's, before settings arrive.
    fcp_cluster::logging::init(
        &file_config.logging.level,
        &file_config.logging.format,
        true,
    )?;
    let settings = fcp_settings::client::SettingsClient::<config::BackupConfig>::start(
        options,
        config::validate,
    )
    .await?;
    // What this process starts on. What a run uses is read per run
    // through `settings`; restart-only settings stay as they are here
    // until the next start.
    let config: config::BackupConfig = (*settings.current()).clone();
    info!(version = env!("CARGO_PKG_VERSION"), node = %config.service.node_id, "fcp-backup starting");

    let storage = Arc::new(
        fcp_storage_postgres::PostgresStorage::new(fcp_storage_postgres::PostgresConfig::new(
            config.storage.database_url.clone(),
        ))
        .await
        .context("[storage] database_url")?,
    );
    tokio::fs::create_dir_all(&config.backup.work_dir)
        .await
        .with_context(|| format!("[backup] work_dir {}", config.backup.work_dir.display()))?;

    let beacon = config.cluster.redis_url.clone().map(|url| {
        fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "backup")
                .http(&config.http.bind_address),
        )
        // The address as it is now (`docs/LIVE_SETTINGS.md` L5).
        .identity_now({
            let http = settings.section(|c: &config::BackupConfig| c.http.bind_address.clone());
            move |i| i.http_address = Some(http.get().to_string())
        })
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([(
            "backup.work_dir",
            config.backup.work_dir.display().to_string(),
        )])
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon())
        .start(fcp_storage_redis::RedisConfig {
            url,
            ..Default::default()
        })
    });

    let ctx = Arc::new(runner::Ctx {
        settings: settings.section(|c: &config::BackupConfig| c.clone()),
        store: storage.clone() as Arc<dyn BackupStore>,
    });

    // Taken before /health answers: a supervisor that sees it healthy and
    // stops it at once must find the handler there, not the default action.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("SIGTERM")?;
    let mut interrupt = std::pin::pin!(tokio::signal::ctrl_c());

    // /health and /ready, and the admin's API, open while there is a token
    // (`[http] token`, read per request).
    let bind = config.http.bind_address.clone();
    let app = axum::Router::new()
        .route("/health", axum::routing::get(|| async { "ok" }))
        .route("/ready", axum::routing::get(|| async { "ok" }))
        .merge(api::router(api::ApiState {
            ctx: Arc::clone(&ctx),
            downloads: Default::default(),
            restore: Default::default(),
        }));
    if config.http.token.as_deref().is_none_or(str::is_empty) {
        info!("fcp-backup: no [http] token, so the admin cannot list or download snapshots");
    }
    // The address followed (`docs/LIVE_SETTINGS.md` L5); one that does not
    // parse is refused when saved.
    let address = {
        let first = bind.parse::<std::net::SocketAddr>().ok();
        settings.section(move |c: &config::BackupConfig| c.http.bind_address.parse().ok().or(first))
    };
    tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(&bind).await {
            Ok(l) => l,
            Err(e) => {
                error!(bind = %bind, error = %e, "fcp-backup could not bind its HTTP port");
                return;
            }
        };
        let Some(first) = *address.get() else {
            let _ = axum::serve(listener, app).await;
            return;
        };
        let (tx, rx) = tokio::sync::watch::channel(std::sync::Arc::new(first));
        let mut wanted = address;
        tokio::spawn(async move {
            while wanted.changed().await.is_ok() {
                if let Some(next) = *wanted.get() {
                    let _ = tx.send(std::sync::Arc::new(next));
                }
            }
        });
        fcp_settings::client::serve_following(
            "http",
            listener,
            fcp_settings::client::Settings::from_receiver(rx),
            fcp_settings::client::REBIND_GRACE,
            move |listener, stop| {
                let app = app.clone();
                async move {
                    if let Err(e) = axum::serve(listener, app)
                        .with_graceful_shutdown(stop)
                        .await
                    {
                        error!(error = %e, "The http listener failed");
                    }
                }
            },
        )
        .await;
    });
    interrupted_runs(&ctx, &Events::new(&ctx.config()), &config.service.node_id).await;
    {
        let config = ctx.config();
        let services = restore_system::Services::of(&config);
        restore_system::recover(&config, services.as_ref()).await;
    }
    let mut first = true;
    loop {
        // `[backup] poll_secs`, read each time round (live).
        let wait = if first {
            Duration::ZERO
        } else {
            Duration::from_secs(ctx.config().backup.poll_secs.max(1))
        };
        first = false;
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = &mut interrupt => break,
            _ = term.recv() => break,
        }
        // `[events]`, as it is now (live).
        let events = Events::new(&ctx.config());
        if let Err(e) = schedule(&ctx, &events).await {
            warn!(error = %e, "Backups: the schedule could not be read");
        }
        loop {
            let run = match ctx.store.claim_backup_run(&config.service.node_id).await {
                Ok(Some(run)) => run,
                Ok(None) => break,
                Err(e) => {
                    warn!(error = %e, "Backups: a run could not be claimed");
                    break;
                }
            };
            carry(&ctx, &events, run).await;
        }
    }
    if let Some(b) = beacon {
        b.shutdown().await;
    }
    info!("fcp-backup stopped");
    Ok(())
}

/// The command line's and environment's overrides (`FCP_BACKUP_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("storage.database_url", given(&cli.database_url))
        .set("events.auth_token", given(&cli.events_auth_token))
        .set("events.server_url", given(&cli.events_server_url))
        .set("http.token", given(&cli.api_token))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    pins
}

fn requested(dest: uuid::Uuid, kind: BackupRunKind, now: SystemTime) -> BackupRun {
    BackupRun {
        id: uuid::Uuid::new_v4(),
        destination_id: dest,
        kind,
        state: BackupRunState::Requested,
        trigger: "schedule".into(),
        requested_at: now,
        started_at: None,
        finished_at: None,
        snapshots: Vec::new(),
        bytes_added: 0,
        message: None,
        node: None,
    }
}

/// For each enabled destination: its scheduled backup when due, its weekly
/// check, and its overdue noticed once per lapse (B4). Once an hour, runs
/// older than a year are swept, each destination's last good run kept.
async fn schedule(ctx: &runner::Ctx, events: &Events) -> Result<()> {
    let now = SystemTime::now();
    static LAST_SWEEP: std::sync::Mutex<Option<SystemTime>> = std::sync::Mutex::new(None);
    let sweep_due = {
        let mut last = LAST_SWEEP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let due = last.is_none_or(|at| {
            now.duration_since(at).unwrap_or_default() >= Duration::from_secs(3600)
        });
        if due {
            *last = Some(now);
        }
        due
    };
    if sweep_due {
        match ctx
            .store
            .sweep_backup_runs(fcp_core::backup::RUNS_KEPT)
            .await
        {
            Ok(0) => {}
            Ok(n) => info!(runs = n, "Backups: runs older than a year swept"),
            Err(e) => warn!(error = %e, "Backups: old runs could not be swept"),
        }
    }
    for d in ctx.store.list_backup_destinations().await? {
        if !d.enabled {
            continue;
        }
        // Its cron expression when it has one, else its daily time.
        if d.schedule.daily_at.is_some() || d.schedule.cron.is_some() {
            let last = ctx.store.last_scheduled_run(&d.id).await?;
            if schedule_due(&d.schedule, last.map(|r| r.requested_at), now) == Some(true) {
                info!(destination = %d.name, "Backups: a scheduled run is due");
                ctx.store
                    .request_backup_run(&requested(d.id, BackupRunKind::Backup, now))
                    .await?;
            }
        }
        let runs = ctx.store.list_backup_runs(Some(&d.id), 500).await?;
        let last_success = runs
            .iter()
            .filter(|r| r.kind == BackupRunKind::Backup && r.state == BackupRunState::Succeeded)
            .filter_map(|r| r.finished_at)
            .max();
        // The weekly check, once there is something to check.
        let last_check = runs
            .iter()
            .filter(|r| r.kind == BackupRunKind::Check)
            .map(|r| r.requested_at)
            .max();
        let scheduled = d.schedule.daily_at.is_some() || d.schedule.cron.is_some();
        let check_due = scheduled
            && last_success.is_some()
            && last_check
                .map(|t| now.duration_since(t).unwrap_or_default() >= fcp_core::backup::CHECK_EVERY)
                .unwrap_or(true);
        if check_due {
            info!(destination = %d.name, "Backups: the weekly check is due");
            ctx.store
                .request_backup_run(&requested(d.id, BackupRunKind::Check, now))
                .await?;
        }
        if fcp_core::backup::overdue(&d, last_success, now) {
            let noticed = ctx.store.overdue_notice(&d.id).await?;
            if noticed != Some(last_success) {
                warn!(destination = %d.name, "Backups: a destination is overdue");
                ctx.store.note_overdue(&d.id, last_success).await?;
                events
                    .publish(fcp_events::PlatformEvent::System(
                        fcp_events::SystemEvent::BackupOverdue {
                            destination_id: format!("bkd-{}", d.id),
                            destination: d.name.clone(),
                            last_success_at: last_success.map(|t| {
                                chrono::DateTime::<chrono::Utc>::from(t)
                                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                            }),
                            timestamp: now,
                        },
                    ))
                    .await;
            }
        }
    }
    Ok(())
}

/// The runs this node had under way when it stopped (killed, or its
/// container stopped hard): none is still running, so each is said to have
/// failed rather than left running for ever (`docs/DEEP_TESTING_2.md` D5).
async fn interrupted_runs(ctx: &runner::Ctx, events: &Events, node: &str) {
    let runs = match ctx.store.list_backup_runs(None, 500).await {
        Ok(runs) => runs,
        Err(e) => {
            warn!(error = %e, "Backups: the runs under way before could not be read");
            return;
        }
    };
    for mut run in runs
        .into_iter()
        .filter(|r| r.state == BackupRunState::Running && r.node.as_deref() == Some(node))
    {
        let error = "interrupted: fcp-backup stopped while the run was under way".to_string();
        run.state = BackupRunState::Failed;
        run.finished_at = Some(SystemTime::now());
        run.message = Some(error.clone());
        warn!(run = %run.id, kind = run.kind.as_str(), "Backups: a run was cut short when the service stopped");
        if let Err(e) = ctx.store.finish_backup_run(&run).await {
            warn!(error = %e, "Backups: a run's outcome could not be kept");
            continue;
        }
        let destination = match ctx.store.get_backup_destination(&run.destination_id).await {
            Ok(Some(d)) => d.name,
            _ => String::new(),
        };
        events
            .publish(fcp_events::PlatformEvent::System(
                fcp_events::SystemEvent::BackupFailed {
                    destination_id: format!("bkd-{}", run.destination_id),
                    destination,
                    run_id: format!("bkr-{}", run.id),
                    kind: run.kind.as_str().into(),
                    error,
                    timestamp: SystemTime::now(),
                },
            ))
            .await;
    }
}

async fn carry(ctx: &runner::Ctx, events: &Events, mut run: BackupRun) {
    let started = std::time::Instant::now();
    let dest = match ctx.store.get_backup_destination(&run.destination_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return,
        Err(e) => {
            warn!(error = %e, "Backups: the destination could not be read");
            return;
        }
    };
    info!(destination = %dest.name, kind = run.kind.as_str(), trigger = %run.trigger, "Backups: a run starts");
    let outcome = runner::carry_out(ctx, &dest, &run).await;
    run.finished_at = Some(SystemTime::now());
    let event = match outcome {
        Ok(o) => {
            run.state = BackupRunState::Succeeded;
            run.snapshots = o.snapshots;
            run.bytes_added = o.bytes_added;
            run.message = Some(o.message);
            info!(destination = %dest.name, message = ?run.message, "Backups: the run succeeded");
            (run.kind == BackupRunKind::Backup).then(|| fcp_events::SystemEvent::BackupCompleted {
                destination_id: format!("bkd-{}", dest.id),
                destination: dest.name.clone(),
                run_id: format!("bkr-{}", run.id),
                snapshots: run.snapshots.clone(),
                bytes_added: run.bytes_added,
                duration_secs: started.elapsed().as_secs(),
                timestamp: SystemTime::now(),
            })
        }
        Err(e) => {
            run.state = BackupRunState::Failed;
            run.message = Some(format!("{e:#}"));
            warn!(destination = %dest.name, error = %format!("{e:#}"), "Backups: the run failed");
            Some(fcp_events::SystemEvent::BackupFailed {
                destination_id: format!("bkd-{}", dest.id),
                destination: dest.name.clone(),
                run_id: format!("bkr-{}", run.id),
                kind: run.kind.as_str().into(),
                error: format!("{e:#}"),
                timestamp: SystemTime::now(),
            })
        }
    };
    if let Err(e) = ctx.store.finish_backup_run(&run).await {
        warn!(error = %e, "Backups: a run's outcome could not be kept");
    }
    if let Some(event) = event {
        events
            .publish(fcp_events::PlatformEvent::System(event))
            .await;
    }
}

/// The events server, when there is one.
struct Events {
    url: Option<String>,
    token: Option<String>,
    node: String,
    client: reqwest::Client,
}

impl Events {
    fn new(config: &config::BackupConfig) -> Self {
        Self {
            // The events server's address; `/ingest` is added unless named.
            url: config.events.server_url.clone().map(|u| {
                let u = u.trim_end_matches('/');
                if u.ends_with("/ingest") {
                    u.to_string()
                } else {
                    format!("{u}/ingest")
                }
            }),
            token: config.events.auth_token.clone(),
            node: config.service.node_id.clone(),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
        }
    }

    async fn publish(&self, event: fcp_events::PlatformEvent) {
        let Some(url) = &self.url else { return };
        let mut req = self
            .client
            .post(url)
            .header("X-Node-ID", &self.node)
            .json(&event);
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if let Err(e) = req.send().await.and_then(|r| r.error_for_status()) {
            warn!(error = %e, "Backups: an event could not be sent");
        }
    }
}
