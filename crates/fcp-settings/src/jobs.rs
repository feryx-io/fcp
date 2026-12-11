//! Configuration loading and management for fcp-jobs.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tracing::info;

/// Jobs service configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobsConfig {
    /// Service configuration
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceConfig,

    /// Redis configuration
    #[setting(section)]
    #[serde(default)]
    pub redis: RedisConfig,

    /// Worker configuration
    #[setting(section)]
    #[serde(default)]
    pub workers: WorkerConfig,

    /// Job retry configuration
    #[setting(section)]
    #[serde(default)]
    pub retry: RetryConfig,

    /// Health check configuration
    #[setting(section)]
    #[serde(default)]
    pub health: HealthConfig,

    /// Logging configuration
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingConfig,

    /// The CDR processor role (`docs/CDR_PIPELINE.md`)
    #[setting(section)]
    #[serde(default)]
    pub cdr: CdrConfig,

    /// The CDR archive role (`docs/CDR_PIPELINE.md` §13, phase 5)
    #[setting(section)]
    #[serde(default)]
    pub cdr_archive: CdrArchiveConfig,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

/// Service configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// Service type (always "jobs")
    #[setting(unused = "the binary is always jobs")]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page.
    #[setting(bootstrap, default = "jobs-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,
}

fn default_service_type() -> String {
    "jobs".to_string()
}

fn default_node_id() -> String {
    format!("jobs-{}", uuid::Uuid::new_v4())
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
        }
    }
}

/// Redis configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RedisConfig {
    /// The Redis the job queue, beacon and logs use.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "default_redis_url")]
    pub url: String,

    /// Connections kept to Redis.
    #[setting(unused = "the queue opens one connection")]
    #[serde(default = "default_pool_size")]
    pub pool_size: usize,

    /// How long connecting to Redis may take, in seconds.
    #[setting(unused = "the queue opens one connection, with the client's own timeout")]
    #[schemars(with = "u64")]
    #[serde(default = "default_connection_timeout_secs", with = "serde_duration")]
    pub connection_timeout: Duration,

    /// Prefix of the job queue's Redis keys; every jobs node of a deployment uses the same.
    #[setting(platform, restart = "the queue's keys are named at startup", because = not_yet_live)]
    #[serde(default = "default_queue_prefix")]
    pub queue_prefix: String,
}

fn default_redis_url() -> String {
    "redis://127.0.0.1:6379".to_string()
}

fn default_pool_size() -> usize {
    20
}

fn default_connection_timeout_secs() -> Duration {
    Duration::from_secs(5)
}

fn default_queue_prefix() -> String {
    "fcp:jobs".to_string()
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            url: default_redis_url(),
            pool_size: default_pool_size(),
            connection_timeout: default_connection_timeout_secs(),
            queue_prefix: default_queue_prefix(),
        }
    }
}

/// Worker configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Jobs run at once.
    #[setting(
        node,
        restart = "the workers are started at startup", because = not_yet_live,
        default = "the number of CPUs"
    )]
    #[serde(default = "default_worker_count")]
    pub count: usize,

    /// How long a worker waits before looking again at an empty queue, in seconds.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_poll_interval_secs", with = "serde_duration")]
    pub poll_interval: Duration,

    /// How long one job may run, in seconds.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_job_timeout_secs", with = "serde_duration")]
    pub job_timeout: Duration,

    /// How long running jobs are given to finish at shutdown, in seconds.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_shutdown_timeout_secs", with = "serde_duration")]
    pub shutdown_timeout: Duration,
}

fn default_worker_count() -> usize {
    num_cpus::get()
}

fn default_poll_interval_secs() -> Duration {
    Duration::from_secs(5)
}

fn default_job_timeout_secs() -> Duration {
    Duration::from_secs(300) // 5 minutes
}

fn default_shutdown_timeout_secs() -> Duration {
    Duration::from_secs(30)
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            count: default_worker_count(),
            poll_interval: default_poll_interval_secs(),
            job_timeout: default_job_timeout_secs(),
            shutdown_timeout: default_shutdown_timeout_secs(),
        }
    }
}

/// Retry configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetryConfig {
    /// Retries before a job is given up as failed.
    #[setting(service, live)]
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,

    /// The first retry's delay, in seconds.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_initial_delay_secs", with = "serde_duration")]
    pub initial_delay: Duration,

    /// The longest delay between retries, in seconds.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_max_delay_secs", with = "serde_duration")]
    pub max_delay: Duration,

    /// What each retry's delay is multiplied by, up to `max_delay`.
    #[setting(service, live)]
    #[serde(default = "default_backoff_multiplier")]
    pub backoff_multiplier: f64,
}

fn default_max_retries() -> u32 {
    5
}

fn default_initial_delay_secs() -> Duration {
    Duration::from_secs(10)
}

fn default_max_delay_secs() -> Duration {
    Duration::from_secs(3600) // 1 hour
}

fn default_backoff_multiplier() -> f64 {
    2.0
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: default_max_retries(),
            initial_delay: default_initial_delay_secs(),
            max_delay: default_max_delay_secs(),
            backoff_multiplier: default_backoff_multiplier(),
        }
    }
}

/// Health check configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HealthConfig {
    /// Serve `/health` and `/ready`.
    #[setting(node, restart = "the listener is started at startup", because = not_yet_live)]
    #[serde(default = "default_health_enabled")]
    pub enabled: bool,

    /// Bind address for `/health` and `/ready`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_health_bind")]
    pub bind_address: SocketAddr,
}

fn default_health_enabled() -> bool {
    true
}

fn default_health_bind() -> SocketAddr {
    "0.0.0.0:8082".parse().unwrap()
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            enabled: default_health_enabled(),
            bind_address: default_health_bind(),
        }
    }
}

/// Logging configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingConfig {
    /// Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter.
    #[setting(bootstrap)]
    #[serde(default = "default_log_level")]
    pub level: String,

    /// Log format: `json`, `pretty` or `compact`.
    #[setting(bootstrap)]
    #[serde(default = "default_log_format")]
    pub format: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_format() -> String {
    "json".to_string()
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

/// Helper module for serializing/deserializing Duration as seconds
mod serde_duration {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(duration.as_secs())
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let secs = u64::deserialize(deserializer)?;
        Ok(Duration::from_secs(secs))
    }
}

/// Load configuration from file or use defaults.
///
/// Configuration priority:
/// 1. File specified via --config or FCP_JOBS_CONFIG
/// 2. ./fcp-jobs.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<JobsConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-jobs.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            JobsConfig::default()
        }
    };

    info!(
        redis_url = %config.redis.url,
        worker_count = config.workers.count,
        max_retries = config.retry.max_retries,
        "Configuration loaded successfully"
    );

    Ok(config)
}

/// Load configuration from a specific file.
fn load_config_from_file(path: &Path) -> Result<JobsConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: JobsConfig = crate::parse_file("jobs", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = JobsConfig::default();
        assert_eq!(config.service.service_type, "jobs");
        assert_eq!(config.redis.url, "redis://127.0.0.1:6379");
        assert_eq!(config.workers.count, num_cpus::get());
        assert_eq!(config.retry.max_retries, 5);
    }

    #[test]
    fn test_load_default_config() {
        // Should not fail when no config file exists
        let result = load_config(None);
        assert!(result.is_ok());
    }
}

/// The `[cdr]` section.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
pub struct CdrConfig {
    /// Run the processor in this `fcp-jobs`.
    #[setting(service, restart = "the processor is started at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// The system of record the records are stored in.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "cdr_default_database_url")]
    pub database_url: String,

    /// Database connections the processor may hold.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "cdr_default_max_connections")]
    pub max_connections: u32,

    /// The nodes' Redis key prefix; the stream is `<prefix>cdrs`.
    #[setting(platform, restart = "the stream is opened at startup", because = store)]
    #[serde(default = "cdr_default_key_prefix")]
    pub key_prefix: String,

    /// Records per batch, and how long a read waits for the first.
    #[setting(service, live)]
    #[serde(default = "cdr_default_batch")]
    pub batch: usize,
    /// How long a read waits for the first record of a batch, in milliseconds.
    #[setting(service, live)]
    #[serde(default = "cdr_default_batch_wait_ms")]
    pub batch_wait_ms: u64,

    /// An entry a consumer has held this long without acknowledging is
    /// taken over: that consumer is gone.
    #[setting(service, live)]
    #[serde(default = "cdr_default_claim_idle_secs")]
    pub claim_idle_secs: u64,

    /// Acknowledged entries are kept this long for replay before the
    /// stream is trimmed.
    #[setting(service, live)]
    #[serde(default = "cdr_default_retain_hours")]
    pub retain_hours: u64,

    /// How long a tenant's rate plan and numbers are cached.
    #[setting(service, live)]
    #[serde(default = "cdr_default_cache_secs")]
    pub cache_secs: u64,

    /// Region stamped on the events this processor publishes; falls back
    /// to `FCP_REGION`.
    #[setting(node, live)]
    #[serde(default)]
    pub region: Option<String>,
}

fn cdr_default_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}
fn cdr_default_max_connections() -> u32 {
    10
}
fn cdr_default_key_prefix() -> String {
    "fcp:".to_string()
}
fn cdr_default_batch() -> usize {
    500
}
fn cdr_default_batch_wait_ms() -> u64 {
    200
}
fn cdr_default_claim_idle_secs() -> u64 {
    60
}
fn cdr_default_retain_hours() -> u64 {
    24
}
fn cdr_default_cache_secs() -> u64 {
    60
}

impl Default for CdrConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            database_url: cdr_default_database_url(),
            max_connections: cdr_default_max_connections(),
            key_prefix: cdr_default_key_prefix(),
            batch: cdr_default_batch(),
            batch_wait_ms: cdr_default_batch_wait_ms(),
            claim_idle_secs: cdr_default_claim_idle_secs(),
            retain_hours: cdr_default_retain_hours(),
            cache_secs: cdr_default_cache_secs(),
            region: None,
        }
    }
}

/// Where the objects go.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// `[cdr_archive.s3]`.
    #[default]
    S3,
    /// `[cdr_archive] directory`.
    Directory,
}

/// The `[cdr_archive]` section.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
pub struct CdrArchiveConfig {
    /// Run the CDR archive in this `fcp-jobs`.
    #[setting(service, restart = "the archive is started at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// The system of record the archive is written from; it must be the
    /// primary, not a replica.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "archive_default_database_url")]
    pub database_url: String,

    /// Database connections the archive may hold.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "archive_default_max_connections")]
    pub max_connections: u32,

    /// How often a run starts.
    #[setting(service, live)]
    #[serde(default = "archive_default_every_secs")]
    pub every_secs: u64,

    /// How long after a UTC day ends it is written. Records reaching the
    /// store later cost a second write of the day.
    #[setting(service, live)]
    #[serde(default = "archive_default_grace_secs")]
    pub grace_secs: u64,

    /// Prepended to every object key.
    #[setting(platform, live)]
    #[serde(default)]
    pub prefix: String,

    /// Where objects are built before they are sent; the system's temporary
    /// directory when unset. Needs room for a tenant's largest day,
    /// compressed.
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub work_dir: Option<std::path::PathBuf>,

    /// Where the archive is: a bucket (`s3`) or a directory (`directory`).
    #[setting(platform, live)]
    #[serde(default)]
    pub target: TargetKind,

    /// The archive directory when `target = "directory"`.
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub directory: Option<std::path::PathBuf>,

    /// The bucket when `target = "s3"`.
    #[setting(section)]
    #[serde(default)]
    pub s3: Option<fcp_cdr::archive::S3Config>,

    /// Lock the objects of days a legal hold covers (S3 Object Lock's legal
    /// hold; the bucket must have Object Lock enabled), and unlock them when
    /// no hold does.
    #[setting(platform, live)]
    #[serde(default)]
    pub object_lock: bool,

    /// The Redis key prefix `cdr.archived` is published under.
    #[setting(platform, restart = "the publisher is made at startup", because = store)]
    #[serde(default = "archive_default_key_prefix")]
    pub key_prefix: String,

    /// Region stamped on the events; falls back to `FCP_REGION`.
    #[setting(node, live)]
    #[serde(default)]
    pub region: Option<String>,
}

fn archive_default_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}
fn archive_default_max_connections() -> u32 {
    4
}
fn archive_default_every_secs() -> u64 {
    3600
}
fn archive_default_grace_secs() -> u64 {
    2 * 3600
}
fn archive_default_key_prefix() -> String {
    "fcp:".to_string()
}

impl Default for CdrArchiveConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            database_url: archive_default_database_url(),
            max_connections: archive_default_max_connections(),
            every_secs: archive_default_every_secs(),
            grace_secs: archive_default_grace_secs(),
            prefix: String::new(),
            work_dir: None,
            target: TargetKind::default(),
            directory: None,
            s3: None,
            object_lock: false,
            key_prefix: archive_default_key_prefix(),
            region: None,
        }
    }
}
