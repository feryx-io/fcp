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
    /// `[http] token`, the admin's bearer token, from the environment.
    #[arg(
        long = "api-token",
        env = "FCP_BACKUP_API_TOKEN",
        hide_env_values = true
    )]
    api_token: Option<String>,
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
    let mut config =
        fcp_core::config::check_stage(config::load_config(&cli.config), cli.check_config)?;
    if let Some(v) = cli.database_url {
        config.storage.database_url = v;
    }
    if let Some(v) = cli.events_auth_token {
        config.events.auth_token = Some(v);
    }
    if let Some(v) = cli.api_token {
        config.http.token = Some(v);
    }
    fcp_core::config::check_stage(config::validate(&config), cli.check_config)?;
    if cli.check_config {
        println!(
            "{}",
            fcp_core::config::masked_toml(&config).map_err(anyhow::Error::msg)?
        );
        return Ok(());
    }
    fcp_cluster::logging::init(&config.logging.level, &config.logging.format, true)?;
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
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([(
            "backup.work_dir",
            config.backup.work_dir.display().to_string(),
        )])
        .start(fcp_storage_redis::RedisConfig {
            url,
            ..Default::default()
        })
    });

    let ctx = Arc::new(runner::Ctx {
        config: config.clone(),
        store: storage.clone() as Arc<dyn BackupStore>,
    });

    // Taken before /health answers: a supervisor that sees it healthy and
    // stops it at once must find the handler there, not the default action.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("SIGTERM")?;
    let mut interrupt = std::pin::pin!(tokio::signal::ctrl_c());

    // /health and /ready, and the admin's API when there is a token.
    let bind = config.http.bind_address.clone();
    let mut app = axum::Router::new()
        .route("/health", axum::routing::get(|| async { "ok" }))
        .route("/ready", axum::routing::get(|| async { "ok" }));
    match config.http.token.clone().filter(|t| !t.is_empty()) {
        Some(token) => {
            app = app.merge(api::router(api::ApiState {
                ctx: Arc::clone(&ctx),
                token,
                downloads: Default::default(),
                restore: Default::default(),
            }));
        }
        None => {
            info!("fcp-backup: no [http] token, so the admin cannot list or download snapshots")
        }
    }
    tokio::spawn(async move {
        match tokio::net::TcpListener::bind(&bind).await {
            Ok(l) => {
                let _ = axum::serve(l, app).await;
            }
            Err(e) => error!(bind = %bind, error = %e, "fcp-backup could not bind its HTTP port"),
        }
    });
    let events = Events::new(&config);
    let mut tick = tokio::time::interval(Duration::from_secs(config.backup.poll_secs));
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = &mut interrupt => break,
            _ = term.recv() => break,
        }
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
/// check, and its overdue noticed once per lapse (B4).
async fn schedule(ctx: &runner::Ctx, events: &Events) -> Result<()> {
    let now = SystemTime::now();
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
