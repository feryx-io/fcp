//! A node's settings, delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C3a).
//!
//! At start the node imports its own file through the admin, once per node
//! (§2.7), and fetches what the store resolves to for it. It makes its
//! configuration from that, its file and its pins ([`crate::delivery`]),
//! keeps it as its last-known-good file, and starts. Afterwards its service
//! beacon tells it the store's version on Redis every tick
//! ([`fcp_cluster::SettingsBeacon`]); when the version moves it fetches again,
//! applies the `live` keys at once through its [`Settings`] handles and
//! holds the `restart` keys as pending. Without a Redis it asks the admin
//! once a minute.
//!
//! When the admin cannot be reached at start the node starts on its
//! last-known-good file, says so in its log and on its beacon, and fetches
//! when the admin is back. A node with neither refuses to start, naming what
//! it could not reach. `FCP_SETTINGS=bootstrap-only` starts it on its file
//! and defaults alone. Without `[settings] admin_url` the node runs on its
//! file alone, as before C3.

use crate::delivery::{
    self, compose, hold_restart, Delivery, ImportAnswer, ImportRequest, Keys, NodeFile,
    NodeSettingsSection, Pins,
};
use anyhow::{anyhow, Context};
use fcp_core::service_health::SettingsStatus;
use fcp_core::snmp::{DeliveredDestinations, SnmpDestination};
use fcp_snmp::NodeTraps;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tracing::{debug, error, info, warn};

/// How long one request to the admin may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a node asks the admin when nothing told it to: the safety
/// net under the beacon's version, and all there is without a Redis.
const POLL: Duration = Duration::from_secs(60);
/// How often while the admin is not answering.
const RETRY: Duration = Duration::from_secs(5);
/// How often a node asks for its SNMP destinations (`docs/SNMP.md` N3):
/// they change rarely, and say nothing through the settings version.
const SNMP_POLL: Duration = Duration::from_secs(30);
/// How long a stopping process waits for its `fcpNodeStopping`.
const SNMP_STOPPING: Duration = Duration::from_secs(2);
/// The name the settings admin goes by as a dependency.
const ADMIN_DEPENDENCY: &str = "settings admin";

/// What a node needs to take its settings.
#[derive(Debug, Clone)]
pub struct Options {
    /// Its kind in the catalog (`registrar`).
    pub kind: &'static str,
    /// Its id (`[service] node_id`).
    pub node: String,
    /// Its `[settings]`.
    pub section: NodeSettingsSection,
    /// Its configuration file, for the cache's default place.
    pub config_path: Option<PathBuf>,
    pub file: NodeFile,
    pub pins: Pins,
}

/// How the node takes its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// From the admin.
    Delivered,
    /// From its file alone: no `[settings] admin_url`.
    FileOnly,
    /// `FCP_SETTINGS=bootstrap-only`.
    BootstrapOnly,
}

/// The mode the environment and `[settings]` ask for.
pub fn mode(section: &NodeSettingsSection) -> Mode {
    match std::env::var(delivery::MODE_ENV).ok().as_deref() {
        Some("bootstrap-only") => Mode::BootstrapOnly,
        _ if section
            .admin_url
            .as_deref()
            .is_none_or(|u| u.trim().is_empty()) =>
        {
            Mode::FileOnly
        }
        _ => Mode::Delivered,
    }
}

/// Where the last-known-good file is.
pub fn cache_path(options: &Options) -> PathBuf {
    if let Some(p) = options
        .section
        .cache_file
        .as_deref()
        .filter(|p| !p.is_empty())
    {
        return PathBuf::from(p);
    }
    let name = format!("{}.settings.json", options.node);
    match options.config_path.as_deref().and_then(Path::parent) {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(name),
        _ => PathBuf::from(name),
    }
}

/// The last-known-good file, if there is one that reads.
pub fn read_cache(path: &Path) -> Option<Delivery> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(d) => Some(d),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "Settings: the last-known-good file does not read; ignored");
            None
        }
    }
}

fn write_cache(path: &Path, delivery: &Delivery) -> anyhow::Result<()> {
    write_json(path, delivery)
}

/// Written whole beside itself and renamed, readable by the process alone:
/// it holds secrets.
fn write_json<V: Serialize>(path: &Path, value: &V) -> anyhow::Result<()> {
    use std::io::Write;
    // Its directory may be a volume not yet written by anything else.
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("{}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options
            .open(&tmp)
            .with_context(|| format!("{}", tmp.display()))?;
        f.write_all(serde_json::to_string_pretty(value)?.as_bytes())?;
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("{}", path.display()))?;
    Ok(())
}

/// The current value of one part of a node's settings, kept current: a
/// component reads [`Settings::get`] per call, or waits on
/// [`Settings::changed`] to rebuild what it holds.
#[derive(Clone)]
pub struct Settings<S> {
    rx: watch::Receiver<Arc<S>>,
    /// For a fixed value: its sender, kept so `changed` waits rather than
    /// ending.
    _fixed: Option<Arc<watch::Sender<Arc<S>>>>,
}

impl<S> Settings<S> {
    /// A value that follows `rx`: one a caller derives itself, or a test's.
    pub fn from_receiver(rx: watch::Receiver<Arc<S>>) -> Self {
        Self { rx, _fixed: None }
    }

    /// A value that never changes (a test, or a node on its file alone).
    pub fn fixed(value: S) -> Self {
        let (tx, rx) = watch::channel(Arc::new(value));
        Self {
            rx,
            _fixed: Some(Arc::new(tx)),
        }
    }

    pub fn get(&self) -> Arc<S> {
        self.rx.borrow().clone()
    }

    /// Wait for the next change; `Err` once the client is gone.
    pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        self.rx.changed().await
    }
}

/// A task started from one part of the settings, started again (the old
/// one stopped) whenever that part changes: an event forwarder whose
/// address or token is live (`docs/CONFIGURATION_IN_DATABASE.md` C5, C7).
/// `start` returns `None` for "nothing to run with these values".
pub fn respawn<S, F>(mut section: Settings<S>, start: F)
where
    S: Send + Sync + 'static,
    F: Fn(&S) -> Option<tokio::task::JoinHandle<()>> + Send + 'static,
{
    tokio::spawn(async move {
        let mut running = start(&section.get());
        while section.changed().await.is_ok() {
            if let Some(task) = running.take() {
                task.abort();
            }
            running = start(&section.get());
        }
    });
}

/// Give `writer` each change of `[cdr]` (`docs/LIVE_SETTINGS.md` L2): the
/// spool's settings in place, or a new spool with the old one shipped until
/// empty. A change it cannot take leaves the spool as it was and fails the
/// beacon's `rebuild` check until one is taken.
pub fn follow_cdr(mut section: Settings<fcp_cdr::NodeConfig>, writer: fcp_cdr::CdrWriter) {
    tokio::spawn(async move {
        while section.changed().await.is_ok() {
            let now = section.get();
            let outcome = fcp_cdr::reconfigure(&writer, &now).map_err(|e| e.to_string());
            match &outcome {
                Ok(()) => info!("[cdr] changed; taken"),
                Err(e) => warn!(error = %e, "[cdr] not applied; the spool before stays"),
            }
            fcp_core::live::report_rebuild("cdr", outcome.err());
        }
    });
}

/// Set the per-source SIP limit and follow it (`docs/LIVE_SETTINGS.md`
/// L5): the next message from each source is judged by the limit as it is
/// now. A limit it cannot take keeps the one in force and fails the
/// beacon's `rebuild` check until one is taken.
pub fn follow_sip_limit(mut limit: Settings<u32>) -> anyhow::Result<()> {
    fcp_sip::ingress::set_limit(*limit.get())?;
    tokio::spawn(async move {
        while limit.changed().await.is_ok() {
            let outcome = fcp_sip::ingress::set_limit(*limit.get()).map_err(|e| e.to_string());
            if let Err(e) = &outcome {
                warn!(error = %e, "the per-source SIP limit not applied; the one before stays");
            }
            fcp_core::live::report_rebuild("sip_limit", outcome.err());
        }
    });
    Ok(())
}

/// Follow an RTP port range (`docs/LIVE_SETTINGS.md` L5): `apply` is
/// given each new `(start, end)`, for the calls and sessions made from
/// then on; those up keep their ports. A range it refuses keeps the one in
/// use and fails the beacon's `rebuild` check until one is taken.
pub fn follow_rtp_range<F, Fut>(mut range: Settings<(u16, u16)>, apply: F)
where
    F: Fn(u16, u16) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send,
{
    tokio::spawn(async move {
        while range.changed().await.is_ok() {
            let (start, end) = *range.get();
            let outcome = apply(start, end).await;
            match &outcome {
                Ok(()) => info!(
                    start,
                    end, "the RTP port range changed; new calls take ports from it"
                ),
                Err(e) => {
                    warn!(start, end, error = %e, "the RTP port range not applied; the one before stays")
                }
            }
            fcp_core::live::report_rebuild("rtp_ports", outcome.err());
        }
    });
}

/// Give each pool the range `start..end` ([`follow_rtp_range`]'s usual
/// `apply`): any range the node would start on, which is one with an end
/// above its start.
pub async fn set_pool_range(
    pools: &[Arc<forge_rtp::PortPool>],
    start: u16,
    end: u16,
) -> Result<(), String> {
    if end <= start {
        return Err(format!(
            "rtp_port_end ({end}) must be above rtp_port_start ({start})"
        ));
    }
    let config = forge_rtp::PortPoolConfig {
        min_port: start,
        max_port: end,
    };
    for pool in pools {
        pool.set_range(config.clone()).await;
    }
    Ok(())
}

struct State {
    /// The configuration the process runs on, as JSON: restart keys as it
    /// started.
    applied: Value,
    status: SettingsStatus,
    /// The version the beacon last saw on Redis.
    seen: Option<i64>,
    /// The admin was not reached last time.
    degraded: bool,
    /// Content the file sets whose move to its table is not recorded yet
    /// (an upgrade, or a move the admin refused): asked for again.
    moves_pending: bool,
    /// The content keys whose move the admin has recorded for this node.
    moved: Vec<String>,
}

struct Inner<T> {
    mode: Mode,
    keys: Keys,
    options: Options,
    cache: PathBuf,
    source: Arc<dyn Source>,
    /// The configuration the process started on.
    started: Value,
    state: Mutex<State>,
    tx: watch::Sender<Arc<T>>,
    wake: Notify,
    validate: fn(&T) -> anyhow::Result<()>,
    /// The process's own SNMP traps, when its settings are delivered.
    snmp: Option<Arc<Snmp>>,
}

/// A node's own traps and the destinations they go to (`docs/SNMP.md`
/// §2.2, N3).
struct Snmp {
    traps: Arc<NodeTraps>,
    tx: watch::Sender<Arc<Vec<SnmpDestination>>>,
    /// The version of the destinations held.
    version: Mutex<Option<String>>,
    /// Their last-known-good file, beside the settings'.
    path: PathBuf,
    /// Ask now rather than at the next poll.
    wake: Notify,
    /// `[snmp_agent]` as last applied: the agent's task follows it.
    agent: watch::Sender<crate::snmp_agent::SnmpAgentSection>,
    /// What the agent serves, when the process gives more than its own
    /// row (the admin, the whole cluster).
    mib: Mutex<Option<fcp_snmp::MibSource>>,
    /// Bumped when `mib` changes, so the agent takes it.
    mib_changed: Arc<Notify>,
}

/// `[snmp_agent]` in a composed configuration; its defaults (off) where it
/// is not.
fn agent_section(config: &Value) -> crate::snmp_agent::SnmpAgentSection {
    delivery::get_at(config, "snmp_agent")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// A delivery taken: what it composed to, and the delivery itself.
struct TakenComposed {
    composed: delivery::Composed,
    delivered: Option<Delivery>,
}

/// What a process whose stored settings are refused is told: the ways
/// out (`docs/CONFIGURATION_IN_DATABASE.md` §2.8).
pub const RECOVERY: &str = "settings: the configuration is refused — fix the key at System › \
     Configuration, remove it while this process is down (fcp-admin --reset-setting <key> \
     [--service <kind>] [--node <id>]), or start with FCP_SETTINGS=bootstrap-only";

/// A node's settings: the configuration it started on, kept current.
pub struct SettingsClient<T> {
    inner: Arc<Inner<T>>,
}

impl<T> Clone for SettingsClient<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

/// Why a node could not reach the admin, or what it said.
#[derive(Debug)]
pub enum FetchError {
    /// Not reached, or not answering as it should: tried again.
    Unreachable(String),
    /// Reached, and refused.
    Refused(String),
}

/// Where a node's settings come from: the admin over HTTP ([`HttpSource`])
/// for every node but the admin, and the store itself for the admin
/// (`docs/CONFIGURATION_IN_DATABASE.md` C8).
#[async_trait::async_trait]
pub trait Source: Send + Sync {
    /// Import the node's own file, once per node.
    async fn import(&self, request: ImportRequest) -> Result<ImportAnswer, FetchError>;
    /// The node's settings, or `None` when `since` is still the store's
    /// version.
    async fn fetch(
        &self,
        node: &str,
        kind: &str,
        since: Option<i64>,
    ) -> Result<Option<Delivery>, FetchError>;
    /// What a node with neither this source nor a last-known-good file is
    /// told.
    fn unreachable_hint(&self) -> String;
    /// The SNMP destinations a node sends its own traps to, or `None` when
    /// `since` is still their version (`docs/SNMP.md` §2.9, N3).
    async fn snmp_destinations(
        &self,
        node: &str,
        since: Option<&str>,
    ) -> Result<Option<DeliveredDestinations>, FetchError> {
        let _ = (node, since);
        Err(FetchError::Refused(
            "this source delivers no SNMP destinations".into(),
        ))
    }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(e) | Self::Refused(e) => f.write_str(e),
        }
    }
}

impl<T> SettingsClient<T>
where
    T: DeserializeOwned + Send + Sync + 'static,
{
    /// Take the node's settings (see the module's notes). `validate` is the
    /// binary's startup check: a configuration it refuses is not started
    /// on, nor applied later.
    pub async fn start(
        options: Options,
        validate: fn(&T) -> anyhow::Result<()>,
    ) -> anyhow::Result<Self> {
        let mode = mode(&options.section);
        let source = Arc::new(HttpSource::new(&options.section)?);
        Self::start_from(options, validate, mode, source).await
    }

    /// [`SettingsClient::start`] from another source, in `mode`: the admin
    /// takes its own settings from its store this way.
    pub async fn start_from(
        options: Options,
        validate: fn(&T) -> anyhow::Result<()>,
        mode: Mode,
        source: Arc<dyn Source>,
    ) -> anyhow::Result<Self> {
        let keys = Keys::for_kind(options.kind).map_err(|e| anyhow!("settings: {e}"))?;
        let cache = cache_path(&options);
        let mut status = SettingsStatus::default();
        let (delivered, from_cache) = match mode {
            Mode::FileOnly => {
                info!("Settings: no [settings] admin_url; running on the file alone");
                (None, false)
            }
            Mode::BootstrapOnly => {
                warn!(
                    "Settings: FCP_SETTINGS=bootstrap-only — running on the file and defaults \
                     alone, the store ignored"
                );
                status.source = "bootstrap_only".into();
                (None, false)
            }
            Mode::Delivered => {
                let cached = read_cache(&cache);
                let probe = Probe {
                    source: source.as_ref(),
                    options: &options,
                };
                let trusted_cache = cached.as_ref().is_some_and(|c| c.imported);
                if !trusted_cache {
                    if let Err(e) = probe.import().await {
                        warn!(error = %e, "Settings: this node's file was not imported; tried again later");
                        status.error = Some(format!("import: {e}"));
                    }
                }
                let mut fetched = probe.fetch(None).await;
                // A last-known-good file that says the file was imported,
                // where the store says it was not (another database: a
                // restore, a reused path), is not believed: imported now,
                // before the node runs, rather than by the next poll after
                // other nodes have fetched — which would leave them behind
                // until the version is told again.
                // Records the file keeps that moved to a table after its
                // settings were imported (C9): moved now, before the node
                // builds from the table.
                let moves_pending = matches!(&fetched, Ok(Some(d))
                    if d.imported && imports_pending(&options, d));
                if (trusted_cache && matches!(&fetched, Ok(Some(d)) if !d.imported))
                    || moves_pending
                {
                    match probe.import().await {
                        Ok(_) => fetched = probe.fetch(None).await,
                        Err(e) => {
                            warn!(error = %e, "Settings: this node's file was not imported; tried again later");
                            status.error = Some(format!("import: {e}"));
                        }
                    }
                }
                match fetched {
                    Ok(Some(d)) => {
                        status.source = "admin".into();
                        (Some(d), false)
                    }
                    Ok(None) => unreachable!("a fetch without `since` always answers"),
                    Err(e) => match cached {
                        Some(d) => {
                            warn!(
                                error = %e,
                                cache = %cache.display(),
                                version = d.version,
                                "Settings: the admin could not be reached; starting on the \
                                 last-known-good settings"
                            );
                            status.source = "last_known_good".into();
                            status.error = Some(e.to_string());
                            (Some(d), true)
                        }
                        None => {
                            return Err(anyhow!(
                                "settings: {} could not be reached ({e}) and there is no \
                                 last-known-good file at {}: a node starts the first time \
                                 with it up (or with FCP_SETTINGS=bootstrap-only)",
                                source.unreachable_hint(),
                                cache.display()
                            ));
                        }
                    },
                }
            }
        };
        let (taken, from_cache, config) = match Self::take(&keys, delivered, &options, validate) {
            Ok((taken, config)) => (taken, from_cache, config),
            Err((refused, e)) => {
                // What the store resolves to is refused: start on the
                // last-known-good file when there is another that reads, and
                // say so; else refuse to start, naming the ways out.
                let fallback = (mode == Mode::Delivered && !from_cache)
                    .then(|| read_cache(&cache))
                    .flatten()
                    .filter(|c| refused.is_none_or(|v| v != c.version));
                match fallback.map(|c| Self::take(&keys, Some(c), &options, validate)) {
                    Some(Ok((taken, config))) => {
                        error!(
                            error = %format!("{e:#}"),
                            "Settings: the store's settings are refused; starting on the \
                             last-known-good settings (fix the key at System › Configuration)"
                        );
                        status.source = "last_known_good".into();
                        status.error = Some(format!("{e:#}"));
                        (taken, true, config)
                    }
                    _ => return Err(e.context(RECOVERY)),
                }
            }
        };
        let TakenComposed {
            composed,
            delivered,
        } = taken;
        if let Some(d) = &delivered {
            status.version = d.version;
            status.imported = d.imported;
            if !from_cache {
                if let Err(e) = write_cache(&cache, d) {
                    warn!(error = %e, "Settings: the last-known-good file could not be written");
                }
            }
            report_drift(&composed.drift, d.imported);
        }
        status.drift = composed.drift.clone();
        status.pins = composed.pins.clone();
        let degraded = from_cache || status.error.is_some();
        let moves_pending = delivered
            .as_ref()
            .is_some_and(|d| imports_pending(&options, d));
        let (tx, _) = watch::channel(Arc::new(config));
        let snmp = if mode == Mode::Delivered {
            let snmp = Arc::new(Snmp::start(&options, &cache, source.as_ref()).await);
            snmp.agent.send_replace(agent_section(&composed.config));
            tokio::spawn(run_agent(
                Arc::downgrade(&snmp),
                options.kind,
                options.node.clone(),
            ));
            Some(snmp)
        } else {
            None
        };
        let inner = Arc::new(Inner {
            mode,
            keys,
            options,
            cache,
            source,
            started: composed.config.clone(),
            state: Mutex::new(State {
                applied: composed.config,
                status,
                seen: None,
                degraded,
                moves_pending,
                moved: delivered
                    .as_ref()
                    .map(|d| d.moved.clone())
                    .unwrap_or_default(),
            }),
            tx,
            wake: Notify::new(),
            validate,
            snmp,
        });
        if mode == Mode::Delivered {
            tokio::spawn(run(Arc::clone(&inner)));
            if let Some(snmp) = &inner.snmp {
                tokio::spawn(run_snmp(
                    Arc::downgrade(&inner),
                    Arc::clone(snmp),
                    Arc::clone(&inner.source),
                    inner.options.node.clone(),
                ));
            }
        }
        Ok(Self { inner })
    }

    /// A delivery made into the configuration and checked: the refused
    /// delivery's version with the error when it is refused.
    fn take(
        keys: &Keys,
        delivered: Option<Delivery>,
        options: &Options,
        validate: fn(&T) -> anyhow::Result<()>,
    ) -> Result<(TakenComposed, T), (Option<i64>, anyhow::Error)> {
        let version = delivered.as_ref().map(|d| d.version);
        let composed = match Self::compose(keys, delivered.as_ref(), options) {
            Ok(c) => c,
            Err(e) => return Err((version, e)),
        };
        let config: T = match serde_json::from_value(composed.config.clone()) {
            Ok(c) => c,
            Err(e) => {
                return Err((
                    version,
                    anyhow!("settings: the configuration does not read: {e}"),
                ))
            }
        };
        if let Err(e) = validate(&config) {
            return Err((version, e));
        }
        Ok((
            TakenComposed {
                composed,
                delivered,
            },
            config,
        ))
    }

    fn compose(
        keys: &Keys,
        delivered: Option<&Delivery>,
        options: &Options,
    ) -> anyhow::Result<delivery::Composed> {
        let mut resolved = delivered.cloned();
        if let Some(d) = resolved.as_mut() {
            delivery::resolve_references(&mut d.config, "")
                .context("settings: a secret reference")?;
        }
        Ok(compose(
            keys,
            resolved.as_ref(),
            &options.file,
            &options.pins,
        ))
    }

    /// The configuration now.
    pub fn current(&self) -> Arc<T> {
        self.inner.tx.borrow().clone()
    }

    /// Every change, whole.
    pub fn subscribe(&self) -> watch::Receiver<Arc<T>> {
        self.inner.tx.subscribe()
    }

    /// One part of it, kept current: told only when that part changes.
    pub fn section<S, F>(&self, part: F) -> Settings<S>
    where
        S: Serialize + Send + Sync + 'static,
        F: Fn(&T) -> S + Send + Sync + 'static,
    {
        let mut whole = self.inner.tx.subscribe();
        let (tx, rx) = watch::channel(Arc::new(part(&whole.borrow_and_update())));
        tokio::spawn(async move {
            while whole.changed().await.is_ok() {
                let next = part(&whole.borrow_and_update());
                tx.send_if_modified(|have| {
                    let differs =
                        serde_json::to_value(&**have).ok() != serde_json::to_value(&next).ok();
                    if differs {
                        *have = Arc::new(next);
                    }
                    differs
                });
                if tx.is_closed() {
                    break;
                }
            }
        });
        Settings { rx, _fixed: None }
    }

    /// How the node takes its settings.
    pub fn mode(&self) -> Mode {
        self.inner.mode
    }

    /// What it runs on, as its beacon reports it; none on its file alone.
    pub fn status(&self) -> Option<SettingsStatus> {
        self.inner.status()
    }

    /// Whether the admin has recorded this node's move of content `key` to
    /// its table ([`crate::content`]): from then the file's records are
    /// drift and the node runs on the table's.
    pub fn moved(&self, key: &str) -> bool {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .moved
            .iter()
            .any(|k| k == key)
    }

    /// Where this node keeps its last-known-good settings file.
    pub fn cache_file(&self) -> &Path {
        &self.inner.cache
    }

    /// For the service beacon (`ServiceBeacon::settings`).
    pub fn beacon(&self) -> Arc<dyn fcp_cluster::SettingsBeacon> {
        Arc::clone(&self.inner) as Arc<dyn fcp_cluster::SettingsBeacon>
    }

    /// Fetch now rather than at the next tick.
    pub fn wake(&self) {
        self.inner.wake.notify_one();
    }

    /// The process's own SNMP traps (`docs/SNMP.md` N3), when its settings
    /// are delivered.
    pub fn node_traps(&self) -> Option<Arc<NodeTraps>> {
        self.inner.snmp.as_ref().map(|s| Arc::clone(&s.traps))
    }

    /// The process's SNMP engine: one per process, its boots kept beside
    /// the settings' last-known-good file.
    pub fn snmp_engine(&self) -> Option<Arc<fcp_snmp::LocalEngine>> {
        self.node_traps().map(|t| t.engine())
    }

    /// Ask for the SNMP destinations now: they changed.
    pub fn wake_snmp(&self) {
        if let Some(s) = &self.inner.snmp {
            s.wake.notify_one();
        }
    }

    /// What this process's SNMP agent serves beside the agent's own
    /// objects, in place of its own row: the admin gives the cluster's.
    pub fn set_snmp_mib(&self, source: fcp_snmp::MibSource) {
        if let Some(s) = &self.inner.snmp {
            *s.mib.lock().unwrap_or_else(|e| e.into_inner()) = Some(source);
            s.mib_changed.notify_one();
        }
    }

    /// The SNMP destinations as now held.
    pub fn snmp_destinations(&self) -> Arc<Vec<SnmpDestination>> {
        self.inner
            .snmp
            .as_ref()
            .map(|s| Arc::clone(&s.tx.borrow()))
            .unwrap_or_default()
    }
}

impl<T: Send + Sync> Inner<T> {
    fn status(&self) -> Option<SettingsStatus> {
        if self.mode == Mode::FileOnly {
            return None;
        }
        Some(
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .status
                .clone(),
        )
    }
}

impl<T: Send + Sync> fcp_cluster::SettingsBeacon for Inner<T> {
    fn version_seen(&self, version: Option<i64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if version.is_some() && version != state.seen {
            state.seen = version;
            if version != Some(state.status.version) {
                drop(state);
                self.wake.notify_one();
            }
        }
    }

    fn status(&self) -> Option<SettingsStatus> {
        Inner::status(self)
    }

    fn traps(&self) -> Option<Arc<dyn fcp_cluster::HealthTraps>> {
        self.snmp.as_ref().map(|s| {
            Arc::new(BeaconTraps(Arc::clone(&s.traps))) as Arc<dyn fcp_cluster::HealthTraps>
        })
    }
}

/// The beacon's reports, sent as the node's own traps.
struct BeaconTraps(Arc<NodeTraps>);

impl fcp_cluster::HealthTraps for BeaconTraps {
    fn started(&self, kind: &str, region: Option<&str>) {
        self.0.set_origin(kind, region);
        self.0.started();
    }

    fn check(&self, name: &str, required: bool, dependency: bool, outcome: &Result<(), String>) {
        self.0.check(name, required, dependency, outcome);
    }

    fn stopping(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.0.stopping(SNMP_STOPPING))
    }

    fn test<'a>(
        &'a self,
        destination: &'a str,
        by: &'a str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = fcp_cluster::settings::SnmpTestAnswer> + Send + 'a>,
    > {
        Box::pin(async move {
            let outcome = self.0.test(destination, by).await;
            fcp_cluster::settings::SnmpTestAnswer {
                sent: outcome.sent,
                acknowledged: outcome.acknowledged,
                attempts: outcome.attempts,
                error: outcome.error,
                engine_id: hex::encode(self.0.engine().id()),
                address: outcome.address,
            }
        })
    }
}

impl Snmp {
    /// The engine (its boots beside the settings' cache), the destinations
    /// from the admin or else the last-known-good file, and the sender.
    async fn start(options: &Options, cache: &Path, source: &dyn Source) -> Self {
        let dir = cache
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let id = fcp_snmp::engine_id_text(&options.node);
        let engine = match fcp_snmp::LocalEngine::start(id.clone(), dir) {
            Ok(e) => e,
            Err(e) => {
                warn!(error = %e, "SNMP: the engine's boots cannot be kept; this process's are 1");
                fcp_snmp::LocalEngine::ephemeral(id)
            }
        };
        let path = dir.join(format!("{}.snmp.json", options.node));
        let kept: Option<DeliveredDestinations> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let (held, version) = match source.snmp_destinations(&options.node, None).await {
            Ok(Some(d)) => {
                if let Err(e) = write_json(&path, &d) {
                    warn!(error = %e, "SNMP: the destinations' last-known-good file could not be written");
                }
                (d.destinations, Some(d.version))
            }
            Ok(None) => (Vec::new(), None),
            Err(e) => match kept {
                Some(d) => {
                    info!(error = %e, count = d.destinations.len(), "SNMP: sending to the last-known-good destinations");
                    (d.destinations, Some(d.version))
                }
                None => {
                    debug!(error = %e, "SNMP: no destinations yet");
                    (Vec::new(), None)
                }
            },
        };
        let (tx, rx) = watch::channel(Arc::new(held));
        let traps = NodeTraps::new(Arc::new(engine), &options.node, options.kind, rx);
        Self {
            traps,
            tx,
            version: Mutex::new(version),
            path,
            wake: Notify::new(),
            agent: watch::channel(Default::default()).0,
            mib: Mutex::new(None),
            mib_changed: Arc::new(Notify::new()),
        }
    }

    async fn refresh(&self, source: &dyn Source, node: &str) {
        let since = self
            .version
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match source.snmp_destinations(node, since.as_deref()).await {
            Ok(Some(d)) => {
                info!(
                    count = d.destinations.len(),
                    "SNMP: the destinations changed"
                );
                if let Err(e) = write_json(&self.path, &d) {
                    warn!(error = %e, "SNMP: the destinations' last-known-good file could not be written");
                }
                *self.version.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.version);
                self.tx.send_replace(Arc::new(d.destinations));
            }
            Ok(None) => {}
            Err(e) => debug!(error = %e, "SNMP: the destinations not asked for this round"),
        }
    }
}

/// The process's own row and counters: what a node's agent serves.
fn own_mib(traps: &Arc<NodeTraps>) -> fcp_snmp::Mib {
    use fcp_snmp::tables;
    let mut mib = fcp_snmp::Mib::new();
    if let Some(record) = fcp_core::service_health::last_record() {
        tables::put_nodes(&mut mib, &[tables::NodeRow::live(record)]);
    }
    let (sent, failed) = traps.counts();
    tables::put_counts(
        &mut mib,
        &tables::Counts {
            traps_sent: sent,
            traps_failed: failed,
            nodes_up: 1,
            ..Default::default()
        },
    );
    mib
}

/// What `system` says, and who may read, from `[snmp_agent]`.
fn agent_config(
    section: &crate::snmp_agent::SnmpAgentSection,
    kind: &str,
    node: &str,
) -> fcp_snmp::AgentConfig {
    let users = match section.usm_user() {
        Ok(user) => user.into_iter().collect(),
        Err(e) => {
            warn!(error = %e, "SNMP agent: the v3 user is not taken");
            Vec::new()
        }
    };
    fcp_snmp::AgentConfig {
        community: section.community.clone().filter(|c| !c.is_empty()),
        users,
        system: fcp_snmp::SystemInfo {
            descr: format!("FCP {kind} {}", env!("CARGO_PKG_VERSION")),
            object_id: fcp_snmp::tables::agent_oid(kind),
            name: node.to_string(),
            contact: section.contact.clone(),
            location: section.location.clone(),
        },
    }
}

/// Run the agent as `[snmp_agent]` says, while the client lives: started,
/// moved to a new address, told new users, or stopped.
async fn run_agent(snmp: std::sync::Weak<Snmp>, kind: &'static str, node: String) {
    let Some(strong) = snmp.upgrade() else { return };
    let mut sections = strong.agent.subscribe();
    drop(strong);
    let mut running: Option<(std::net::SocketAddr, fcp_snmp::Agent)> = None;
    loop {
        let Some(snmp) = snmp.upgrade() else { return };
        let section = sections.borrow_and_update().clone();
        let source = || -> fcp_snmp::MibSource {
            match snmp.mib.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                Some(s) => s,
                None => {
                    let traps = Arc::clone(&snmp.traps);
                    Arc::new(move || own_mib(&traps))
                }
            }
        };
        let wanted = if section.enabled {
            match section.check().and_then(|_| section.bind_address()) {
                Ok(addr) => Some(addr),
                Err(e) => {
                    warn!(error = %e, "SNMP agent: not started");
                    None
                }
            }
        } else {
            None
        };
        match (wanted, running.as_ref()) {
            (None, Some(_)) => {
                info!("SNMP agent: stopped");
                running = None;
            }
            (Some(addr), Some((at, agent))) if *at == addr => {
                agent.configure(agent_config(&section, kind, &node));
                agent.set_source(source());
            }
            (Some(addr), _) => {
                // A new address: the old socket goes first, so the same
                // port can be taken again with other settings.
                running = None;
                match fcp_snmp::Agent::bind(
                    addr,
                    snmp.traps.engine(),
                    agent_config(&section, kind, &node),
                    source(),
                )
                .await
                {
                    Ok(agent) => {
                        info!(address = %agent.local_addr(), "SNMP agent: listening");
                        running = Some((addr, agent));
                    }
                    Err(e) => warn!(error = %e, %addr, "SNMP agent: cannot listen"),
                }
            }
            (None, None) => {}
        }
        let mib_changed = Arc::clone(&snmp.mib_changed);
        drop(snmp);
        tokio::select! {
            r = sections.changed() => if r.is_err() { return },
            _ = mib_changed.notified() => {}
        }
    }
}

/// Ask for the SNMP destinations every [`SNMP_POLL`], or when woken,
/// while the client lives.
async fn run_snmp<T: Send + Sync + 'static>(
    client: std::sync::Weak<Inner<T>>,
    snmp: Arc<Snmp>,
    source: Arc<dyn Source>,
    node: String,
) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(SNMP_POLL) => {}
            _ = snmp.wake.notified() => {}
        }
        if client.strong_count() == 0 {
            return;
        }
        snmp.refresh(source.as_ref(), &node).await;
    }
}

/// Whether this node's import is asked again: records its file keeps that
/// moved to a table, or keys promoted to the store, since it was made.
fn imports_pending(options: &Options, d: &Delivery) -> bool {
    !options.file.pending_moves(options.kind, d).is_empty()
        || !options.file.pending_promotions(options.kind, d).is_empty()
}

fn report_drift(drift: &[String], imported: bool) {
    if imported && !drift.is_empty() {
        warn!(
            keys = ?drift,
            "Settings: the file still sets keys the store holds now; they are not applied \
             (remove them from the file)"
        );
    }
}

/// The requests to the admin.
struct Probe<'a> {
    source: &'a dyn Source,
    options: &'a Options,
}

impl Probe<'_> {
    /// Import this node's file, once per node; the admin says when it was
    /// before.
    async fn import(&self) -> Result<ImportAnswer, FetchError> {
        let Some(text) = self.options.file.import_document() else {
            // No file: nothing to import, and nothing to drift.
            return Ok(ImportAnswer::default());
        };
        let content = self
            .options
            .file
            .moved_content(self.options.kind)
            .map_err(|e| FetchError::Refused(format!("this node's records: {e}")))?;
        let answer = self
            .source
            .import(ImportRequest {
                node: self.options.node.clone(),
                service: self.options.kind.to_string(),
                toml: text,
                content,
            })
            .await?;
        if !answer.already {
            info!(
                written = ?answer.written,
                skipped = ?answer.skipped,
                conflicts = ?answer.conflicts,
                "Settings: this node's file imported into the store"
            );
        }
        if !answer.moved.is_empty() {
            info!(
                moved = ?answer.moved,
                "Settings: this node's records moved to their tables; they are drift in its \
                 file from now (remove them)"
            );
        }
        Ok(answer)
    }

    async fn fetch(&self, since: Option<i64>) -> Result<Option<Delivery>, FetchError> {
        self.source
            .fetch(&self.options.node, self.options.kind, since)
            .await
    }
}

/// No source: a process on its file alone, which never asks.
pub struct NoSource;

#[async_trait::async_trait]
impl Source for NoSource {
    async fn import(&self, _request: ImportRequest) -> Result<ImportAnswer, FetchError> {
        Err(FetchError::Unreachable("no settings store".into()))
    }

    async fn fetch(
        &self,
        _node: &str,
        _kind: &str,
        _since: Option<i64>,
    ) -> Result<Option<Delivery>, FetchError> {
        Err(FetchError::Unreachable("no settings store".into()))
    }

    fn unreachable_hint(&self) -> String {
        "no settings store".into()
    }
}

/// The admin over HTTP: every node but the admin.
pub struct HttpSource {
    http: reqwest::Client,
    admin_url: String,
    token: String,
}

impl HttpSource {
    pub fn new(section: &NodeSettingsSection) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .context("settings: an HTTP client")?,
            admin_url: section
                .admin_url
                .as_deref()
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
            token: section.token.clone().unwrap_or_default(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.admin_url)
    }
}

#[async_trait::async_trait]
impl Source for HttpSource {
    async fn import(&self, request: ImportRequest) -> Result<ImportAnswer, FetchError> {
        let res = self
            .http
            .post(self.url(delivery::IMPORT_PATH))
            .bearer_auth(&self.token)
            .json(&request)
            .send()
            .await
            .map_err(|e| FetchError::Unreachable(short(&e)))?;
        let code = res.status();
        if !code.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(refusal(code.as_u16(), &body));
        }
        res.json()
            .await
            .map_err(|e| FetchError::Refused(format!("the admin's answer: {e}")))
    }

    async fn fetch(
        &self,
        node: &str,
        kind: &str,
        since: Option<i64>,
    ) -> Result<Option<Delivery>, FetchError> {
        let mut query = vec![("node", node.to_string()), ("service", kind.to_string())];
        if let Some(v) = since {
            query.push(("since", v.to_string()));
        }
        let res = self
            .http
            .get(self.url(delivery::FETCH_PATH))
            .bearer_auth(&self.token)
            .query(&query)
            .send()
            .await
            .map_err(|e| FetchError::Unreachable(short(&e)))?;
        let code = res.status();
        if code == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !code.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(refusal(code.as_u16(), &body));
        }
        res.json()
            .await
            .map(Some)
            .map_err(|e| FetchError::Refused(format!("the admin's answer: {e}")))
    }

    fn unreachable_hint(&self) -> String {
        format!("the admin at {}", self.admin_url)
    }

    async fn snmp_destinations(
        &self,
        node: &str,
        since: Option<&str>,
    ) -> Result<Option<DeliveredDestinations>, FetchError> {
        let mut query = vec![("node", node.to_string())];
        if let Some(v) = since {
            query.push(("since", v.to_string()));
        }
        let res = self
            .http
            .get(self.url(delivery::SNMP_PATH))
            .bearer_auth(&self.token)
            .query(&query)
            .send()
            .await
            .map_err(|e| FetchError::Unreachable(short(&e)))?;
        let code = res.status();
        if code == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !code.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(refusal(code.as_u16(), &body));
        }
        res.json()
            .await
            .map(Some)
            .map_err(|e| FetchError::Refused(format!("the admin's answer: {e}")))
    }
}

fn refusal(code: u16, body: &str) -> FetchError {
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.chars().take(200).collect());
    let why = match code {
        401 | 403 => format!(
            "the admin refused this node's token ({said}): [settings] token must be the \
             admin's [settings] node_token"
        ),
        404 => {
            format!("the admin does not deliver settings ({said}): set its [settings] node_token")
        }
        _ => format!("the admin answered {code}: {said}"),
    };
    if code >= 500 {
        FetchError::Unreachable(why)
    } else {
        FetchError::Refused(why)
    }
}

fn short(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "no answer".into()
    } else if e.is_connect() {
        "connection refused".into()
    } else {
        e.to_string()
    }
}

/// The node's loop: wait for the beacon's word or the poll, import if it
/// has not, fetch, apply.
async fn run<T>(inner: Arc<Inner<T>>)
where
    T: DeserializeOwned + Send + Sync + 'static,
{
    loop {
        let wait = if inner.state.lock().map(|s| s.degraded).unwrap_or(true) {
            RETRY
        } else {
            POLL
        };
        tokio::select! {
            _ = inner.wake.notified() => {}
            _ = tokio::time::sleep(wait) => {}
        }
        if Arc::strong_count(&inner) == 1 {
            // The client and its beacon are gone.
            return;
        }
        let probe = Probe {
            source: inner.source.as_ref(),
            options: &inner.options,
        };
        let (imported, since, moves_pending) = {
            let s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
            (s.status.imported, s.status.version, s.moves_pending)
        };
        let mut import_error = None;
        if !imported || moves_pending {
            if let Err(e) = probe.import().await {
                import_error = Some(format!("import: {e}"));
            }
        }
        // A move changes no setting, so the version does not say it
        // happened: the whole delivery is asked for.
        let since = (!moves_pending).then_some(since);
        let fetched = probe.fetch(since).await;
        if let Some(snmp) = &inner.snmp {
            let reached = match &fetched {
                Err(FetchError::Unreachable(e)) => Err(e.clone()),
                _ => Ok(()),
            };
            snmp.traps.check(ADMIN_DEPENDENCY, false, true, &reached);
        }
        match fetched {
            Ok(None) => {
                let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                if s.degraded {
                    info!("Settings: the admin answers again; nothing changed");
                }
                s.degraded = import_error.is_some();
                s.status.source = "admin".into();
                s.status.error = import_error;
            }
            Ok(Some(d)) => apply(&inner, d, import_error),
            Err(e) => {
                let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                if !s.degraded {
                    warn!(error = %e, "Settings: the admin could not be reached; running on what was applied");
                }
                s.degraded = true;
                s.status.error = Some(e.to_string());
            }
        }
    }
}

fn apply<T>(inner: &Inner<T>, d: Delivery, import_error: Option<String>)
where
    T: DeserializeOwned + Send + Sync + 'static,
{
    let composed = match SettingsClient::<T>::compose(&inner.keys, Some(&d), &inner.options) {
        Ok(c) => c,
        Err(e) => return refuse(inner, &d, format!("{e:#}")),
    };
    let (applied, pending) = hold_restart(&inner.keys, &inner.started, &composed.config);
    let config: T = match serde_json::from_value(applied.clone()) {
        Ok(c) => c,
        Err(e) => return refuse(inner, &d, format!("the configuration does not read: {e}")),
    };
    if let Err(e) = (inner.validate)(&config) {
        return refuse(inner, &d, format!("the configuration is refused: {e:#}"));
    }
    let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    let live = delivery::changed(&inner.keys, &s.applied, &applied);
    let new_pending: Vec<&String> = pending
        .iter()
        .filter(|k| !s.status.pending_restart.contains(k))
        .collect();
    if !live.is_empty() {
        info!(version = d.version, keys = ?live, "Settings: applied live");
    }
    if !new_pending.is_empty() {
        warn!(
            version = d.version,
            keys = ?new_pending,
            "Settings: changed, taken at this node's next restart"
        );
    }
    if !s.status.imported && d.imported {
        report_drift(&composed.drift, true);
    }
    let changed = s.applied != applied;
    s.applied = applied;
    s.status.version = d.version;
    s.status.source = "admin".into();
    s.status.pending_restart = pending;
    s.status.drift = composed.drift;
    s.status.pins = composed.pins;
    s.status.imported = d.imported;
    s.moves_pending = imports_pending(&inner.options, &d);
    s.moved = d.moved.clone();
    s.degraded = import_error.is_some();
    s.status.error = import_error;
    let section = agent_section(&s.applied);
    drop(s);
    if let Some(snmp) = &inner.snmp {
        snmp.agent.send_if_modified(|held| {
            let differs = *held != section;
            if differs {
                *held = section;
            }
            differs
        });
    }
    if changed {
        inner.tx.send_replace(Arc::new(config));
    }
    if let Err(e) = write_cache(&inner.cache, &d) {
        warn!(error = %e, "Settings: the last-known-good file could not be written");
    }
}

/// A delivered configuration the node would refuse: kept off, said.
fn refuse<T>(inner: &Inner<T>, d: &Delivery, why: String) {
    error!(version = d.version, error = %why, "Settings: not applied; running on what was");
    let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    s.status.error = Some(format!("version {}: {why}", d.version));
}

/// A node's file read for its start, as the call manager and registrar do
/// it (`docs/CONFIGURATION_IN_DATABASE.md` C6): the file as the binary
/// parses it, and the [`Options`] the client starts with — the file with
/// its `[settings] import_file`, the node's id written into it when the
/// file names none (a random id, the same for the file and the store), and
/// the pins. `admin_url` and `token` are the command line's or
/// environment's `[settings]`, which win over the file's. Under
/// `--check-config` (`checking`) a refusal exits as
/// [`fcp_core::config::check_stage`] does.
#[allow(clippy::too_many_arguments)]
pub fn prepare<T>(
    kind: &'static str,
    config_path: Option<PathBuf>,
    text: Option<&str>,
    checking: bool,
    node_id: fn(&T) -> String,
    section: fn(&T) -> NodeSettingsSection,
    pins: Pins,
    admin_url: Option<String>,
    token: Option<String>,
) -> anyhow::Result<(T, Options)>
where
    T: DeserializeOwned + Default,
{
    use fcp_core::config::check_stage;
    let file_config: T = check_stage(
        match text {
            Some(text) => crate::parse_file(kind, text).with_context(|| {
                format!(
                    "Failed to parse config file: {}",
                    config_path.as_deref().unwrap_or(Path::new("")).display()
                )
            }),
            None => Ok(T::default()),
        },
        checking,
    )?;
    let mut file = check_stage(
        match text {
            Some(text) => NodeFile::read(text),
            None => Ok(NodeFile::none()),
        }
        .and_then(|file| {
            file.with_import_file(
                section(&file_config).import_file.as_deref(),
                config_path.as_deref(),
            )
        }),
        checking,
    )?;
    let node = node_id(&file_config);
    if delivery::get_at(&file.value, "service.node_id").is_none() {
        delivery::set_at(
            &mut file.value,
            "service.node_id",
            Value::String(node.clone()),
        );
    }
    let mut node_section = section(&file_config);
    if let Some(v) = admin_url.filter(|v| !v.trim().is_empty()) {
        node_section.admin_url = Some(v);
    }
    if let Some(v) = token.filter(|v| !v.trim().is_empty()) {
        node_section.token = Some(v);
    }
    let options = Options {
        kind,
        node,
        section: node_section,
        config_path,
        file,
        pins,
    };
    Ok((file_config, options))
}

/// `--check-config` for a node on the store: what its file and pins make,
/// checked by `validate` (with `[settings] import_file` as its first start
/// imports it), printed with every secret masked, then what the file sets
/// beside the store (bootstrap, pins, drift). A refusal exits.
pub fn check_config<T>(
    options: &Options,
    validate: fn(&T) -> anyhow::Result<()>,
) -> anyhow::Result<()>
where
    T: DeserializeOwned + Serialize,
{
    use fcp_core::config::check_stage;
    let kind = options.kind;
    let keys = Keys::for_kind(kind).map_err(anyhow::Error::msg)?;
    let composed = compose(&keys, None, &options.file, &options.pins);
    let config: T = check_stage(
        serde_json::from_value(composed.config.clone())
            .map_err(|e| anyhow!("the configuration does not read: {e}")),
        true,
    )?;
    if options.file.import_text.is_some() {
        // The file alone is the bootstrap of a node whose settings come
        // with its import: held to the node-file check, which leaves the
        // HTTP token to the import or the pins (C7: the media server and
        // gateway need a token whatever their bind). The file with its
        // import is held to the whole rule below.
        let service = crate::service(kind).ok_or_else(|| anyhow!("{kind} is not a service"))?;
        check_stage(
            service
                .check_node_file(composed.config)
                .map_err(anyhow::Error::msg),
            true,
        )?;
    } else {
        check_stage(validate(&config), true)?;
    }
    if options.file.import_text.is_some() {
        let merged = options.file.import_document().unwrap_or_default();
        let seeded_file = check_stage(
            crate::parse_file::<T>(kind, &merged)
                .and_then(|_| NodeFile::read(&merged))
                .context("[settings] import_file with the file"),
            true,
        )?;
        let seeded = compose(&keys, None, &seeded_file, &options.pins);
        let seeded: T = check_stage(
            serde_json::from_value(seeded.config)
                .map_err(|e| anyhow!("[settings] import_file with the file does not read: {e}")),
            true,
        )?;
        check_stage(validate(&seeded), true)?;
    }
    println!(
        "{}",
        fcp_core::config::masked_toml(&config).map_err(anyhow::Error::msg)?
    );
    let service = crate::service(kind).ok_or_else(|| anyhow!("{kind} is not a service"))?;
    let report = delivery::file_report(&service, &keys, &options.file, &options.pins);
    let imported = match mode(&options.section) {
        Mode::Delivered => read_cache(&cache_path(options)).map(|d| d.imported),
        _ => Some(false),
    };
    print!("{}", report.render(imported));
    Ok(())
}

/// Keep `cluster`'s membership as `membership` says
/// (`docs/LIVE_SETTINGS.md` L5): joined or not, its heartbeat's interval
/// and TTL, its region and addresses, taken by its next heartbeat under the
/// same node id.
pub fn follow_membership(
    cluster: fcp_cluster::ClusterManager,
    mut membership: Settings<fcp_cluster::Membership>,
) {
    tokio::spawn(async move {
        cluster.reconfigure((*membership.get()).clone());
        while membership.changed().await.is_ok() {
            let now = (*membership.get()).clone();
            if cluster.reconfigure(now.clone()) {
                tracing::info!(
                    joined = now.joined,
                    interval_secs = now.heartbeat_interval_secs,
                    ttl_secs = now.heartbeat_ttl_secs,
                    region = now.region.as_deref().unwrap_or("-"),
                    "[cluster] changed: membership takes it with its next heartbeat"
                );
            }
        }
    });
}

/// How long an HTTP listener's old address keeps serving after it moves
/// (`docs/LIVE_SETTINGS.md` L5): long enough for a probe, a proxy or a
/// peer to learn the new one.
pub const REBIND_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// Serves on `first` and follows `address` (`docs/LIVE_SETTINGS.md` L5).
///
/// When the address changes, the new one is bound first and served beside
/// the old, which stops after `grace`: nothing is refused on the way. When
/// the new address cannot be bound while the old is held (the same port on
/// another interface), the old one is stopped first and the new bound
/// then. A bind that fails leaves the old address serving and is reported
/// on the beacon's `rebuild` check under `name`.
///
/// `serve` runs one listener until its stop future resolves (or the
/// process shuts down). This returns when the listener serving returns of
/// itself: the process is shutting down.
pub async fn serve_following<F, Fut>(
    name: &'static str,
    first: tokio::net::TcpListener,
    address: Settings<std::net::SocketAddr>,
    grace: std::time::Duration,
    serve: F,
) where
    F: Fn(tokio::net::TcpListener, StopSignal) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let initial = first.local_addr().unwrap_or_else(|_| *address.get());
    serve_following_by(
        name,
        Some(first),
        initial,
        address,
        |a: &std::net::SocketAddr| Some(*a),
        grace,
        move |listener, _, stop| serve(listener, stop),
    )
    .await
}

/// [`serve_following`] for a listener that follows more than its address:
/// `serve` is given what `setting` says as it starts each listener, and
/// `address` says where (`None`: serve nothing until it says somewhere).
/// `initial` is what `first` was started for.
/// A change that leaves the address as it was serves it again: the old
/// listener is stopped first and the address bound again, so a scheme
/// turned on or off (HTTPS) is taken by the next connection.
pub async fn serve_following_by<T, A, F, Fut>(
    name: &'static str,
    first: Option<tokio::net::TcpListener>,
    initial: T,
    mut setting: Settings<T>,
    address: A,
    grace: std::time::Duration,
    serve: F,
) where
    T: Clone + PartialEq + Send + Sync + 'static,
    A: Fn(&T) -> Option<std::net::SocketAddr> + Send,
    F: Fn(tokio::net::TcpListener, T, StopSignal) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let start = |listener: tokio::net::TcpListener, now: T| {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        Running {
            stop: Some(tx),
            task: tokio::spawn(serve(listener, now, StopSignal(rx))),
        }
    };
    let mut current = initial;
    let mut bound = first.as_ref().and_then(|l| l.local_addr().ok());
    let mut running = match first {
        Some(first) => start(first, current.clone()),
        None => Running::idle(),
    };
    loop {
        let now = (*setting.get()).clone();
        if now == current {
            tokio::select! {
                _ = &mut running.task => return,
                changed = setting.changed() => {
                    if changed.is_err() {
                        let _ = (&mut running.task).await;
                        return;
                    }
                }
            }
            continue;
        }
        let was = std::mem::replace(&mut current, now.clone());
        let Some(wanted) = address(&now) else {
            // Serve nothing: the old listener stops.
            if bound.take().is_some() {
                tracing::info!(listener = name, "The listener stopped");
            }
            std::mem::replace(&mut running, Running::idle())
                .stop(std::time::Duration::from_secs(5))
                .await;
            fcp_core::live::report_rebuild(name, None);
            continue;
        };
        if let Some(b) = bound.filter(|b| same_address(*b, wanted)) {
            if address(&was) != Some(wanted) {
                // The same address, said another way: nothing to do.
                continue;
            }
            // Something else changed: the address served again.
            std::mem::replace(&mut running, Running::idle())
                .stop(std::time::Duration::from_secs(5))
                .await;
            match bind_retrying(b).await {
                Ok(listener) => {
                    tracing::info!(listener = name, address = %b, "The listener started again");
                    running = start(listener, now);
                    fcp_core::live::report_rebuild(name, None);
                }
                Err(e) => {
                    tracing::error!(listener = name, address = %b, error = %e,
                        "The listener could not start again");
                    fcp_core::live::report_rebuild(name, Some(format!("{b}: {e}")));
                    bound = None;
                }
            }
            continue;
        }
        let listener = match tokio::net::TcpListener::bind(wanted).await {
            Ok(listener) => listener,
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrInUse
                    && bound.is_some_and(|b| b.port() == wanted.port()) =>
            {
                // The port is ours on another interface: let it go first.
                std::mem::replace(&mut running, Running::idle())
                    .stop(std::time::Duration::from_secs(5))
                    .await;
                match bind_retrying(wanted).await {
                    Ok(listener) => listener,
                    Err(e) => {
                        tracing::error!(listener = name, address = %wanted, error = %e,
                            "The listener could not move: back on its old address");
                        fcp_core::live::report_rebuild(name, Some(format!("{wanted}: {e}")));
                        running = match bound {
                            Some(old) => match bind_retrying(old).await {
                                Ok(l) => start(l, was.clone()),
                                Err(_) => Running::idle(),
                            },
                            None => Running::idle(),
                        };
                        continue;
                    }
                }
            }
            Err(e) => {
                tracing::error!(listener = name, address = %wanted, error = %e,
                    "The listener could not move: it stays where it is");
                fcp_core::live::report_rebuild(name, Some(format!("{wanted}: {e}")));
                continue;
            }
        };
        let to = listener.local_addr().ok();
        tracing::info!(listener = name, from = ?bound, to = ?to, "The listener moved");
        let old = std::mem::replace(&mut running, start(listener, now));
        tokio::spawn(async move {
            tokio::time::sleep(grace).await;
            old.stop(std::time::Duration::from_secs(60)).await;
        });
        bound = to;
        fcp_core::live::report_rebuild(name, None);
    }
}

/// The process's shutdown, as one future that any number of listeners
/// await: [`serve_following`] starts a listener per address, and each stops
/// with the process.
#[derive(Clone)]
pub struct Shutdown(watch::Receiver<bool>);

impl Shutdown {
    /// Resolves once `signal` has.
    pub fn on(signal: impl std::future::Future<Output = ()> + Send + 'static) -> Self {
        let (tx, rx) = watch::channel(false);
        tokio::spawn(async move {
            signal.await;
            let _ = tx.send(true);
        });
        Self(rx)
    }

    /// Waits for the shutdown.
    pub async fn wait(mut self) {
        let _ = self.0.wait_for(|down| *down).await;
    }

    /// Waits for the shutdown or `stop`, whichever is first.
    pub async fn or(self, stop: StopSignal) {
        tokio::select! {
            _ = self.wait() => {}
            _ = stop => {}
        }
    }
}

/// Run `serve` until it ends, or until `limit` (read when the shutdown
/// comes, so a change takes effect at the next stop) has passed since
/// `shutdown`: connections still open then are cut rather than waited on
/// for ever (`service.shutdown_timeout_secs`). True when it was cut. A
/// limit of zero waits as long as the connections take.
pub async fn within_shutdown_limit(
    serve: impl std::future::Future<Output = ()>,
    shutdown: Shutdown,
    limit: impl Fn() -> std::time::Duration,
) -> bool {
    tokio::pin!(serve);
    tokio::select! {
        _ = &mut serve => return false,
        _ = shutdown.wait() => {}
    }
    let limit = limit();
    if limit.is_zero() {
        serve.await;
        return false;
    }
    tokio::select! {
        _ = &mut serve => false,
        _ = tokio::time::sleep(limit) => {
            tracing::warn!(
                timeout_secs = limit.as_secs(),
                "Connections still open at the shutdown limit: cut"
            );
            true
        }
    }
}

/// One listener being served, and how to stop it. Dropped, it is cut: so
/// [`serve_following`] dropped (its task aborted) leaves nothing serving
/// but an old address in its grace.
struct Running {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Running {
    /// Serving nothing, until the next change.
    fn idle() -> Self {
        Self {
            stop: None,
            task: tokio::spawn(std::future::pending()),
        }
    }

    /// Stops it, waiting up to `wait` for its connections to end before
    /// cutting them.
    async fn stop(mut self, wait: std::time::Duration) {
        match self.stop.take() {
            Some(stop) => {
                let _ = stop.send(());
                // Connections that outlast the wait (a WebSocket) are cut.
                if tokio::time::timeout(wait, &mut self.task).await.is_err() {
                    self.task.abort();
                }
            }
            None => self.task.abort(),
        }
    }
}

/// Resolves when a listener started by [`serve_following`] is to stop:
/// give it to `with_graceful_shutdown`.
pub struct StopSignal(tokio::sync::oneshot::Receiver<()>);

impl std::future::Future for StopSignal {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        // A sender dropped without a send is not a stop: the move that
        // made it was abandoned.
        match std::pin::Pin::new(&mut self.0).poll(cx) {
            std::task::Poll::Ready(Ok(())) => std::task::Poll::Ready(()),
            std::task::Poll::Ready(Err(_)) => std::task::Poll::Pending,
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}

/// Whether listening on `bound` already is listening on `wanted`: a port
/// of 0 asks for any.
fn same_address(bound: std::net::SocketAddr, wanted: std::net::SocketAddr) -> bool {
    bound.ip() == wanted.ip() && (wanted.port() == 0 || bound.port() == wanted.port())
}

/// Binds `address`, waiting up to two seconds for a listener let go just
/// before to release it.
async fn bind_retrying(address: std::net::SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let mut last = None;
    for _ in 0..20 {
        match tokio::net::TcpListener::bind(address).await {
            Ok(l) => return Ok(l),
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("not bound")))
}

#[cfg(test)]
mod serve_following_tests {
    use super::*;
    use std::net::SocketAddr;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A listener that answers each connection with `name` and closes it.
    async fn answer(listener: tokio::net::TcpListener, stop: StopSignal, name: &'static str) {
        tokio::pin!(stop);
        loop {
            tokio::select! {
                _ = &mut stop => return,
                accepted = listener.accept() => {
                    if let Ok((mut s, _)) = accepted {
                        let _ = s.write_all(name.as_bytes()).await;
                    }
                }
            }
        }
    }

    async fn ask(at: SocketAddr) -> Option<String> {
        let mut s =
            tokio::time::timeout(Duration::from_secs(1), tokio::net::TcpStream::connect(at))
                .await
                .ok()?
                .ok()?;
        let mut got = String::new();
        s.read_to_string(&mut got).await.ok()?;
        Some(got)
    }

    fn free() -> SocketAddr {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
    }

    /// Until `check` holds, or five seconds.
    async fn until(what: &str, check: impl AsyncFn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !check().await {
            assert!(tokio::time::Instant::now() < deadline, "{what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_change_beside_the_address_serves_it_again_and_none_stops_it() {
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = first.local_addr().unwrap();
        // What is followed: whether to serve, and what to answer.
        let (tx, rx) = watch::channel(Arc::new((true, "plain")));
        tokio::spawn(serve_following_by(
            "test-scheme",
            Some(first),
            (true, "plain"),
            Settings::from_receiver(rx),
            move |(on, _): &(bool, &'static str)| on.then_some(at),
            Duration::from_secs(30),
            |l, (_, word), stop| answer(l, stop, word),
        ));
        assert_eq!(ask(at).await.as_deref(), Some("plain"));
        tx.send(Arc::new((true, "secure"))).unwrap();
        until("the address answers as it now says", async || {
            ask(at).await.as_deref() == Some("secure")
        })
        .await;
        tx.send(Arc::new((false, "secure"))).unwrap();
        until("nothing served", async || ask(at).await.is_none()).await;
        tx.send(Arc::new((true, "back"))).unwrap();
        until("served again", async || {
            ask(at).await.as_deref() == Some("back")
        })
        .await;
    }

    #[tokio::test]
    async fn a_moved_listener_serves_both_addresses_through_its_grace() {
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old = first.local_addr().unwrap();
        let (tx, rx) = watch::channel(Arc::new(old));
        let grace = Duration::from_millis(500);
        tokio::spawn(serve_following(
            "test",
            first,
            Settings::from_receiver(rx),
            grace,
            |l, stop| answer(l, stop, "here"),
        ));
        assert_eq!(ask(old).await.as_deref(), Some("here"));

        let new = free();
        tx.send(Arc::new(new)).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while ask(new).await.is_none() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the new address serves"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            ask(old).await.as_deref(),
            Some("here"),
            "the old one too, for now"
        );
        tokio::time::sleep(grace + Duration::from_millis(300)).await;
        assert_eq!(ask(old).await, None, "the old one stops after its grace");
        assert_eq!(ask(new).await.as_deref(), Some("here"));
    }

    #[tokio::test]
    async fn an_address_that_cannot_be_had_leaves_the_old_one_serving() {
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old = first.local_addr().unwrap();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (tx, rx) = watch::channel(Arc::new(old));
        tokio::spawn(serve_following(
            "test-taken",
            first,
            Settings::from_receiver(rx),
            Duration::from_millis(100),
            |l, stop| answer(l, stop, "still"),
        ));
        tx.send(Arc::new(taken.local_addr().unwrap())).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !fcp_core::live::failures()
            .iter()
            .any(|(n, _)| n == "test-taken")
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the failure is reported"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(ask(old).await.as_deref(), Some("still"));
    }

    #[tokio::test]
    async fn the_same_port_on_another_interface_moves_by_letting_go_first() {
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old = first.local_addr().unwrap();
        let (tx, rx) = watch::channel(Arc::new(old));
        tokio::spawn(serve_following(
            "test-wide",
            first,
            Settings::from_receiver(rx),
            Duration::from_secs(30),
            |l, stop| answer(l, stop, "wide"),
        ));
        let wide: SocketAddr = format!("0.0.0.0:{}", old.port()).parse().unwrap();
        tx.send(Arc::new(wide)).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            // Still reached on loopback, now through the wildcard.
            if ask(old).await.is_some()
                && !fcp_core::live::failures()
                    .iter()
                    .any(|(n, _)| n == "test-wide")
                && tokio::net::TcpListener::bind(old).await.is_err()
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "moved to the wildcard"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
