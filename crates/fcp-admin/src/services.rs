//! The admin's record of every service (`docs/SERVICES.md` §2, phase S2).
//!
//! Every process writes a beacon to Redis (`fcp_cluster::ServiceBeacon`);
//! a site's link carries its site's beacons up on its heartbeat. A beacon
//! lasts fifteen seconds, so this keeps what was seen in Postgres
//! (`service_instances`): a service whose beacon goes is "down since", not
//! gone, until it comes back, is forgotten by hand, or has been down for
//! `[services] forget_after_days`. Coming up and going down are said once,
//! as `system.service_up` and `system.service_down`, by whichever admin
//! holds the sweep's lock; nothing is said down while Redis cannot be read.
//!
//! Routes (platform administrators only): `GET /system/services`,
//! `GET /system/services/summary`, `GET /system/services/{id}` and
//! `DELETE /system/services/{id}` (a site's with `?site_id=`).

use axum::{
    extract::{Extension, Path, Query},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use fcp_api_core::error::ApiError;
use fcp_api_core::page::{Order, Page, PageQuery};
use fcp_core::service_health::{ServiceRecord, ServiceState};
use fcp_core::service_registry::{ServiceInstance, ServiceInstanceStore};
use fcp_events::{EventPublisher, PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

mod thresholds;

/// How often the admin looks at the beacons.
const SWEEP_EVERY: Duration = Duration::from_secs(fcp_cluster::SERVICE_INTERVAL_SECS);
/// The sweep's lock outlives a missed tick or two, not a dead admin.
const LOCK_SECS: u64 = 15;

/// What changed for one service at a look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// First seen, or back; how long it was down when it was, and whether
    /// it was lost (so the watchdog raised `fcpServiceDown`) rather than
    /// stopped on purpose or never seen before.
    Up { down_secs: Option<u64>, lost: bool },
    /// Its beacon went, or said it was stopping.
    Down,
}

/// Compare what was known in one scope (the platform's, or a site's) with
/// the beacons there now. Every live service comes back updated; every
/// known one whose beacon is gone comes back down, once. A beacon that says
/// `stopping` is down at once, stopped on purpose.
pub fn reconcile(
    known: &[ServiceInstance],
    site_id: Option<&str>,
    live: &[ServiceRecord],
    now: SystemTime,
) -> Vec<(ServiceInstance, Option<Change>)> {
    let in_scope = |i: &&ServiceInstance| i.site_id.as_deref() == site_id;
    let by_id: HashMap<&str, &ServiceInstance> = known
        .iter()
        .filter(in_scope)
        .map(|i| (i.id.as_str(), i))
        .collect();
    let mut out = Vec::new();
    for record in live {
        let stopping = record.state == ServiceState::Stopping;
        let before = by_id.get(record.id.as_str()).copied();
        let was_up = before.is_some_and(|b| b.up);
        let change = match (before, stopping) {
            (_, true) if was_up => Some(Change::Down),
            (_, true) => None,
            (None, false) => Some(Change::Up {
                down_secs: None,
                lost: false,
            }),
            (Some(b), false) if !b.up => Some(Change::Up {
                down_secs: b
                    .down_since
                    .and_then(|d| now.duration_since(d).ok())
                    .map(|d| d.as_secs()),
                lost: !b.stopped,
            }),
            (Some(_), false) => None,
        };
        let instance = ServiceInstance {
            id: record.id.clone(),
            site_id: site_id.map(str::to_string),
            kind: record.kind.clone(),
            host: record.host.clone(),
            version: record.version.clone(),
            first_seen: before.map(|b| b.first_seen).unwrap_or(now),
            last_seen: now,
            up: !stopping,
            down_since: if stopping {
                before.and_then(|b| b.down_since).or(Some(now))
            } else {
                None
            },
            // A node lost, then back only to say it is stopping, is still
            // the one that was lost: its alarm stays raised until it is up.
            stopped: stopping && before.is_none_or(|b| b.up || b.stopped),
            last: serde_json::to_value(record).unwrap_or_default(),
        };
        out.push((instance, change));
    }
    for (id, before) in by_id {
        if before.up && !live.iter().any(|r| r.id == id) {
            let mut gone = before.clone();
            gone.up = false;
            gone.down_since = Some(now);
            out.push((gone, Some(Change::Down)));
        }
    }
    out
}

/// A change in a service's key-encryption key between two records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KekChange {
    /// Its `kek` check began failing, with why.
    Unreachable(String),
    /// Its `kek` check answers again.
    Recovered,
}

/// The `kek` check of a stored record (`last`) and a new one compared
/// (`docs/KEY_MANAGEMENT.md` K2): a check that starts failing, or a
/// failing one that answers again. A service with no `kek` check (no
/// encryption at rest) has no change; a first record that is already
/// failing is one.
pub fn kek_change(previous: Option<&serde_json::Value>, now: &ServiceRecord) -> Option<KekChange> {
    let kek_now = now.checks.iter().find(|c| c.name == "kek")?;
    let was_ok = previous
        .and_then(|v| v.get("checks"))
        .and_then(|c| c.as_array())
        .and_then(|c| {
            c.iter()
                .find(|c| c.get("name").and_then(|n| n.as_str()) == Some("kek"))
        })
        .map(|c| c.get("ok").and_then(|o| o.as_bool()).unwrap_or(true))
        .unwrap_or(true);
    match (was_ok, kek_now.ok) {
        (true, false) => Some(KekChange::Unreachable(
            kek_now.error.clone().unwrap_or_default(),
        )),
        (false, true) => Some(KekChange::Recovered),
        _ => None,
    }
}

/// A change in one of a service's checks (`docs/SNMP.md` §2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckChange {
    Failed {
        check: String,
        required: bool,
        error: String,
    },
    Recovered {
        check: String,
    },
}

/// Checks said by events of their own, or not at all: the key-encryption
/// key (`system.kek_*`), Redis (a record that arrives was written to it)
/// and the disks (`system.storage_*`).
const CHECKS_SAID_ELSEWHERE: &[&str] = &["kek", "redis", "disk"];

/// The checks that began failing or pass again between a stored record
/// (`last`) and a new one. A first record that is already failing is a
/// change; a check that is gone is not.
pub fn check_changes(
    previous: Option<&serde_json::Value>,
    now: &ServiceRecord,
) -> Vec<CheckChange> {
    let before = |name: &str| {
        previous
            .and_then(|v| v.get("checks"))
            .and_then(|c| c.as_array())
            .and_then(|c| {
                c.iter()
                    .find(|c| c.get("name").and_then(|n| n.as_str()) == Some(name))
            })
            .map(|c| c.get("ok").and_then(|o| o.as_bool()).unwrap_or(true))
            .unwrap_or(true)
    };
    now.checks
        .iter()
        .filter(|c| !CHECKS_SAID_ELSEWHERE.contains(&c.name.as_str()))
        .filter_map(|c| match (before(&c.name), c.ok) {
            (true, false) => Some(CheckChange::Failed {
                check: c.name.clone(),
                required: c.required,
                error: c.error.clone().unwrap_or_default(),
            }),
            (false, true) => Some(CheckChange::Recovered {
                check: c.name.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// A change in what a node waits for a restart to take
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, C3b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestartChange {
    /// Its beacon reports keys waiting it had not reported: every key now
    /// waiting, and the new ones.
    Pending {
        version: i64,
        keys: Vec<String>,
        new_keys: Vec<String>,
    },
    /// A new process of a node that had keys waiting, or was asked to
    /// restart, with none waiting.
    Completed {
        version: Option<i64>,
        keys: Vec<String>,
        requested: bool,
    },
}

/// What the node waited for in a stored record (`last`) and a new one
/// compared. A node's first record with keys waiting is a change; the same
/// keys still waiting are not, so each change is said once per node.
pub fn restart_change(
    previous: Option<&serde_json::Value>,
    now: &ServiceRecord,
) -> Option<RestartChange> {
    let before: Option<ServiceRecord> =
        previous.and_then(|v| serde_json::from_value(v.clone()).ok());
    let pending_before: Vec<String> = before
        .as_ref()
        .and_then(|b| b.settings.as_ref())
        .map(|s| s.pending_restart.clone())
        .unwrap_or_default();
    let pending_now: Vec<String> = now
        .settings
        .as_ref()
        .map(|s| s.pending_restart.clone())
        .unwrap_or_default();
    let leaving = matches!(now.state, ServiceState::Stopping | ServiceState::Restarting);
    if let Some(b) = &before {
        let new_process = now.started_at != b.started_at;
        if new_process
            && !leaving
            && pending_now.is_empty()
            && (b.restarting || !pending_before.is_empty())
        {
            return Some(RestartChange::Completed {
                version: now.settings.as_ref().map(|s| s.version),
                keys: pending_before,
                requested: b.restarting,
            });
        }
    }
    let new_keys: Vec<String> = pending_now
        .iter()
        .filter(|k| !pending_before.contains(k))
        .cloned()
        .collect();
    if !new_keys.is_empty() && !leaving {
        return Some(RestartChange::Pending {
            version: now.settings.as_ref().map(|s| s.version).unwrap_or_default(),
            keys: pending_now,
            new_keys,
        });
    }
    None
}

/// What the last look at Redis found.
#[derive(Debug, Clone, Default)]
struct Sweep {
    /// When Redis was last read; none before the first.
    read_at: Option<SystemTime>,
    /// Why it could not be read, until it can.
    error: Option<String>,
}

/// The record, the events and the last sweep.
pub struct ServiceRegistry {
    store: Arc<dyn ServiceInstanceStore>,
    events: Arc<dyn EventPublisher>,
    sweep: RwLock<Sweep>,
    /// One look at a time, so two never say the same change.
    looking: tokio::sync::Mutex<()>,
    /// The watchdog's own traps (`docs/SNMP.md` §2.2): a node whose beacon
    /// went is said down straight to the managers.
    traps: Option<Arc<fcp_snmp::NodeTraps>>,
    /// Since when each process resource has been over its threshold, not
    /// yet for long enough to be said (`docs/SNMP.md` §2.4).
    over: std::sync::Mutex<HashMap<String, SystemTime>>,
    /// The platform's registrations as last counted, within the window.
    registrations: std::sync::Mutex<std::collections::VecDeque<(SystemTime, u64)>>,
    /// When trunks' calls were last counted.
    trunks_at: std::sync::Mutex<SystemTime>,
}

impl ServiceRegistry {
    pub fn new(store: Arc<dyn ServiceInstanceStore>, events: Arc<dyn EventPublisher>) -> Self {
        Self {
            store,
            events,
            sweep: RwLock::new(Sweep::default()),
            looking: tokio::sync::Mutex::new(()),
            traps: None,
            over: Default::default(),
            registrations: Default::default(),
            trunks_at: std::sync::Mutex::new(UNIX_EPOCH),
        }
    }

    /// Send the watchdog's traps from this admin's own sender.
    pub fn with_traps(mut self, traps: Option<Arc<fcp_snmp::NodeTraps>>) -> Self {
        self.traps = traps;
        self
    }

    /// Take in what one scope's beacons say now: the platform's from this
    /// admin's Redis, a site's from its link's heartbeat.
    pub async fn observe(
        &self,
        site_id: Option<&str>,
        live: &[ServiceRecord],
    ) -> anyhow::Result<()> {
        let _one = self.looking.lock().await;
        let known = self.store.list_service_instances().await?;
        let now = SystemTime::now();
        let kek_changes: Vec<(String, KekChange)> = live
            .iter()
            .filter_map(|record| {
                let before = known
                    .iter()
                    .find(|i| i.id == record.id && i.site_id.as_deref() == site_id);
                kek_change(before.map(|b| &b.last), record).map(|c| (record.id.clone(), c))
            })
            .collect();
        let check_changes: Vec<(String, Vec<CheckChange>)> = live
            .iter()
            .filter_map(|record| {
                let before = known
                    .iter()
                    .find(|i| i.id == record.id && i.site_id.as_deref() == site_id);
                let changes = check_changes(before.map(|b| &b.last), record);
                (!changes.is_empty()).then(|| (record.id.clone(), changes))
            })
            .collect();
        let restart_changes: Vec<(String, RestartChange)> = live
            .iter()
            .filter_map(|record| {
                let before = known
                    .iter()
                    .find(|i| i.id == record.id && i.site_id.as_deref() == site_id);
                restart_change(before.map(|b| &b.last), record).map(|c| (record.id.clone(), c))
            })
            .collect();
        for (instance, change) in reconcile(&known, site_id, live, now) {
            self.store.put_service_instance(&instance).await?;
            if let Some(change) = change {
                self.announce(&instance, change, now).await;
            }
            if let Some((_, kek)) = kek_changes.iter().find(|(id, _)| *id == instance.id) {
                self.announce_kek(&instance, kek.clone(), now).await;
            }
            if let Some((_, restart)) = restart_changes.iter().find(|(id, _)| *id == instance.id) {
                self.announce_restart(&instance, restart.clone(), now).await;
            }
            if let Some((_, checks)) = check_changes.iter().find(|(id, _)| *id == instance.id) {
                for change in checks {
                    self.announce_check(&instance, change.clone(), now).await;
                }
            }
        }
        Ok(())
    }

    async fn announce_kek(&self, i: &ServiceInstance, change: KekChange, now: SystemTime) {
        let event = match change {
            KekChange::Unreachable(error) => {
                warn!(
                    service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, error = %error,
                    "A service cannot use its key-encryption key"
                );
                SystemEvent::KekUnreachable {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    error,
                    timestamp: now,
                }
            }
            KekChange::Recovered => {
                info!(service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, "A service's key-encryption key answers again");
                SystemEvent::KekRecovered {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    timestamp: now,
                }
            }
        };
        if let Err(e) = self.events.publish(PlatformEvent::System(event)).await {
            warn!(error = %e, "Failed to publish a key-encryption key change");
        }
    }

    async fn announce_check(&self, i: &ServiceInstance, change: CheckChange, now: SystemTime) {
        let event = match change {
            CheckChange::Failed {
                check,
                required,
                error,
            } => {
                warn!(
                    service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, check = %check,
                    required, error = %error, "A service's check fails"
                );
                SystemEvent::CheckFailed {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    check,
                    required,
                    error,
                    timestamp: now,
                }
            }
            CheckChange::Recovered { check } => {
                info!(service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, check = %check, "A service's check passes again");
                SystemEvent::CheckRecovered {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    check,
                    timestamp: now,
                }
            }
        };
        if let Err(e) = self.events.publish(PlatformEvent::System(event)).await {
            warn!(error = %e, "Failed to publish a check's change");
        }
    }

    async fn announce_restart(&self, i: &ServiceInstance, change: RestartChange, now: SystemTime) {
        let event = match change {
            RestartChange::Pending {
                version,
                keys,
                new_keys,
            } => {
                info!(
                    service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, version,
                    keys = ?new_keys, "A node has settings waiting for its restart"
                );
                SystemEvent::RestartPending {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    version,
                    keys,
                    new_keys,
                    timestamp: now,
                }
            }
            RestartChange::Completed {
                version,
                keys,
                requested,
            } => {
                info!(
                    service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, version = ?version,
                    requested, "A node restarted onto its settings"
                );
                SystemEvent::RestartCompleted {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    site_id: i.site_id.clone(),
                    version,
                    keys,
                    requested,
                    timestamp: now,
                }
            }
        };
        if let Err(e) = self.events.publish(PlatformEvent::System(event)).await {
            warn!(error = %e, "Failed to publish a node's restart");
        }
    }

    async fn announce(&self, i: &ServiceInstance, change: Change, now: SystemTime) {
        let event = match change {
            Change::Up { down_secs, .. } => {
                info!(service_id = %i.id, kind = %i.kind, site_id = ?i.site_id, "A service is up");
                SystemEvent::ServiceUp {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    version: i.version.clone(),
                    site_id: i.site_id.clone(),
                    down_secs,
                    timestamp: now,
                }
            }
            Change::Down => {
                warn!(
                    service_id = %i.id, kind = %i.kind, site_id = ?i.site_id,
                    stopped = i.stopped, "A service is down"
                );
                SystemEvent::ServiceDown {
                    service_id: i.id.clone(),
                    kind: i.kind.clone(),
                    host: i.host.clone(),
                    version: i.version.clone(),
                    site_id: i.site_id.clone(),
                    stopped: i.stopped,
                    last_seen: secs(i.last_seen),
                    timestamp: now,
                }
            }
        };
        if let Err(e) = self.events.publish(PlatformEvent::System(event)).await {
            warn!(error = %e, "Failed to publish a service's change");
        }
        // The watchdog's traps, for the platform's own nodes: a node that
        // stopped on purpose said so itself (`fcpNodeStopping`, then
        // `fcpNodeStarted`); one whose beacon went cannot. So only a lost
        // node is raised, and only its return is cleared — by whichever
        // admin holds the sweep, from the kept record, not from what this
        // process sent. A site's nodes are its own (§2.8).
        if let (Some(traps), None) = (&self.traps, &i.site_id) {
            match change {
                Change::Down if !i.stopped => traps.peer(
                    &i.id,
                    &i.kind,
                    Some("its beacon stopped: it is down or cannot reach Redis"),
                ),
                Change::Down => {}
                Change::Up { lost: true, .. } => traps.peer(&i.id, &i.kind, None),
                Change::Up { lost: false, .. } => {}
            }
        }
    }

    fn swept(&self, outcome: Result<(), String>) {
        if let Ok(mut s) = self.sweep.write() {
            match outcome {
                Ok(()) => {
                    s.read_at = Some(SystemTime::now());
                    s.error = None;
                }
                Err(e) => s.error = Some(e),
            }
        }
    }

    fn sweep_state(&self) -> Sweep {
        self.sweep.read().map(|s| s.clone()).unwrap_or_default()
    }

    /// The platform's Redis cannot be read now (or never was).
    fn redis_unreadable(&self) -> bool {
        let s = self.sweep_state();
        s.error.is_some() || s.read_at.is_none()
    }

    /// Look at this admin's Redis every five seconds while holding the
    /// sweep's lock there, judging every service against `alarms`, and
    /// forget long-down services hourly.
    pub fn spawn_sweep(
        self: Arc<Self>,
        redis: fcp_storage_redis::RedisConfig,
        node_id: String,
        forget_after: Box<dyn Fn() -> Duration + Send + Sync>,
        alarms: Box<dyn Fn() -> crate::config::AlarmsConfig + Send + Sync>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut storage: Option<fcp_storage_redis::RedisStorage> = None;
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            let mut last_forget = SystemTime::UNIX_EPOCH;
            loop {
                tick.tick().await;
                if storage.is_none() {
                    match fcp_storage_redis::RedisStorage::new(redis.clone()).await {
                        Ok(s) => storage = Some(s),
                        Err(e) => {
                            self.swept(Err(format!("{e:#}")));
                            continue;
                        }
                    }
                }
                let Some(s) = &storage else { continue };
                match hold_lock(s, &node_id).await {
                    Ok(true) => {}
                    // Another admin sweeps; this one reads what it wrote.
                    Ok(false) => {
                        self.swept(Ok(()));
                        continue;
                    }
                    Err(e) => {
                        self.swept(Err(e.to_string()));
                        continue;
                    }
                }
                match fcp_cluster::ServiceBeacon::read_all(s).await {
                    Ok(live) => {
                        self.swept(Ok(()));
                        if let Err(e) = self.observe(None, &live).await {
                            warn!(error = %e, "The service sweep could not keep its record");
                        }
                        // Every process and certificate against the
                        // thresholds (docs/SNMP.md §2.4), sites' included.
                        let alarms = alarms();
                        if let Err(e) = self.watch_thresholds(&alarms, SystemTime::now()).await {
                            warn!(error = %e, "Thresholds were not judged this round");
                        }
                        match redis_memory(s).await {
                            Ok((used, max)) => {
                                if let Err(e) = self
                                    .judge_redis_memory(used, max, &alarms, SystemTime::now())
                                    .await
                                {
                                    warn!(error = %e, "Redis's memory was not judged this round");
                                }
                            }
                            Err(e) => warn!(error = %e, "Could not read Redis's memory"),
                        }
                        // A node asked to restart that is back lets its kind
                        // go, so the next may be restarted (C3b).
                        match fcp_cluster::settings::finish_restarts(s, &live).await {
                            Ok(done) => {
                                for d in done {
                                    info!(service_id = %d.node, kind = %d.kind, "A requested restart finished");
                                }
                            }
                            Err(e) => warn!(error = %e, "Could not look at the restarts asked for"),
                        }
                    }
                    // Nothing is said down while the beacons cannot be read.
                    Err(e) => self.swept(Err(e.to_string())),
                }
                let now = SystemTime::now();
                if now
                    .duration_since(last_forget)
                    .is_ok_and(|d| d >= Duration::from_secs(3600))
                {
                    last_forget = now;
                    match self
                        .store
                        .forget_service_instances_down_before(now - forget_after())
                        .await
                    {
                        Ok(0) => {}
                        Ok(n) => info!(forgotten = n, "Forgot services long down"),
                        Err(e) => warn!(error = %e, "Could not forget services long down"),
                    }
                }
            }
        })
    }
}

/// `used_memory` and `maxmemory` from `INFO memory`.
async fn redis_memory(storage: &fcp_storage_redis::RedisStorage) -> anyhow::Result<(u64, u64)> {
    let mut conn = storage.connection();
    let info: String = redis::cmd("INFO")
        .arg("memory")
        .query_async(&mut conn)
        .await?;
    Ok(parse_memory(&info))
}

fn parse_memory(info: &str) -> (u64, u64) {
    let field = |name: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    (field("used_memory"), field("maxmemory"))
}

/// Take or keep the sweep's lock; whether this admin holds it.
async fn hold_lock(
    storage: &fcp_storage_redis::RedisStorage,
    node_id: &str,
) -> anyhow::Result<bool> {
    let key = storage.key("services:sweep");
    let mut conn = storage.connection();
    let taken: Option<String> = redis::cmd("SET")
        .arg(&key)
        .arg(node_id)
        .arg("NX")
        .arg("EX")
        .arg(LOCK_SECS)
        .query_async(&mut conn)
        .await?;
    if taken.is_some() {
        return Ok(true);
    }
    let holder: Option<String> = redis::cmd("GET").arg(&key).query_async(&mut conn).await?;
    if holder.as_deref() == Some(node_id) {
        let _: () = redis::cmd("EXPIRE")
            .arg(&key)
            .arg(LOCK_SECS)
            .query_async(&mut conn)
            .await?;
        return Ok(true);
    }
    Ok(false)
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

// ── The API ───────────────────────────────────────────────────────────

/// One check, as the page shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceCheckView {
    pub name: String,
    pub required: bool,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When it came to its current answer.
    #[serde(with = "fcp_api_core::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub since: SystemTime,
}

/// One service.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceView {
    pub id: String,
    /// The SNMP engine its own traps come from, in hex (`docs/SNMP.md`
    /// §2.5): a v3 manager configures the user for it.
    pub snmp_engine_id: String,
    /// The site it runs at; null for the platform's own.
    pub site_id: Option<String>,
    pub site_name: Option<String>,
    pub kind: String,
    pub host: String,
    pub version: String,
    /// `serving`, `degraded`, `draining`, `restarting` (draining to restart,
    /// as the admin asked), `stopping`, `down` (its beacon
    /// went), `stopped` (it said it was stopping), or `unknown` (Redis, or
    /// the site's link, cannot be read now).
    pub state: String,
    #[serde(with = "fcp_api_core::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub first_seen: SystemTime,
    #[serde(with = "fcp_api_core::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub last_seen: SystemTime,
    #[serde(with = "fcp_api_core::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub down_since: Option<SystemTime>,
    /// When the process started, from its last beacon.
    #[serde(with = "fcp_api_core::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub started_at: Option<SystemTime>,
    pub region: Option<String>,
    /// Also a cluster member.
    pub member: bool,
    pub http_address: Option<String>,
    pub sip_address: Option<String>,
    pub public_url: Option<String>,
    pub checks: Vec<ServiceCheckView>,
    pub load: BTreeMap<String, u64>,
    /// The filesystems it writes to (`docs/STORAGE_MONITORING.md` T1).
    pub disks: Vec<fcp_core::service_health::DiskUsage>,
    /// What its process uses, from its last beacon (`docs/SNMP.md` §2.4).
    pub process: Option<fcp_core::service_health::ProcessUsage>,
    /// The certificates it presents or signs with, and when each ends.
    pub certificates: Vec<fcp_core::service_health::CertificateInfo>,
    /// What it runs on of the settings store, in brief
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C3b); none for a process
    /// still on its file alone. `GET /system/settings/nodes/{id}` has it
    /// in full.
    pub settings: Option<ServiceSettingsBrief>,
    /// Asked to drain and restart, and not yet back.
    pub restarting: bool,
}

/// A node's settings, in brief.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceSettingsBrief {
    /// The store's version it applied.
    pub version: i64,
    /// `admin`, `last_known_good` or `bootstrap_only`.
    pub source: String,
    /// Its version is older than the store's.
    pub behind: bool,
    /// Restart-only keys waiting for its next start.
    pub pending_restart: Vec<String>,
    /// How many keys its file still sets that the store holds.
    pub drift: u64,
    /// How many keys its environment or command line pins.
    pub pins: u64,
    /// The last thing that went wrong fetching or applying.
    pub error: Option<String>,
}

impl ServiceSettingsBrief {
    pub fn of(
        status: &fcp_core::service_health::SettingsStatus,
        store_version: Option<i64>,
    ) -> Self {
        Self {
            version: status.version,
            source: status.source.clone(),
            behind: store_version.is_some_and(|v| status.version < v),
            pending_restart: status.pending_restart.clone(),
            drift: status.drift.len() as u64,
            pins: status.pins.len() as u64,
            error: status.error.clone(),
        }
    }
}

/// Every service in one number each, for the dashboard.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServicesSummary {
    pub total: u64,
    /// Serving.
    pub serving: u64,
    /// Degraded or draining.
    pub attention: u64,
    /// Down or stopped.
    pub down: u64,
    pub unknown: u64,
    /// Whether this admin can read the platform's Redis now.
    pub redis_reachable: bool,
    /// Why it cannot, when it cannot.
    pub redis_error: Option<String>,
    /// When the beacons were last read.
    #[serde(with = "fcp_api_core::time::rfc3339_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub read_at: Option<SystemTime>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct ServicesQuery {
    /// Only this kind (`voicemail`, …).
    pub kind: Option<String>,
    /// Only this state (`down`, `degraded`, …).
    pub state: Option<String>,
    /// Only this site's; `platform` for the platform's own.
    pub site_id: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct ServiceQuery {
    /// The site the service runs at; absent for the platform's own.
    pub site_id: Option<String>,
}

/// What the routes need.
#[derive(Clone)]
pub struct ServicesApiState {
    pub registry: Option<Arc<ServiceRegistry>>,
    pub storage: Arc<fcp_core::DynStorage>,
}

/// The platform's services routes, under `/api/v1`.
pub fn services_router<S>(state: ServicesApiState) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/system/services", get(list_services))
        .route("/system/services/summary", get(summary))
        .route(
            "/system/services/:id",
            get(get_service).delete(forget_service),
        )
        // docs/STORAGE_MONITORING.md T1.
        .route("/system/storage/disks", get(storage_disks))
        .route(
            "/system/storage/levels",
            get(get_storage_levels).put(put_storage_levels),
        )
        .route("/system/storage/database", get(storage_database))
        .route("/system/storage/sites", get(storage_sites))
        .layer(Extension(state))
}

fn registry(state: &ServicesApiState) -> Result<&Arc<ServiceRegistry>, ApiError> {
    state.registry.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "Services are not kept here: add [cluster] redis_url to the admin's configuration"
                .to_string(),
        )
    })
}

/// Every service as the page shows it.
async fn views(state: &ServicesApiState) -> Result<Vec<ServiceView>, ApiError> {
    use fcp_core::SiteStore;
    let registry = registry(state)?;
    let instances = registry
        .store
        .list_service_instances()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read services: {e}")))?;
    let sites: HashMap<String, (String, bool)> = state
        .storage
        .list_all_sites()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read sites: {e}")))?
        .into_iter()
        .map(|s| (s.id.to_string(), (s.name, s.link_up)))
        .collect();
    let platform_unknown = registry.redis_unreadable();
    let store_version = match state.storage.settings_store() {
        Some(store) => store.settings_version().await.ok(),
        None => None,
    };
    Ok(instances
        .into_iter()
        .map(|i| {
            let site = i.site_id.as_ref().and_then(|id| sites.get(id));
            let unknown = match &i.site_id {
                None => platform_unknown,
                Some(_) => !site.is_some_and(|(_, up)| *up),
            };
            // A site's nodes take their site's store, not this one's.
            let version = if i.site_id.is_none() {
                store_version
            } else {
                None
            };
            view(i, site.map(|(name, _)| name.clone()), unknown, version)
        })
        .collect())
}

fn view(
    i: ServiceInstance,
    site_name: Option<String>,
    unknown: bool,
    store_version: Option<i64>,
) -> ServiceView {
    let record: Option<ServiceRecord> = serde_json::from_value(i.last.clone()).ok();
    let state = if !i.up {
        if i.stopped { "stopped" } else { "down" }.to_string()
    } else if unknown {
        "unknown".to_string()
    } else {
        record
            .as_ref()
            .and_then(|r| serde_json::to_value(r.state).ok())
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string())
    };
    ServiceView {
        snmp_engine_id: hex::encode(fcp_snmp::engine_id_text(&i.id)),
        id: i.id,
        site_id: i.site_id,
        site_name,
        kind: i.kind,
        host: i.host,
        version: i.version,
        state,
        first_seen: i.first_seen,
        last_seen: i.last_seen,
        down_since: i.down_since,
        started_at: record.as_ref().map(|r| at(r.started_at)),
        region: record.as_ref().and_then(|r| r.region.clone()),
        member: record.as_ref().is_some_and(|r| r.member),
        http_address: record.as_ref().and_then(|r| r.http_address.clone()),
        sip_address: record.as_ref().and_then(|r| r.sip_address.clone()),
        public_url: record.as_ref().and_then(|r| r.public_url.clone()),
        checks: record
            .as_ref()
            .map(|r| {
                r.checks
                    .iter()
                    .map(|c| ServiceCheckView {
                        name: c.name.clone(),
                        required: c.required,
                        ok: c.ok,
                        error: c.error.clone(),
                        since: at(c.since),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        disks: record.as_ref().map(|r| r.disks.clone()).unwrap_or_default(),
        process: record.as_ref().and_then(|r| r.process.clone()),
        certificates: record
            .as_ref()
            .map(|r| r.certificates.clone())
            .unwrap_or_default(),
        settings: record
            .as_ref()
            .and_then(|r| r.settings.as_ref())
            .map(|s| ServiceSettingsBrief::of(s, store_version)),
        // Its last word until a new process writes its own: gone and not
        // back is still restarting.
        restarting: record.as_ref().is_some_and(|r| r.restarting),
        load: record.map(|r| r.load).unwrap_or_default(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/system/services",
    tag = "services",
    operation_id = "services_list",
    params(ServicesQuery, PageQuery),
    responses(
        (status = 200, description = "Every service the platform has seen, its own and its sites'", body = Page<ServiceView>),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn list_services(
    Extension(state): Extension<ServicesApiState>,
    Query(filter): Query<ServicesQuery>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<ServiceView>>, ApiError> {
    let all = views(&state).await?;
    let kept: Vec<ServiceView> = all
        .into_iter()
        .filter(|v| filter.kind.as_ref().is_none_or(|k| &v.kind == k))
        .filter(|v| filter.state.as_ref().is_none_or(|s| &v.state == s))
        .filter(|v| match filter.site_id.as_deref() {
            None => true,
            Some("platform") => v.site_id.is_none(),
            Some(site) => v.site_id.as_deref() == Some(site),
        })
        .collect();
    Ok(Json(fcp_api_core::page::paginate(
        kept,
        &page,
        Order::Ascending,
        |v| format!("{}/{}", v.site_id.as_deref().unwrap_or(""), v.id),
    )?))
}

#[utoipa::path(
    get,
    path = "/api/v1/system/services/summary",
    tag = "services",
    operation_id = "services_summary",
    responses(
        (status = 200, description = "Every service in one number each", body = ServicesSummary),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn summary(
    Extension(state): Extension<ServicesApiState>,
) -> Result<Json<ServicesSummary>, ApiError> {
    let all = views(&state).await?;
    let sweep = registry(&state)?.sweep_state();
    let count = |states: &[&str]| {
        all.iter()
            .filter(|v| states.contains(&v.state.as_str()))
            .count() as u64
    };
    Ok(Json(ServicesSummary {
        total: all.len() as u64,
        serving: count(&["serving"]),
        attention: count(&["degraded", "draining", "stopping", "restarting"]),
        down: count(&["down", "stopped"]),
        unknown: count(&["unknown"]),
        redis_reachable: sweep.error.is_none() && sweep.read_at.is_some(),
        redis_error: sweep.error,
        read_at: sweep.read_at,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/system/services/{id}",
    tag = "services",
    operation_id = "services_get",
    params(("id" = String, Path, description = "The service's id"), ServiceQuery),
    responses(
        (status = 200, description = "One service", body = ServiceView),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn get_service(
    Extension(state): Extension<ServicesApiState>,
    Path(id): Path<String>,
    Query(q): Query<ServiceQuery>,
) -> Result<Json<ServiceView>, ApiError> {
    views(&state)
        .await?
        .into_iter()
        .find(|v| v.id == id && v.site_id == q.site_id)
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("No service {id}")))
}

#[utoipa::path(
    delete,
    path = "/api/v1/system/services/{id}",
    tag = "services",
    operation_id = "services_forget",
    params(("id" = String, Path, description = "The service's id"), ServiceQuery),
    responses(
        (status = 204, description = "Forgotten"),
        (status = "default", description = "An error; 409 for a service that is up", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn forget_service(
    Extension(state): Extension<ServicesApiState>,
    Path(id): Path<String>,
    Query(q): Query<ServiceQuery>,
) -> Result<StatusCode, ApiError> {
    let registry = registry(&state)?;
    let known = registry
        .store
        .list_service_instances()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read services: {e}")))?;
    let Some(found) = known.iter().find(|i| i.id == id && i.site_id == q.site_id) else {
        return Err(ApiError::NotFound(format!("No service {id}")));
    };
    if found.up {
        return Err(ApiError::Conflict(format!(
            "{id} is up; only a service that is down can be forgotten"
        )));
    }
    registry
        .store
        .delete_service_instance(q.site_id.as_deref(), &id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to forget {id}: {e}")))?;
    info!(service_id = %id, site_id = ?q.site_id, "A service was forgotten");
    Ok(StatusCode::NO_CONTENT)
}

/// The services routes' part of the contract (`crate::api_docs`).
#[derive(utoipa::OpenApi)]
#[openapi(paths(
    list_services,
    summary,
    get_service,
    forget_service,
    storage_disks,
    get_storage_levels,
    put_storage_levels,
    storage_database,
    storage_sites
))]
pub struct ServicesDoc;

// ── Metrics ───────────────────────────────────────────────────────────

#[async_trait::async_trait]
impl fcp_api_core::MetricsSource for ServiceRegistry {
    async fn render(&self) -> String {
        let Ok(instances) = self.store.list_service_instances().await else {
            return String::new();
        };
        let mut out = String::new();
        out.push_str("# HELP fcp_service_up A service's beacon is there (1) or not (0)\n");
        out.push_str("# TYPE fcp_service_up gauge\n");
        for i in &instances {
            out.push_str(&format!(
                "fcp_service_up{{id=\"{}\",kind=\"{}\",site=\"{}\"}} {}\n",
                label(&i.id),
                label(&i.kind),
                label(i.site_id.as_deref().unwrap_or("")),
                u8::from(i.up)
            ));
        }
        out.push_str(
            "# HELP fcp_service_check_failing A service's check is failing (1) or not (0)\n",
        );
        out.push_str("# TYPE fcp_service_check_failing gauge\n");
        for i in instances.iter().filter(|i| i.up) {
            let Ok(record) = serde_json::from_value::<ServiceRecord>(i.last.clone()) else {
                continue;
            };
            for c in &record.checks {
                out.push_str(&format!(
                    "fcp_service_check_failing{{id=\"{}\",kind=\"{}\",site=\"{}\",check=\"{}\"}} {}\n",
                    label(&i.id),
                    label(&i.kind),
                    label(i.site_id.as_deref().unwrap_or("")),
                    label(&c.name),
                    u8::from(!c.ok)
                ));
            }
        }
        out.push_str(
            "# HELP fcp_kek_ok A service can use its key-encryption key (1) or not (0) (docs/KEY_MANAGEMENT.md)\n",
        );
        out.push_str("# TYPE fcp_kek_ok gauge\n");
        for i in instances.iter().filter(|i| i.up) {
            let Ok(record) = serde_json::from_value::<ServiceRecord>(i.last.clone()) else {
                continue;
            };
            if let Some(c) = record.checks.iter().find(|c| c.name == "kek") {
                out.push_str(&format!(
                    "fcp_kek_ok{{id=\"{}\",kind=\"{}\",site=\"{}\"}} {}\n",
                    label(&i.id),
                    label(&i.kind),
                    label(i.site_id.as_deref().unwrap_or("")),
                    u8::from(c.ok)
                ));
            }
        }
        out.push_str(
            "# HELP fcp_settings_restart_pending Settings a node waits for a restart to take, by count (docs/CONFIGURATION_IN_DATABASE.md §2.6)\n",
        );
        out.push_str("# TYPE fcp_settings_restart_pending gauge\n");
        let with_settings: Vec<(&ServiceInstance, fcp_core::service_health::SettingsStatus)> =
            instances
                .iter()
                .filter(|i| i.up)
                .filter_map(|i| {
                    serde_json::from_value::<ServiceRecord>(i.last.clone())
                        .ok()
                        .and_then(|r| r.settings)
                        .map(|s| (i, s))
                })
                .collect();
        for (i, s) in &with_settings {
            out.push_str(&format!(
                "fcp_settings_restart_pending{{service=\"{}\",node=\"{}\",site=\"{}\"}} {}\n",
                label(&i.kind),
                label(&i.id),
                label(i.site_id.as_deref().unwrap_or("")),
                s.pending_restart.len()
            ));
        }
        out.push_str(
            "# HELP fcp_settings_drift Keys a node's file still sets that the settings store holds, by count\n",
        );
        out.push_str("# TYPE fcp_settings_drift gauge\n");
        for (i, s) in &with_settings {
            out.push_str(&format!(
                "fcp_settings_drift{{service=\"{}\",node=\"{}\",site=\"{}\"}} {}\n",
                label(&i.kind),
                label(&i.id),
                label(i.site_id.as_deref().unwrap_or("")),
                s.drift.len()
            ));
        }
        out.push_str(
            "# HELP fcp_disk_bytes A filesystem a service writes to, by node and mount (docs/STORAGE_MONITORING.md)\n",
        );
        out.push_str("# TYPE fcp_disk_bytes gauge\n");
        for d in disks_of(&instances) {
            for (kind, value) in [
                ("total", d.total_bytes),
                ("used", d.used_bytes),
                ("free", d.free_bytes),
            ] {
                out.push_str(&format!(
                    "fcp_disk_bytes{{host=\"{}\",site=\"{}\",mount=\"{}\",kind=\"{kind}\"}} {value}\n",
                    label(&d.host),
                    label(d.site_id.as_deref().unwrap_or("")),
                    label(d.mount.as_deref().unwrap_or("")),
                ));
            }
        }
        out
    }
}

/// A Prometheus label value, escaped.
fn label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

// ── Storage (docs/STORAGE_MONITORING.md T1) ─────────────────────────────────

/// One filesystem on one host, with every service that writes to it.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DiskView {
    /// `<site>/<host>/<device>`.
    pub id: String,
    pub site_id: Option<String>,
    pub host: String,
    pub mount: Option<String>,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub used_percent: u64,
    pub free_inodes: Option<u64>,
    pub level: fcp_core::service_health::DiskLevel,
    /// The services writing to it, by id.
    pub services: Vec<String>,
    /// Their directories on it, `key=path`.
    pub dirs: Vec<String>,
}

/// Every running service's disks, one per (site, host, device).
fn disks_of(instances: &[ServiceInstance]) -> Vec<DiskView> {
    let levels = fcp_core::service_health::StorageLevels::default();
    let mut out: BTreeMap<String, DiskView> = BTreeMap::new();
    for i in instances.iter().filter(|i| i.up) {
        let Ok(record) = serde_json::from_value::<ServiceRecord>(i.last.clone()) else {
            continue;
        };
        for d in &record.disks {
            let id = format!(
                "{}/{}/{}",
                i.site_id.as_deref().unwrap_or(""),
                record.host,
                d.device
            );
            let view = out.entry(id.clone()).or_insert_with(|| DiskView {
                id,
                site_id: i.site_id.clone(),
                host: record.host.clone(),
                mount: d.mount.clone(),
                total_bytes: d.total_bytes,
                used_bytes: d.used_bytes,
                free_bytes: d.free_bytes,
                used_percent: d.used_percent(),
                free_inodes: d.free_inodes,
                level: levels.level(d),
                services: Vec::new(),
                dirs: Vec::new(),
            });
            if !view.services.contains(&i.id) {
                view.services.push(i.id.clone());
            }
            for dir in &d.dirs {
                if !view.dirs.contains(dir) {
                    view.dirs.push(dir.clone());
                }
            }
        }
    }
    out.into_values().collect()
}

impl ServiceRegistry {
    /// Every disk against the stored levels: a rise past warning or
    /// critical told once as `system.storage_low`, a fall back below
    /// warning once as `system.storage_recovered`.
    pub async fn watch_storage(&self) -> anyhow::Result<Vec<DiskView>> {
        use fcp_core::service_health::DiskLevel;
        let levels = self.store.storage_levels().await?;
        let instances = self.store.list_service_instances().await?;
        let mut disks = disks_of(&instances);
        for d in &mut disks {
            let usage = fcp_core::service_health::DiskUsage {
                mount: d.mount.clone(),
                device: 0,
                total_bytes: d.total_bytes,
                used_bytes: d.used_bytes,
                free_bytes: d.free_bytes,
                free_inodes: d.free_inodes,
                dirs: Vec::new(),
            };
            d.level = levels.level(&usage);
            let told = self
                .store
                .storage_noticed(&d.id)
                .await?
                .unwrap_or(DiskLevel::Ok);
            if d.level == told {
                continue;
            }
            let service_id = d.services.first().cloned().unwrap_or_default();
            if d.level > told {
                warn!(disk = %d.id, mount = ?d.mount, level = ?d.level, used = d.used_percent, "Storage: a disk is filling");
                let _ = self
                    .events
                    .publish(PlatformEvent::System(SystemEvent::StorageLow {
                        service_id,
                        host: d.host.clone(),
                        site_id: d.site_id.clone(),
                        mount: d.mount.clone(),
                        level: if d.level == DiskLevel::Critical {
                            "critical"
                        } else {
                            "warning"
                        }
                        .to_string(),
                        used_percent: d.used_percent,
                        free_bytes: d.free_bytes,
                        timestamp: SystemTime::now(),
                    }))
                    .await;
            } else if d.level == DiskLevel::Ok {
                info!(disk = %d.id, "Storage: a disk is back below the warning level");
                let _ = self
                    .events
                    .publish(PlatformEvent::System(SystemEvent::StorageRecovered {
                        service_id,
                        host: d.host.clone(),
                        site_id: d.site_id.clone(),
                        mount: d.mount.clone(),
                        used_percent: d.used_percent,
                        free_bytes: d.free_bytes,
                        timestamp: SystemTime::now(),
                    }))
                    .await;
            }
            self.store.note_storage(&d.id, d.level).await?;
        }
        Ok(disks)
    }

    /// The database's size and largest tables, kept 90 days (T2).
    pub async fn sample_database(&self) -> anyhow::Result<()> {
        let Some(sample) = self.store.database_size(LARGEST_TABLES).await? else {
            return Ok(());
        };
        let keep = sample.at.saturating_sub(90 * 86_400);
        self.store.record_database_size(&sample, keep).await
    }

    /// Watch the disks once a minute.
    pub fn spawn_storage_watch(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            let mut sampled = SystemTime::UNIX_EPOCH;
            loop {
                tick.tick().await;
                if let Err(e) = self.watch_storage().await {
                    warn!(error = %e, "Storage: the disks were not watched this round");
                }
                // The database, hourly (T2).
                if sampled.elapsed().unwrap_or_default() >= Duration::from_secs(3600) {
                    match self.sample_database().await {
                        Ok(()) => sampled = SystemTime::now(),
                        Err(e) => warn!(error = %e, "Storage: the database was not sampled"),
                    }
                }
            }
        })
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/system/storage/disks",
    tag = "storage",
    operation_id = "storage_disks",
    params(PageQuery),
    responses(
        (status = 200, description = "Every node's and site's disks, by host and filesystem", body = Page<DiskView>),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn storage_disks(
    Extension(state): Extension<ServicesApiState>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<DiskView>>, ApiError> {
    let registry = registry(&state)?;
    let levels = registry
        .store
        .storage_levels()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let instances = registry
        .store
        .list_service_instances()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let disks: Vec<DiskView> = disks_of(&instances)
        .into_iter()
        .map(|mut d| {
            d.level = levels.level(&fcp_core::service_health::DiskUsage {
                mount: None,
                device: 0,
                total_bytes: d.total_bytes,
                used_bytes: d.used_bytes,
                free_bytes: d.free_bytes,
                free_inodes: None,
                dirs: Vec::new(),
            });
            d
        })
        .collect();
    Ok(Json(fcp_api_core::page::paginate(
        disks,
        &page,
        Order::Ascending,
        |d| d.id.clone(),
    )?))
}

#[utoipa::path(
    get,
    path = "/api/v1/system/storage/levels",
    tag = "storage",
    operation_id = "storage_get_levels",
    responses(
        (status = 200, description = "When a disk is a warning and when critical", body = fcp_core::service_health::StorageLevels),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn get_storage_levels(
    Extension(state): Extension<ServicesApiState>,
) -> Result<Json<fcp_core::service_health::StorageLevels>, ApiError> {
    registry(&state)?
        .store
        .storage_levels()
        .await
        .map(Json)
        .map_err(|e| ApiError::Internal(e.to_string()))
}

#[utoipa::path(
    put,
    path = "/api/v1/system/storage/levels",
    tag = "storage",
    operation_id = "storage_put_levels",
    request_body = fcp_core::service_health::StorageLevels,
    responses(
        (status = 200, description = "Kept", body = fcp_core::service_health::StorageLevels),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn put_storage_levels(
    Extension(state): Extension<ServicesApiState>,
    Json(levels): Json<fcp_core::service_health::StorageLevels>,
) -> Result<Json<fcp_core::service_health::StorageLevels>, ApiError> {
    levels.validate().map_err(ApiError::BadRequest)?;
    registry(&state)?
        .store
        .put_storage_levels(&levels)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(levels))
}

#[cfg(test)]
mod storage_tests {
    use super::*;
    use fcp_core::service_health::{DiskLevel, DiskUsage};
    use std::sync::Mutex;

    /// Instances and notices in memory.
    #[derive(Default)]
    struct Mem {
        instances: Mutex<Vec<ServiceInstance>>,
        notices: Mutex<HashMap<String, DiskLevel>>,
    }

    #[async_trait::async_trait]
    impl ServiceInstanceStore for Mem {
        async fn list_service_instances(&self) -> anyhow::Result<Vec<ServiceInstance>> {
            Ok(self.instances.lock().unwrap().clone())
        }
        async fn put_service_instance(&self, i: &ServiceInstance) -> anyhow::Result<()> {
            let mut all = self.instances.lock().unwrap();
            all.retain(|x| !(x.id == i.id && x.site_id == i.site_id));
            all.push(i.clone());
            Ok(())
        }
        async fn delete_service_instance(&self, _: Option<&str>, _: &str) -> anyhow::Result<bool> {
            Ok(false)
        }
        async fn forget_service_instances_down_before(&self, _: SystemTime) -> anyhow::Result<u64> {
            Ok(0)
        }
        async fn storage_noticed(&self, disk: &str) -> anyhow::Result<Option<DiskLevel>> {
            Ok(self.notices.lock().unwrap().get(disk).copied())
        }
        async fn note_storage(&self, disk: &str, level: DiskLevel) -> anyhow::Result<()> {
            self.notices.lock().unwrap().insert(disk.to_string(), level);
            Ok(())
        }
    }

    /// What was published.
    #[derive(Default)]
    struct Told(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl EventPublisher for Told {
        async fn publish(&self, event: PlatformEvent) -> anyhow::Result<()> {
            self.0
                .lock()
                .unwrap()
                .push(event.event_type_name().to_string());
            Ok(())
        }
    }

    fn with_disk(store: &Mem, id: &str, used_gb: u64, free_gb: u64) {
        let g = 1024 * 1024 * 1024;
        let record = ServiceRecord {
            id: id.into(),
            kind: "call_manager".into(),
            host: "docker-01".into(),
            version: "1".into(),
            started_at: 0,
            region: None,
            member: false,
            http_address: None,
            sip_address: None,
            public_url: None,
            state: ServiceState::Serving,
            checks: vec![],
            load: BTreeMap::new(),
            disks: vec![DiskUsage {
                mount: Some("/app/data".into()),
                device: 2049,
                total_bytes: (used_gb + free_gb) * g,
                used_bytes: used_gb * g,
                free_bytes: free_gb * g,
                free_inodes: None,
                dirs: vec!["recording_dir=/app/data/recordings".into()],
            }],
            process: None,
            certificates: Vec::new(),
            beat_at: 0,
            settings: None,
            restarting: false,
        };
        let now = SystemTime::now();
        let i = ServiceInstance {
            id: id.into(),
            site_id: None,
            kind: "call_manager".into(),
            host: "docker-01".into(),
            version: "1".into(),
            first_seen: now,
            last_seen: now,
            up: true,
            down_since: None,
            stopped: false,
            last: serde_json::to_value(&record).unwrap(),
        };
        let mut all = store.instances.lock().unwrap();
        all.retain(|x| x.id != id);
        all.push(i);
    }

    #[tokio::test]
    async fn a_filling_disk_is_told_once_per_rise_and_once_when_it_recovers() {
        let store = Arc::new(Mem::default());
        let told = Arc::new(Told::default());
        let registry = ServiceRegistry::new(
            Arc::clone(&store) as Arc<dyn ServiceInstanceStore>,
            Arc::clone(&told) as Arc<dyn EventPublisher>,
        );
        // Two services on one disk: one disk.
        with_disk(&store, "cm-1", 50, 450);
        with_disk(&store, "vm-1", 50, 450);
        let disks = registry.watch_storage().await.unwrap();
        assert_eq!(disks.len(), 1, "{disks:?}");
        assert_eq!(disks[0].services.len(), 2);
        assert!(told.0.lock().unwrap().is_empty());

        // 82 %: a warning, said once.
        with_disk(&store, "cm-1", 410, 90);
        with_disk(&store, "vm-1", 410, 90);
        registry.watch_storage().await.unwrap();
        registry.watch_storage().await.unwrap();
        assert_eq!(*told.0.lock().unwrap(), vec!["system.storage_low"]);
        // 95 %: critical, said again.
        with_disk(&store, "cm-1", 475, 25);
        with_disk(&store, "vm-1", 475, 25);
        let disks = registry.watch_storage().await.unwrap();
        assert_eq!(disks[0].level, DiskLevel::Critical);
        assert_eq!(told.0.lock().unwrap().len(), 2);
        // Space freed: recovered, once.
        with_disk(&store, "cm-1", 50, 450);
        with_disk(&store, "vm-1", 50, 450);
        registry.watch_storage().await.unwrap();
        registry.watch_storage().await.unwrap();
        assert_eq!(
            *told.0.lock().unwrap(),
            vec![
                "system.storage_low",
                "system.storage_low",
                "system.storage_recovered"
            ]
        );
    }

    fn beat(id: &str, kek: Option<Result<(), &str>>) -> ServiceRecord {
        use fcp_core::service_health::CheckResult;
        ServiceRecord {
            id: id.into(),
            kind: "call_manager".into(),
            host: "docker-01".into(),
            version: "1".into(),
            started_at: 0,
            region: None,
            member: false,
            http_address: None,
            sip_address: None,
            public_url: None,
            state: ServiceState::Serving,
            checks: kek
                .map(|k| CheckResult {
                    name: "kek".into(),
                    required: false,
                    ok: k.is_ok(),
                    error: k.err().map(String::from),
                    since: 0,
                })
                .into_iter()
                .collect(),
            load: BTreeMap::new(),
            disks: vec![],
            process: None,
            certificates: Vec::new(),
            beat_at: 0,
            settings: None,
            restarting: false,
        }
    }

    #[test]
    fn redis_memory_is_read_from_info() {
        let info = "# Memory\r\nused_memory:1048576\r\nused_memory_human:1.00M\r\nmaxmemory:4194304\r\nmaxmemory_human:4.00M\r\n";
        assert_eq!(super::parse_memory(info), (1_048_576, 4_194_304));
        assert_eq!(super::parse_memory("used_memory:5\r\n"), (5, 0));
    }

    #[tokio::test]
    async fn a_check_that_fails_is_told_once_and_once_when_it_passes() {
        let store = Arc::new(Mem::default());
        let told = Arc::new(Told::default());
        let registry = ServiceRegistry::new(
            Arc::clone(&store) as Arc<dyn ServiceInstanceStore>,
            Arc::clone(&told) as Arc<dyn EventPublisher>,
        );
        let events = || {
            told.0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.starts_with("system.check"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let check = |name: &str, required: bool, ok: bool| fcp_core::service_health::CheckResult {
            name: name.into(),
            required,
            ok,
            error: (!ok).then(|| format!("{name} refused")),
            since: 0,
        };
        let with = |checks: Vec<fcp_core::service_health::CheckResult>| {
            let mut r = beat("cm-1", None);
            r.checks = checks;
            r
        };
        // Passing: nothing. Redis, the disks and the KEK are said by
        // events of their own, failing or not.
        registry
            .observe(None, &[with(vec![check("database", true, true)])])
            .await
            .unwrap();
        registry
            .observe(
                None,
                &[with(vec![
                    check("database", true, true),
                    check("redis", true, false),
                    check("disk", false, false),
                ])],
            )
            .await
            .unwrap();
        assert!(events().is_empty());

        // The database fails, beat after beat: said once.
        for _ in 0..3 {
            registry
                .observe(
                    None,
                    &[with(vec![
                        check("database", true, false),
                        check("tts", false, true),
                    ])],
                )
                .await
                .unwrap();
        }
        assert_eq!(events(), vec!["system.check_failed"]);
        // And passes again, with another failing: one of each.
        registry
            .observe(
                None,
                &[with(vec![
                    check("database", true, true),
                    check("tts", false, false),
                ])],
            )
            .await
            .unwrap();
        let mut said = events();
        said.sort();
        assert_eq!(
            said,
            vec![
                "system.check_failed",
                "system.check_failed",
                "system.check_recovered"
            ]
        );
    }

    #[test]
    fn check_changes_name_what_failed_and_why() {
        let mut now = beat("cm-1", None);
        now.checks = vec![fcp_core::service_health::CheckResult {
            name: "events".into(),
            required: false,
            ok: false,
            error: Some("connection refused".into()),
            since: 0,
        }];
        // A first record already failing is a change.
        assert_eq!(
            check_changes(None, &now),
            vec![CheckChange::Failed {
                check: "events".into(),
                required: false,
                error: "connection refused".into(),
            }]
        );
        let before = serde_json::to_value(&now).unwrap();
        assert!(check_changes(Some(&before), &now).is_empty());
        now.checks[0].ok = true;
        assert_eq!(
            check_changes(Some(&before), &now),
            vec![CheckChange::Recovered {
                check: "events".into()
            }]
        );
    }

    #[tokio::test]
    async fn a_kek_that_stops_answering_is_told_once_and_once_when_it_answers() {
        let store = Arc::new(Mem::default());
        let told = Arc::new(Told::default());
        let registry = ServiceRegistry::new(
            Arc::clone(&store) as Arc<dyn ServiceInstanceStore>,
            Arc::clone(&told) as Arc<dyn EventPublisher>,
        );
        let events = || {
            told.0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.starts_with("system.kek"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let refused =
            "gcp-kms:projects/p/locations/l/keyRings/r/cryptoKeys/k: Encrypt: PERMISSION_DENIED";

        // Answering, and a service with no encryption: nothing.
        registry
            .observe(None, &[beat("cm-1", Some(Ok(()))), beat("plain", None)])
            .await
            .unwrap();
        registry
            .observe(None, &[beat("cm-1", Some(Ok(()))), beat("plain", None)])
            .await
            .unwrap();
        assert!(events().is_empty());

        // It stops answering: said once, however many beats.
        for _ in 0..3 {
            registry
                .observe(None, &[beat("cm-1", Some(Err(refused)))])
                .await
                .unwrap();
        }
        assert_eq!(events(), vec!["system.kek_unreachable"]);

        // It answers again: said once.
        for _ in 0..3 {
            registry
                .observe(None, &[beat("cm-1", Some(Ok(())))])
                .await
                .unwrap();
        }
        assert_eq!(
            events(),
            vec!["system.kek_unreachable", "system.kek_recovered"]
        );

        // A service seen first already failing is said, and a site's
        // service is kept apart from the platform's of the same id.
        registry
            .observe(Some("site-1"), &[beat("cm-1", Some(Err(refused)))])
            .await
            .unwrap();
        assert_eq!(events().len(), 3);

        // The metric follows the last record.
        let metrics = fcp_api_core::MetricsSource::render(&registry).await;
        assert!(
            metrics.contains("fcp_kek_ok{id=\"cm-1\",kind=\"call_manager\",site=\"\"} 1"),
            "{metrics}"
        );
        assert!(!metrics.contains("fcp_kek_ok{id=\"plain\""), "{metrics}");
    }
}

/// Tables listed with the database's size.
const LARGEST_TABLES: usize = 20;

/// The database now, and how it has grown (T2).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DatabaseView {
    /// When measured, RFC 3339.
    pub at: String,
    pub size_bytes: u64,
    pub tables: Vec<fcp_core::service_health::TableSize>,
    /// Hourly samples over the last 90 days, oldest first.
    pub samples: Vec<DatabaseSample>,
    /// Bytes a day, over the samples of the last week; none without two.
    pub growth_bytes_per_day: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DatabaseSample {
    /// RFC 3339.
    pub at: String,
    pub size_bytes: u64,
}

#[utoipa::path(
    get,
    path = "/api/v1/system/storage/database",
    tag = "storage",
    operation_id = "storage_database",
    responses(
        (status = 200, description = "The database's size, largest tables and growth", body = DatabaseView),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn storage_database(
    Extension(state): Extension<ServicesApiState>,
) -> Result<Json<DatabaseView>, ApiError> {
    let registry = registry(&state)?;
    let internal = |e: anyhow::Error| ApiError::Internal(e.to_string());
    let now = registry
        .store
        .database_size(LARGEST_TABLES)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::ServiceUnavailable("This store cannot tell its size".into()))?;
    let samples = registry
        .store
        .database_sizes_since(now.at.saturating_sub(90 * 86_400))
        .await
        .map_err(internal)?;
    let week: Vec<&(u64, u64)> = samples
        .iter()
        .filter(|(at, _)| *at + 7 * 86_400 >= now.at)
        .collect();
    let growth_bytes_per_day = match (week.first(), week.last()) {
        (Some((a, sa)), Some((b, sb))) if b > a => {
            Some(((*sb as i128 - *sa as i128) * 86_400 / (*b - *a) as i128) as i64)
        }
        _ => None,
    };
    Ok(Json(DatabaseView {
        at: fcp_api_core::time::format_system_time(at(now.at)),
        size_bytes: now.size_bytes,
        tables: now.tables,
        samples: samples
            .into_iter()
            .map(|(t, size)| DatabaseSample {
                at: fcp_api_core::time::format_system_time(at(t)),
                size_bytes: size,
            })
            .collect(),
        growth_bytes_per_day,
    }))
}

/// A site's database, as its link last said (T5).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SiteDatabaseView {
    pub site_id: String,
    pub site_name: String,
    pub tenant_id: String,
    /// When the site measured it, RFC 3339.
    pub at: String,
    pub size_bytes: u64,
    pub tables: Vec<fcp_core::service_health::TableSize>,
}

#[utoipa::path(
    get,
    path = "/api/v1/system/storage/sites",
    tag = "storage",
    operation_id = "storage_sites",
    params(PageQuery),
    responses(
        (status = 200, description = "Each site's database, as its link last said", body = Page<SiteDatabaseView>),
        (status = "default", description = "An error", body = fcp_api_core::error::ErrorResponse),
    ),
)]
async fn storage_sites(
    Extension(state): Extension<ServicesApiState>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<SiteDatabaseView>>, ApiError> {
    use fcp_core::SiteStore;
    let sites = state
        .storage
        .list_all_sites()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read sites: {e}")))?;
    let list: Vec<SiteDatabaseView> = sites
        .into_iter()
        .filter_map(|s| {
            let db = s.last_heartbeat.as_ref()?.storage.clone()?;
            Some(SiteDatabaseView {
                site_id: s.id.to_string(),
                site_name: s.name.clone(),
                tenant_id: s.tenant_id.to_string(),
                at: fcp_api_core::time::format_system_time(at(db.at)),
                size_bytes: db.size_bytes,
                tables: db.tables,
            })
        })
        .collect();
    Ok(Json(fcp_api_core::page::paginate(
        list,
        &page,
        Order::Ascending,
        |v| v.site_id.clone(),
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, state: ServiceState) -> ServiceRecord {
        ServiceRecord {
            id: id.into(),
            kind: "voicemail".into(),
            host: "h".into(),
            version: "1".into(),
            started_at: 0,
            region: None,
            member: false,
            http_address: None,
            sip_address: None,
            public_url: None,
            state,
            checks: Vec::new(),
            load: BTreeMap::new(),
            disks: Vec::new(),
            process: None,
            certificates: Vec::new(),
            beat_at: 0,
            settings: None,
            restarting: false,
        }
    }

    fn apply(known: &mut Vec<ServiceInstance>, out: &[(ServiceInstance, Option<Change>)]) {
        for (i, _) in out {
            known.retain(|k| !(k.id == i.id && k.site_id == i.site_id));
            known.push(i.clone());
        }
    }

    fn with_settings(
        state: ServiceState,
        started_at: u64,
        pending: &[&str],
        restarting: bool,
    ) -> ServiceRecord {
        let mut r = record("reg", state);
        r.started_at = started_at;
        r.restarting = restarting;
        r.settings = Some(fcp_core::service_health::SettingsStatus {
            version: 7,
            source: "admin".into(),
            pending_restart: pending.iter().map(|k| k.to_string()).collect(),
            ..Default::default()
        });
        r
    }

    fn json(r: &ServiceRecord) -> serde_json::Value {
        serde_json::to_value(r).unwrap()
    }

    #[test]
    fn a_restart_is_said_pending_once_and_completed_when_back() {
        let serving = ServiceState::Serving;
        let none = with_settings(serving, 100, &[], false);
        let one = with_settings(serving, 100, &["sip.tcp_bind"], false);
        // First reported: pending, with the key.
        assert_eq!(
            restart_change(Some(&json(&none)), &one),
            Some(RestartChange::Pending {
                version: 7,
                keys: vec!["sip.tcp_bind".into()],
                new_keys: vec!["sip.tcp_bind".into()],
            })
        );
        // A node first seen with a key waiting is a change too.
        assert!(matches!(
            restart_change(None, &one),
            Some(RestartChange::Pending { .. })
        ));
        // The same keys still waiting: said once.
        assert_eq!(restart_change(Some(&json(&one)), &one), None);
        // A second key: a new change.
        let two = with_settings(serving, 100, &["sip.tcp_bind", "sip.udp_bind"], false);
        assert_eq!(
            restart_change(Some(&json(&one)), &two),
            Some(RestartChange::Pending {
                version: 7,
                keys: vec!["sip.tcp_bind".into(), "sip.udp_bind".into()],
                new_keys: vec!["sip.udp_bind".into()],
            })
        );
        // Cleared without a restart (the change reverted): nothing.
        assert_eq!(restart_change(Some(&json(&two)), &none), None);
        // Leaving: nothing yet.
        let leaving = with_settings(ServiceState::Stopping, 100, &["sip.tcp_bind"], true);
        assert_eq!(restart_change(Some(&json(&one)), &leaving), None);
        // A new process with none waiting: completed, asked for.
        let back = with_settings(serving, 200, &[], false);
        assert_eq!(
            restart_change(Some(&json(&leaving)), &back),
            Some(RestartChange::Completed {
                version: Some(7),
                keys: vec!["sip.tcp_bind".into()],
                requested: true,
            })
        );
        // Restarted by its operator: completed, not asked for.
        assert_eq!(
            restart_change(Some(&json(&one)), &back),
            Some(RestartChange::Completed {
                version: Some(7),
                keys: vec!["sip.tcp_bind".into()],
                requested: false,
            })
        );
        // An ordinary restart with nothing waiting: nothing.
        assert_eq!(restart_change(Some(&json(&none)), &back), None);
        // Asked to restart with nothing waiting: completed when back.
        let asked = with_settings(ServiceState::Restarting, 100, &[], true);
        assert!(matches!(
            restart_change(Some(&json(&asked)), &back),
            Some(RestartChange::Completed {
                requested: true,
                ..
            })
        ));
    }

    #[test]
    fn a_service_is_seen_lost_back_and_stopped() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut known = Vec::new();

        let out = reconcile(&known, None, &[record("vm", ServiceState::Serving)], t0);
        assert_eq!(
            out[0].1,
            Some(Change::Up {
                down_secs: None,
                lost: false
            }),
            "first seen"
        );
        apply(&mut known, &out);

        let out = reconcile(&known, None, &[record("vm", ServiceState::Degraded)], t0);
        assert_eq!(out[0].1, None, "still up: nothing said");
        apply(&mut known, &out);

        let t1 = t0 + Duration::from_secs(5);
        let out = reconcile(&known, None, &[], t1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1, Some(Change::Down));
        assert_eq!(out[0].0.down_since, Some(t1));
        assert!(!out[0].0.stopped, "lost, not stopped");
        apply(&mut known, &out);
        assert!(
            reconcile(&known, None, &[], t1).is_empty(),
            "said down once"
        );

        let t2 = t1 + Duration::from_secs(60);
        let out = reconcile(&known, None, &[record("vm", ServiceState::Serving)], t2);
        assert_eq!(
            out[0].1,
            Some(Change::Up {
                down_secs: Some(60),
                lost: true
            })
        );
        assert_eq!(out[0].0.first_seen, t0, "first seen is kept");
        apply(&mut known, &out);

        let out = reconcile(&known, None, &[record("vm", ServiceState::Stopping)], t2);
        assert_eq!(out[0].1, Some(Change::Down), "stopping is down at once");
        assert!(out[0].0.stopped);
        apply(&mut known, &out);
        let out = reconcile(&known, None, &[], t2 + Duration::from_secs(15));
        assert!(out.is_empty(), "its beacon expiring says nothing more");
        apply(&mut known, &out);

        // Back from a restart: up, but nothing was raised to clear.
        let t3 = t2 + Duration::from_secs(20);
        let out = reconcile(&known, None, &[record("vm", ServiceState::Serving)], t3);
        assert_eq!(
            out[0].1,
            Some(Change::Up {
                down_secs: Some(20),
                lost: false
            }),
            "stopped on purpose, not lost"
        );
    }

    #[test]
    fn a_lost_service_that_comes_back_stopping_is_still_lost() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut known = Vec::new();
        let out = reconcile(&known, None, &[record("vm", ServiceState::Serving)], t0);
        apply(&mut known, &out);
        let out = reconcile(&known, None, &[], t0 + Duration::from_secs(5));
        assert_eq!(out[0].1, Some(Change::Down));
        apply(&mut known, &out);

        let t1 = t0 + Duration::from_secs(10);
        let out = reconcile(&known, None, &[record("vm", ServiceState::Stopping)], t1);
        assert_eq!(out[0].1, None, "already down");
        assert!(!out[0].0.stopped, "lost first: its alarm is still raised");
        apply(&mut known, &out);

        let out = reconcile(&known, None, &[record("vm", ServiceState::Serving)], t1);
        assert_eq!(
            out[0].1,
            Some(Change::Up {
                down_secs: Some(5),
                lost: true
            }),
            "the raised alarm is cleared"
        );
    }

    #[test]
    fn scopes_are_apart() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut known = Vec::new();
        let out = reconcile(&known, None, &[record("cm", ServiceState::Serving)], t0);
        apply(&mut known, &out);
        // A site's heartbeat without the platform's call manager says
        // nothing about it.
        let out = reconcile(
            &known,
            Some("site-1"),
            &[record("cm", ServiceState::Serving)],
            t0,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0.site_id.as_deref(), Some("site-1"));
        assert_eq!(
            out[0].1,
            Some(Change::Up {
                down_secs: None,
                lost: false
            })
        );
        apply(&mut known, &out);
        assert_eq!(known.len(), 2);
        assert!(reconcile(&known, Some("site-1"), &[], t0)
            .iter()
            .all(|(i, _)| i.site_id.as_deref() == Some("site-1")));
    }
}
