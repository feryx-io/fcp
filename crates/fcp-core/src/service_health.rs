//! What a running service says about itself (`docs/SERVICES.md` §2): its
//! state, the checks of what it depends on, and its load. The service
//! beacon in `fcp-cluster` writes it to Redis for the admin's Services
//! page; `/ready` answers from the same checks, so a load balancer and the
//! page agree.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// Where a service stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    /// Taking work, every check passing.
    Serving,
    /// Taking work, a check failing.
    Degraded,
    /// Finishing what it has, taking nothing new.
    Draining,
    /// Draining to restart, as the admin asked
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, C3b): it exits when it
    /// has drained, for its supervisor to start it again.
    Restarting,
    /// Shutting down on purpose: its last word, so the admin can tell a
    /// service stopped from one lost.
    Stopping,
}

/// The process's key-encryption key as the storage that loaded the key ring
/// last found it (`docs/KEY_MANAGEMENT.md` §3.2): answered from memory, so
/// a beacon's beat never waits on a key manager. Registered once by the
/// storage with [`set_kek_status`]; every service beacon reports it as its
/// `kek` check.
pub trait KekStatus: Send + Sync {
    /// `Err` naming the KEK and the key manager's words while its last
    /// check failed.
    fn kek_status(&self) -> Result<(), String>;
}

static KEK_STATUS: std::sync::RwLock<Option<std::sync::Arc<dyn KekStatus>>> =
    std::sync::RwLock::new(None);

/// Register the process's KEK status (the last registered wins).
pub fn set_kek_status(status: std::sync::Arc<dyn KekStatus>) {
    if let Ok(mut s) = KEK_STATUS.write() {
        *s = Some(status);
    }
}

/// The process's KEK status, when encryption at rest is on.
pub fn kek_status() -> Option<std::sync::Arc<dyn KekStatus>> {
    KEK_STATUS.read().ok().and_then(|s| s.clone())
}

/// A number a library keeps about the process (`docs/SNMP.md` §2.4): the
/// CDR spool's backlog, the replica's lag. The service beacon reads every
/// one into its load each beat, so a binary reports what its libraries
/// hold without code of its own, and the admin judges them by key.
pub type Gauge = std::sync::Arc<dyn Fn() -> Option<u64> + Send + Sync>;

static GAUGES: std::sync::Mutex<BTreeMap<String, Gauge>> = std::sync::Mutex::new(BTreeMap::new());

/// Report `gauge` as `name` in this process's load, in place of any
/// gauge of that name. A gauge that answers `None` is left out.
pub fn set_gauge(name: &str, gauge: Gauge) {
    if let Ok(mut g) = GAUGES.lock() {
        g.insert(name.to_string(), gauge);
    }
}

/// Stop reporting `name`.
pub fn remove_gauge(name: &str) {
    if let Ok(mut g) = GAUGES.lock() {
        g.remove(name);
    }
}

static LAST_RECORD: std::sync::Mutex<Option<ServiceRecord>> = std::sync::Mutex::new(None);

/// Keep the record this process's beacon last wrote, for what reads the
/// process's own state without Redis (its SNMP agent, `docs/SNMP.md` N5).
pub fn set_last_record(record: &ServiceRecord) {
    if let Ok(mut last) = LAST_RECORD.lock() {
        *last = Some(record.clone());
    }
}

/// The record this process's beacon last wrote; none before its first beat
/// or in a process with no beacon.
pub fn last_record() -> Option<ServiceRecord> {
    LAST_RECORD.lock().ok().and_then(|l| l.clone())
}

/// Every gauge's value now.
pub fn gauges() -> BTreeMap<String, u64> {
    let all: Vec<(String, Gauge)> = GAUGES
        .lock()
        .map(|g| g.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    all.into_iter()
        .filter_map(|(k, f)| f().map(|v| (k, v)))
        .collect()
}

/// One thing a service depends on, as it last found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CheckResult {
    /// `database`, `redis`, or the dependency's kind (`tts`, `events`, …).
    pub name: String,
    /// A failing required check makes `/ready` answer 503; any other
    /// failing check only makes the service degraded.
    pub required: bool,
    pub ok: bool,
    /// Why it failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the check came to its current answer (Unix seconds).
    pub since: u64,
}

/// One filesystem a service writes to, as it measured it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DiskUsage {
    /// Where it is mounted, when the node could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
    /// The filesystem's device number on its host, to group by.
    pub device: u64,
    pub total_bytes: u64,
    pub used_bytes: u64,
    /// What an unprivileged writer may still use.
    pub free_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_inodes: Option<u64>,
    /// The directories on it, as `key=path` (`recording_dir=/app/data/recordings`).
    #[serde(default)]
    pub dirs: Vec<String>,
}

impl DiskUsage {
    /// How full it is, 0–100 (of what a writer can use: used and free).
    pub fn used_percent(&self) -> u64 {
        let usable = self.used_bytes + self.free_bytes;
        if usable == 0 {
            return 0;
        }
        (self.used_bytes * 100).div_ceil(usable)
    }
}

/// How full a disk is against the levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DiskLevel {
    Ok,
    Warning,
    Critical,
}

/// When a disk is a warning and when critical (`docs/STORAGE_MONITORING.md`
/// §2): either its used share or its free bytes past the line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StorageLevels {
    pub warning_percent: u64,
    pub warning_free_bytes: u64,
    pub critical_percent: u64,
    pub critical_free_bytes: u64,
}

impl Default for StorageLevels {
    fn default() -> Self {
        Self {
            warning_percent: 80,
            warning_free_bytes: 10 * 1024 * 1024 * 1024,
            critical_percent: 90,
            critical_free_bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

impl StorageLevels {
    pub fn level(&self, disk: &DiskUsage) -> DiskLevel {
        let pct = disk.used_percent();
        if pct >= self.critical_percent || disk.free_bytes < self.critical_free_bytes {
            DiskLevel::Critical
        } else if pct >= self.warning_percent || disk.free_bytes < self.warning_free_bytes {
            DiskLevel::Warning
        } else {
            DiskLevel::Ok
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.warning_percent) || !(1..=100).contains(&self.critical_percent)
        {
            return Err("percentages are 1 to 100".into());
        }
        if self.critical_percent < self.warning_percent
            || self.critical_free_bytes > self.warning_free_bytes
        {
            return Err("critical is at or past warning".into());
        }
        Ok(())
    }
}

/// One table's share of the database (`docs/STORAGE_MONITORING.md` T2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TableSize {
    /// A partitioned table's partitions are summed under it.
    pub name: String,
    /// With its indexes and TOAST.
    pub bytes: u64,
    /// Postgres's estimate.
    pub rows: u64,
}

/// The database's size and largest tables at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatabaseSize {
    /// Unix seconds.
    pub at: u64,
    pub size_bytes: u64,
    pub tables: Vec<TableSize>,
}

/// What one running process says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ServiceRecord {
    /// `[service] node_id`, unique among the deployment's processes.
    pub id: String,
    /// What it is: `call_manager`, `sbc`, `voicemail`, `conference`, `ivr`,
    /// `media`, `presence`, `tts`, `webrtc_gateway`, `events`, `jobs`,
    /// `api_gateway`, `registrar`, `admin`, `link`.
    pub kind: String,
    /// The machine or container it runs on.
    pub host: String,
    pub version: String,
    /// Unix seconds.
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Whether it is also a cluster member (`[cluster] enabled`).
    #[serde(default)]
    pub member: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sip_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    pub state: ServiceState,
    #[serde(default)]
    pub checks: Vec<CheckResult>,
    /// Numbers the kind has: `calls`, `rooms`, `sessions`, `jobs_queued`, …
    #[serde(default)]
    pub load: BTreeMap<String, u64>,
    /// The filesystems under the directories it writes
    /// (`docs/STORAGE_MONITORING.md` T1), one per device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disks: Vec<DiskUsage>,
    /// The process itself (`docs/SNMP.md` §2.4): none from a beacon older
    /// than N4, or where `/proc` cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessUsage>,
    /// The certificates of the TLS identities it holds, as last loaded
    /// (`docs/SNMP.md` §2.4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub certificates: Vec<CertificateInfo>,
    /// When this record was written (Unix seconds).
    pub beat_at: u64,
    /// The settings it runs on, once it takes them from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C3a); none for a process
    /// still reading its file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsStatus>,
    /// Restarting as the admin asked (C3b): said from the request on, and
    /// still on its last word (`stopping`), so the admin can tell a restart
    /// from a stop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restarting: bool,
}

/// What a process uses (`docs/SNMP.md` §2.4), read from `/proc/self` and
/// its cgroup on each beat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProcessUsage {
    /// CPU used since the last beat, in percent of one CPU: 250 is two and
    /// a half CPUs busy.
    pub cpu_percent: u64,
    /// The CPUs it may use: the machine's, or fewer under a cgroup quota.
    pub cpus: u64,
    /// Resident memory, in bytes.
    pub rss_bytes: u64,
    /// The memory it may use: its cgroup's limit, else the machine's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit_bytes: Option<u64>,
    /// File descriptors open, and the most it may open.
    pub open_fds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fds: Option<u64>,
    pub threads: u64,
    /// Tokio's live tasks, and tasks waiting in its global queue.
    pub tasks: u64,
    pub queue_depth: u64,
}

impl ProcessUsage {
    /// CPU in percent of what it may use.
    pub fn cpu_share_percent(&self) -> u64 {
        self.cpu_percent / self.cpus.max(1)
    }

    /// Memory in percent of its limit, where there is one.
    pub fn memory_percent(&self) -> Option<u64> {
        self.memory_limit_bytes
            .filter(|l| *l > 0)
            .map(|l| self.rss_bytes.saturating_mul(100) / l)
    }

    /// File descriptors in percent of the limit, where there is one.
    pub fn fds_percent(&self) -> Option<u64> {
        self.max_fds
            .filter(|l| *l > 0)
            .map(|l| self.open_fds.saturating_mul(100) / l)
    }
}

/// A certificate a process presents or signs with (`docs/SNMP.md` §2.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CertificateInfo {
    /// What holds it: the TLS identity's name (`sip-tls`, `http`, `link`,
    /// …) or `stir-shaken`.
    pub name: String,
    /// The file it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its subject, as `CN=…, O=…`.
    pub subject: String,
    /// Its `notAfter`, Unix seconds.
    pub not_after: u64,
}

/// What the admin judges process resources and certificates against
/// (`docs/SNMP.md` §2.4): platform defaults, overridden per service kind.
/// A threshold of 0 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ProcessThresholds {
    /// CPU, in percent of the CPUs the process may use.
    #[serde(default = "default_cpu")]
    pub cpu_percent: u64,
    /// Resident memory, in percent of its limit.
    #[serde(default = "default_memory")]
    pub memory_percent: u64,
    /// Open file descriptors, in percent of their limit.
    #[serde(default = "default_fds")]
    pub fds_percent: u64,
    /// Threads.
    #[serde(default)]
    pub threads: u64,
    /// Tasks waiting in Tokio's global queue.
    #[serde(default = "default_queue")]
    pub queue_depth: u64,
    /// How far under a threshold a resource must fall to be normal again,
    /// in percent of the threshold.
    #[serde(default = "default_hysteresis")]
    pub hysteresis_percent: u64,
    /// How long a resource must stay over a threshold to be said, in
    /// seconds.
    #[serde(default = "default_for")]
    pub for_secs: u64,
}

fn default_cpu() -> u64 {
    90
}
fn default_memory() -> u64 {
    90
}
fn default_fds() -> u64 {
    80
}
fn default_queue() -> u64 {
    1_000
}
fn default_hysteresis() -> u64 {
    10
}
fn default_for() -> u64 {
    120
}

impl Default for ProcessThresholds {
    fn default() -> Self {
        Self {
            cpu_percent: default_cpu(),
            memory_percent: default_memory(),
            fds_percent: default_fds(),
            threads: 0,
            queue_depth: default_queue(),
            hysteresis_percent: default_hysteresis(),
            for_secs: default_for(),
        }
    }
}

/// A process resource the admin judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resource {
    Cpu,
    Memory,
    Fds,
    Threads,
    QueueDepth,
}

impl Resource {
    pub const ALL: [Resource; 5] = [
        Resource::Cpu,
        Resource::Memory,
        Resource::Fds,
        Resource::Threads,
        Resource::QueueDepth,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Resource::Cpu => "cpu",
            Resource::Memory => "memory",
            Resource::Fds => "fds",
            Resource::Threads => "threads",
            Resource::QueueDepth => "queue_depth",
        }
    }

    /// Its value now and its threshold; none when it is off or cannot be
    /// told.
    pub fn judge(self, usage: &ProcessUsage, t: &ProcessThresholds) -> Option<(u64, u64)> {
        let (value, threshold) = match self {
            Resource::Cpu => (Some(usage.cpu_share_percent()), t.cpu_percent),
            Resource::Memory => (usage.memory_percent(), t.memory_percent),
            Resource::Fds => (usage.fds_percent(), t.fds_percent),
            Resource::Threads => (Some(usage.threads), t.threads),
            Resource::QueueDepth => (Some(usage.queue_depth), t.queue_depth),
        };
        (threshold > 0).then_some(())?;
        value.map(|v| (v, threshold))
    }

    /// Normal again: under the threshold less its hysteresis.
    pub fn normal(value: u64, threshold: u64, hysteresis_percent: u64) -> bool {
        value.saturating_mul(100)
            < threshold.saturating_mul(100u64.saturating_sub(hysteresis_percent.min(100)))
    }
}

/// When a certificate is told of (`docs/SNMP.md` §2.4): a warning inside
/// `warning_days`, major inside `major_days`, critical once expired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct CertificateThresholds {
    #[serde(default = "default_cert_warning")]
    pub warning_days: u64,
    #[serde(default = "default_cert_major")]
    pub major_days: u64,
}

fn default_cert_warning() -> u64 {
    30
}
fn default_cert_major() -> u64 {
    7
}

impl Default for CertificateThresholds {
    fn default() -> Self {
        Self {
            warning_days: default_cert_warning(),
            major_days: default_cert_major(),
        }
    }
}

/// A number a beacon reports in its load, judged by key
/// (`docs/SNMP.md` §2.4): `jobs_queued`, `cdr_spool_oldest_secs`,
/// `event_lag`, `replica_lag_ms`, …
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct LoadThreshold {
    /// The load key.
    pub key: String,
    /// Only for this service kind; unset, every kind reporting the key. A
    /// kind's own rule for a key wins over one for every kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Said when the value is over this.
    pub above: u64,
    /// For this long, in seconds.
    #[serde(default = "default_load_for")]
    pub for_secs: u64,
    /// Normal again under `above` less this, in percent of `above`.
    #[serde(default = "default_hysteresis")]
    pub hysteresis_percent: u64,
}

fn default_load_for() -> u64 {
    60
}

impl LoadThreshold {
    fn rule(key: &str, kind: Option<&str>, above: u64, for_secs: u64) -> Self {
        Self {
            key: key.into(),
            kind: kind.map(String::from),
            above,
            for_secs,
            hysteresis_percent: default_hysteresis(),
        }
    }

    /// The rules a platform starts with.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::rule("jobs_queued", Some("jobs"), 10_000, 120),
            Self::rule("jobs_failed", Some("jobs"), 100, 0),
            Self::rule("cdr_stream_length", Some("jobs"), 50_000, 120),
            Self::rule("cdr_dead_letters", Some("jobs"), 0, 0),
            Self::rule("cdr_spool_oldest_secs", None, 300, 0),
            Self::rule("event_lag", Some("events"), 5_000, 60),
            Self::rule("snmp_event_lag", Some("events"), 5_000, 60),
            Self::rule("replica_lag_ms", None, 30_000, 60),
            Self::rule("replica_unreachable", None, 0, 60),
        ]
    }

    /// The rule for `key` on a service of `kind`, from `rules`.
    pub fn find<'a>(rules: &'a [Self], kind: &str, key: &str) -> Option<&'a Self> {
        rules
            .iter()
            .find(|r| r.key == key && r.kind.as_deref() == Some(kind))
            .or_else(|| rules.iter().find(|r| r.key == key && r.kind.is_none()))
    }
}

/// When the platform's registrations falling is said (`docs/SNMP.md`
/// §2.4): by more than `drop_percent` of the most seen within
/// `window_secs`, from at least `min_registrations`. 0 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct RegistrationThresholds {
    #[serde(default = "default_drop")]
    pub drop_percent: u64,
    #[serde(default = "default_drop_window")]
    pub window_secs: u64,
    #[serde(default = "default_min_registrations")]
    pub min_registrations: u64,
}

fn default_drop() -> u64 {
    30
}
fn default_drop_window() -> u64 {
    60
}
fn default_min_registrations() -> u64 {
    50
}

impl Default for RegistrationThresholds {
    fn default() -> Self {
        Self {
            drop_percent: default_drop(),
            window_secs: default_drop_window(),
            min_registrations: default_min_registrations(),
        }
    }
}

/// When a trunk's failing calls are said (`docs/SNMP.md` §2.4): more than
/// `failure_percent` of its calls that started within `window_secs` failed,
/// of at least `min_calls`. 0 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct TrunkThresholds {
    #[serde(default = "default_failure")]
    pub failure_percent: u64,
    #[serde(default = "default_trunk_window")]
    pub window_secs: u64,
    #[serde(default = "default_min_calls")]
    pub min_calls: u64,
}

fn default_failure() -> u64 {
    50
}
fn default_trunk_window() -> u64 {
    300
}
fn default_min_calls() -> u64 {
    20
}

impl Default for TrunkThresholds {
    fn default() -> Self {
        Self {
            failure_percent: default_failure(),
            window_secs: default_trunk_window(),
            min_calls: default_min_calls(),
        }
    }
}

/// One trunk's calls over a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkOutcome {
    pub trunk_id: String,
    pub trunk_name: String,
    #[serde(default)]
    pub tenant_id: Option<String>,
    pub calls: u64,
    pub failed: u64,
}

/// How near a certificate is to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CertificateLevel {
    Ok,
    Warning,
    Major,
    Expired,
}

impl CertificateLevel {
    pub fn name(self) -> &'static str {
        match self {
            CertificateLevel::Ok => "ok",
            CertificateLevel::Warning => "warning",
            CertificateLevel::Major => "major",
            CertificateLevel::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "warning" => CertificateLevel::Warning,
            "major" => CertificateLevel::Major,
            "expired" => CertificateLevel::Expired,
            _ => CertificateLevel::Ok,
        }
    }
}

impl CertificateThresholds {
    pub fn level(&self, not_after: u64, now: u64) -> CertificateLevel {
        if not_after <= now {
            return CertificateLevel::Expired;
        }
        let left = not_after - now;
        if left <= self.major_days * 86_400 {
            CertificateLevel::Major
        } else if left <= self.warning_days * 86_400 {
            CertificateLevel::Warning
        } else {
            CertificateLevel::Ok
        }
    }
}

/// What a node runs on of the settings store (`docs/CONFIGURATION_IN_DATABASE.md`
/// §2.4–§2.7): the version it applied, what waits for a restart, what its
/// file still sets, and where its settings came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SettingsStatus {
    /// The store's version it last applied; 0 before it has any.
    pub version: i64,
    /// `admin` (fetched), `last_known_good` (its cache, the admin not
    /// reached) or `bootstrap_only` (`FCP_SETTINGS=bootstrap-only`: its
    /// file and defaults alone).
    pub source: String,
    /// Restart-only keys whose stored value differs from the one it
    /// started with: taken at its next start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_restart: Vec<String>,
    /// Keys its file still sets after its file was imported: not applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drift: Vec<String>,
    /// Keys pinned by its environment or command line (or a file value
    /// naming `${NAME}`): they win over the store.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// Whether its file has been imported into the store.
    #[serde(default)]
    pub imported: bool,
    /// The last thing that went wrong fetching or applying, until it
    /// works again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SettingsStatus {
    /// Running on its last-known-good file: the admin was not reached.
    pub fn last_known_good(&self) -> bool {
        self.source == "last_known_good"
    }
}

/// The checks a service last ran and its load, shared between the beacon
/// that writes them and the `/ready` handler that answers from them.
#[derive(Debug, Clone, Default)]
pub struct ServiceHealth {
    inner: Arc<RwLock<HealthInner>>,
}

#[derive(Debug, Default)]
struct HealthInner {
    checks: Vec<CheckResult>,
    load: BTreeMap<String, u64>,
}

impl ServiceHealth {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a check's answer, keeping `since` while the answer is
    /// unchanged.
    pub fn record(&self, name: &str, required: bool, outcome: Result<(), String>, now: u64) {
        let Ok(mut inner) = self.inner.write() else {
            return;
        };
        let ok = outcome.is_ok();
        let error = outcome.err();
        match inner.checks.iter_mut().find(|c| c.name == name) {
            Some(c) => {
                if c.ok != ok {
                    c.since = now;
                }
                c.ok = ok;
                c.error = error;
                c.required = required;
            }
            None => inner.checks.push(CheckResult {
                name: name.to_string(),
                required,
                ok,
                error,
                since: now,
            }),
        }
    }

    pub fn set_load(&self, load: BTreeMap<String, u64>) {
        if let Ok(mut inner) = self.inner.write() {
            inner.load = load;
        }
    }

    pub fn checks(&self) -> Vec<CheckResult> {
        self.inner
            .read()
            .map(|i| i.checks.clone())
            .unwrap_or_default()
    }

    pub fn load(&self) -> BTreeMap<String, u64> {
        self.inner
            .read()
            .map(|i| i.load.clone())
            .unwrap_or_default()
    }

    /// Whether every required check passes. Before any check has run the
    /// service is taken as ready, as it was before checks existed.
    pub fn ready(&self) -> bool {
        self.checks().iter().all(|c| c.ok || !c.required)
    }

    /// Whether any check fails.
    pub fn degraded(&self) -> bool {
        self.checks().iter().any(|c| !c.ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_keeps_its_since_until_its_answer_changes() {
        let h = ServiceHealth::new();
        assert!(h.ready() && !h.degraded(), "nothing checked yet");
        h.record("tts", false, Ok(()), 10);
        h.record("tts", false, Ok(()), 15);
        assert_eq!(h.checks()[0].since, 10);
        h.record("tts", false, Err("refused".into()), 20);
        assert_eq!(h.checks()[0].since, 20);
        assert_eq!(h.checks()[0].error.as_deref(), Some("refused"));
        assert!(h.ready(), "a dependency the service can do without");
        assert!(h.degraded());
        h.record("database", true, Err("timed out".into()), 25);
        assert!(!h.ready());
        h.record("database", true, Ok(()), 30);
        h.record("tts", false, Ok(()), 30);
        assert!(h.ready() && !h.degraded());
        assert_eq!(h.checks()[0].error, None);
    }
}

#[cfg(test)]
mod disk_tests {
    use super::*;

    fn disk(used_gb: u64, free_gb: u64) -> DiskUsage {
        let g = 1024 * 1024 * 1024;
        DiskUsage {
            mount: Some("/".into()),
            device: 1,
            total_bytes: (used_gb + free_gb) * g,
            used_bytes: used_gb * g,
            free_bytes: free_gb * g,
            free_inodes: None,
            dirs: vec![],
        }
    }

    #[test]
    fn a_disk_is_a_warning_or_critical_by_share_or_free_bytes() {
        let levels = StorageLevels::default();
        assert_eq!(levels.level(&disk(50, 450)), DiskLevel::Ok);
        assert_eq!(levels.level(&disk(410, 90)), DiskLevel::Warning, "82 %");
        assert_eq!(levels.level(&disk(460, 40)), DiskLevel::Critical, "92 %");
        // A small disk: under 10 GB free is a warning, under 2 GB critical.
        assert_eq!(levels.level(&disk(10, 8)), DiskLevel::Warning);
        assert_eq!(levels.level(&disk(5, 1)), DiskLevel::Critical);
        assert!(levels.validate().is_ok());
        let backwards = StorageLevels {
            critical_percent: 70,
            ..StorageLevels::default()
        };
        assert!(backwards.validate().is_err());
    }
}
