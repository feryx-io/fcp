//! The CDR archive role (`docs/CDR_PIPELINE.md` §13, phase 5): each
//! tenant's closed days of records, gzipped JSON Lines, to a directory or an
//! S3-compatible bucket, confirmed there and announced as `cdr.archived`.
//! Enabled with `[cdr_archive] enabled = true`; any number of `fcp-jobs`
//! replicas may enable it, one writes at a time under the store's lock.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use fcp_cdr::archive::{ArchiveConfig, ArchiveTarget, Archiver, DirectoryTarget, S3Target};
use fcp_core::cdr_archive::CdrArchiveStatus;
use fcp_core::storage::CdrStore;
use fcp_events::EventPublisher;
use tokio::task::JoinHandle;
use tracing::info;

use crate::config::JobsConfig;
pub use crate::config::{CdrArchiveConfig, TargetKind};

/// Where a configuration says the objects go.
fn archive_target(config: &CdrArchiveConfig) -> Result<Arc<dyn ArchiveTarget>> {
    Ok(match config.target {
        TargetKind::Directory => {
            let Some(dir) = &config.directory else {
                bail!("[cdr_archive] target = \"directory\" needs a directory");
            };
            Arc::new(DirectoryTarget::new(dir))
        }
        TargetKind::S3 => {
            let Some(s3) = &config.s3 else {
                bail!("[cdr_archive] target = \"s3\" needs a [cdr_archive.s3] section");
            };
            Arc::new(S3Target::new(s3.clone()).context("[cdr_archive.s3]")?)
        }
    })
}

/// How long the archive's totals are reused: they sum a table that grows
/// by a row per tenant per day, and `/metrics` is scraped often.
const STATUS_TTL: Duration = Duration::from_secs(60);

/// The running role.
pub struct CdrArchiveRole {
    pub archiver: Arc<Archiver>,
    store: Arc<dyn CdrStore>,
    task: JoinHandle<()>,
    status: tokio::sync::Mutex<Option<(std::time::Instant, CdrArchiveStatus)>>,
}

impl CdrArchiveRole {
    pub async fn start(config: &JobsConfig) -> Result<Self> {
        let cfg = &config.cdr_archive;
        let target = archive_target(cfg)?;
        let pg = fcp_storage_postgres::PostgresStorage::new(fcp_storage_postgres::PostgresConfig {
            connection_string: cfg.database_url.clone(),
            max_connections: cfg.max_connections.max(2),
            connection_timeout: Duration::from_secs(30),
            encryption: None,
            read_replica_url: None,
            max_replica_lag: Duration::from_secs(5),
        })
        .await
        .context("Failed to connect the CDR archive to its database")?;
        let store: Arc<dyn CdrStore> = Arc::new(pg);

        let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: config.redis.url.clone(),
            key_prefix: cfg.key_prefix.clone(),
        })
        .await
        .context("Failed to connect the CDR archive to Redis")?;
        let region = cfg
            .region
            .clone()
            .or_else(|| std::env::var("FCP_REGION").ok());
        let events: Arc<dyn EventPublisher> = Arc::new(
            fcp_storage_redis::event_bus::RedisEventBus::new(redis, config.service.node_id.clone())
                .with_region(region),
        );

        let archive_config = ArchiveConfig {
            every: Duration::from_secs(cfg.every_secs.max(1)),
            grace: Duration::from_secs(cfg.grace_secs),
            prefix: cfg.prefix.clone(),
            object_lock: cfg.object_lock,
            work_dir: cfg
                .work_dir
                .clone()
                .unwrap_or_else(|| ArchiveConfig::default().work_dir),
            ..ArchiveConfig::default()
        };
        info!(
            target = %target.location(),
            prefix = %archive_config.prefix,
            every_secs = cfg.every_secs,
            grace_secs = cfg.grace_secs,
            "CDR archive started"
        );
        let archiver =
            Arc::new(Archiver::new(Arc::clone(&store), target, archive_config).with_events(events));
        let task = Arc::clone(&archiver).spawn();
        Ok(Self {
            archiver,
            store,
            task,
            status: tokio::sync::Mutex::new(None),
        })
    }

    /// Stop starting runs. A run under way is dropped at its next await; the
    /// store's bookkeeping leaves its tenant-day unconfirmed, and the next
    /// run on any host writes it again.
    pub fn stop(&self) {
        self.task.abort();
    }

    /// The store's view of the archive for `/metrics`, at most a minute old.
    async fn store_status(&self) -> anyhow::Result<CdrArchiveStatus> {
        let mut cached = self.status.lock().await;
        if let Some((at, status)) = cached.as_ref() {
            if at.elapsed() < STATUS_TTL {
                return Ok(status.clone());
            }
        }
        let status = self.store.cdr_archive_status().await?;
        *cached = Some((std::time::Instant::now(), status.clone()));
        Ok(status)
    }

    /// The role's part of `/status`, read fresh.
    pub async fn status(&self) -> serde_json::Value {
        let store = match self.store.cdr_archive_status().await {
            Ok(s) => serde_json::to_value(s).unwrap_or_default(),
            Err(e) => serde_json::json!({ "error": e.to_string() }),
        };
        serde_json::json!({
            "target": self.archiver.target().location(),
            "archive": store,
            "runs": self.archiver.stats().snapshot(),
        })
    }

    pub async fn metrics(&self, node_id: &str) -> String {
        let labels = format!("node=\"{}\"", node_id.replace('"', ""));
        let mut out = self.archiver.stats().snapshot().prometheus(&labels);
        if let Ok(status) = self.store_status().await {
            for (name, help, value) in [
                (
                    "cdr_archive_pending_days",
                    "Tenant-days written and not confirmed, or given late records.",
                    status.pending_days,
                ),
                (
                    "cdr_archive_next_day_timestamp_seconds",
                    "Start of the first day the archive walk has not reached.",
                    status
                        .next_day
                        .map(|d| {
                            fcp_core::cdr_archive::day_start(d)
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0)
                        })
                        .unwrap_or(0),
                ),
            ] {
                fcp_cdr::stats::family(&mut out, name, "gauge", help);
                out.push_str(&format!("{name}{{{labels}}} {value}\n"));
            }
        }
        out
    }
}
