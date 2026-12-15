//! The settings store's version on Redis
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C3a).
//!
//! The admin writes the store's version to `fcp:settings:version` whenever
//! a change is saved (and checks it every few seconds, so a change made
//! while it was away, or by another admin, is told too). Every process's
//! [`crate::ServiceBeacon`] reads it on its tick and hands it to the
//! process's settings client ([`SettingsBeacon`]), which fetches its
//! settings from the admin when it moved. The beacon reports back what the
//! client applied.

use fcp_core::service_health::SettingsStatus;
use fcp_storage_redis::RedisStorage;

/// The key (under the Redis prefix) the store's version is kept at.
pub const VERSION_KEY: &str = "settings:version";

/// What a beacon asks of a process's settings client on each tick.
pub trait SettingsBeacon: Send + Sync {
    /// The version on Redis this tick (`None`: not written yet, or not
    /// read). A client fetches when it moved.
    fn version_seen(&self, version: Option<i64>);
    /// What the process runs on, for its beacon record.
    fn status(&self) -> Option<SettingsStatus>;
    /// The process's own SNMP traps (`docs/SNMP.md` §2.2, N3), when its
    /// settings client sends them: the beacon reports its start, its
    /// checks and its stop into them.
    fn traps(&self) -> Option<std::sync::Arc<dyn HealthTraps>> {
        None
    }
}

/// What a beacon reports to the process's own trap sender
/// (`fcp_snmp::NodeTraps` behind the settings client): only transitions
/// are sent, so it is told every round.
pub trait HealthTraps: Send + Sync {
    /// The process started, as the beacon names it.
    fn started(&self, kind: &str, region: Option<&str>);
    /// A check's outcome this round; `dependency` for something the
    /// process depends on (Redis, the database, a service it calls) rather
    /// than its own.
    fn check(&self, name: &str, required: bool, dependency: bool, outcome: &Result<(), String>);
    /// The process is stopping: sent, and waited for a moment.
    fn stopping(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>;
    /// Send `fcpTestTrap` to one destination from this process, as the
    /// admin asked (`docs/SNMP.md` §3, N3b).
    fn test<'a>(
        &'a self,
        destination: &'a str,
        by: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SnmpTestAnswer> + Send + 'a>>;
}

// ── An SNMP test trap from a chosen node (docs/SNMP.md N3b) ───────────

/// How long a test asked of a node waits for its beacon to take it.
pub const SNMP_TEST_REQUEST_SECS: u64 = 30;
/// How long a node's answer is kept for the admin to read.
pub const SNMP_TEST_ANSWER_SECS: u64 = 120;

/// A test trap asked of one node, left at `snmp:test:<node>` until its
/// beacon takes it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SnmpTestRequest {
    /// The id its answer is left under.
    pub request: String,
    pub destination: String,
    pub by: String,
    /// Unix seconds.
    pub at: u64,
}

/// What the node did, left at `snmp:test-answer:<request>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SnmpTestAnswer {
    pub sent: bool,
    pub acknowledged: bool,
    pub attempts: u32,
    pub error: Option<String>,
    /// The engine it was sent from, in hex.
    pub engine_id: String,
    pub address: Option<String>,
}

fn snmp_test_key(node: &str) -> String {
    format!("snmp:test:{node}")
}

fn snmp_answer_key(request: &str) -> String {
    format!("snmp:test-answer:{request}")
}

/// Ask `node` to send a test trap; its beacon takes it within a tick.
pub async fn ask_snmp_test(
    storage: &RedisStorage,
    node: &str,
    request: &SnmpTestRequest,
) -> Result<(), String> {
    let mut conn = storage.connection();
    redis::cmd("SET")
        .arg(storage.key(&snmp_test_key(node)))
        .arg(serde_json::to_string(request).map_err(|e| e.to_string())?)
        .arg("EX")
        .arg(SNMP_TEST_REQUEST_SECS)
        .query_async::<()>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

/// The test asked of `node`, taken once.
pub async fn take_snmp_test(
    storage: &RedisStorage,
    node: &str,
) -> Result<Option<SnmpTestRequest>, String> {
    let mut conn = storage.connection();
    let raw: Option<String> = redis::cmd("GETDEL")
        .arg(storage.key(&snmp_test_key(node)))
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Leave the node's answer for the admin.
pub async fn answer_snmp_test(
    storage: &RedisStorage,
    request: &str,
    answer: &SnmpTestAnswer,
) -> Result<(), String> {
    let mut conn = storage.connection();
    redis::cmd("SET")
        .arg(storage.key(&snmp_answer_key(request)))
        .arg(serde_json::to_string(answer).map_err(|e| e.to_string())?)
        .arg("EX")
        .arg(SNMP_TEST_ANSWER_SECS)
        .query_async::<()>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

/// The node's answer, once it has left one.
pub async fn read_snmp_test_answer(
    storage: &RedisStorage,
    request: &str,
) -> Result<Option<SnmpTestAnswer>, String> {
    let mut conn = storage.connection();
    let raw: Option<String> = redis::cmd("GET")
        .arg(storage.key(&snmp_answer_key(request)))
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Write the store's version for every node to see.
pub async fn write_version(storage: &RedisStorage, version: i64) -> Result<(), String> {
    let mut conn = storage.connection();
    redis::cmd("SET")
        .arg(storage.key(VERSION_KEY))
        .arg(version)
        .query_async::<()>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

/// The store's version as last written; `None` when it never was.
pub async fn read_version(storage: &RedisStorage) -> Result<Option<i64>, String> {
    let mut conn = storage.connection();
    redis::cmd("GET")
        .arg(storage.key(VERSION_KEY))
        .query_async::<Option<i64>>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

// ── Drain and restart (C3b, §2.6, Q7) ─────────────────────────────────

/// How long a request to restart waits for its node's beacon to take it.
pub const RESTART_REQUEST_SECS: u64 = 120;
/// How long a kind is held as restarting when its node never comes back:
/// the next node of the kind may be restarted after this.
pub const RESTARTING_HOLD_SECS: u64 = 900;

/// The key a request to restart one node is left at, until its beacon
/// takes it (`settings:restart:<id>`).
pub fn restart_key(node: &str) -> String {
    format!("settings:restart:{node}")
}

/// The key that holds a kind as restarting, one node at a time
/// (`settings:restarting:<kind>`).
pub fn restarting_key(kind: &str) -> String {
    format!("settings:restarting:{kind}")
}

/// A request to drain and restart, as the admin leaves it for a node.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RestartRequest {
    /// Who asked (the audit's actor).
    pub by: String,
    /// When (Unix seconds, the admin's clock).
    pub at: u64,
}

/// A kind held as restarting: which node, and when the process it asked
/// to restart had started, so the admin can tell the new one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Restarting {
    pub node: String,
    pub kind: String,
    /// The `started_at` of the process asked to restart.
    pub started_at: u64,
    pub by: String,
    pub at: u64,
}

/// Hold `restarting.kind` as restarting and leave the node its request,
/// unless another of the kind (or the node itself) is restarting already:
/// then `Ok(Err(<the node that is>))`.
pub async fn request_restart(
    storage: &RedisStorage,
    restarting: &Restarting,
) -> Result<Result<(), String>, String> {
    let mut conn = storage.connection();
    let hold = storage.key(&restarting_key(&restarting.kind));
    let held: Option<String> = redis::cmd("SET")
        .arg(&hold)
        .arg(serde_json::to_string(restarting).map_err(|e| e.to_string())?)
        .arg("NX")
        .arg("EX")
        .arg(RESTARTING_HOLD_SECS)
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    if held.is_none() {
        let holder: Option<String> = redis::cmd("GET")
            .arg(&hold)
            .query_async(&mut conn)
            .await
            .map_err(|e| e.to_string())?;
        let node = holder
            .and_then(|h| serde_json::from_str::<Restarting>(&h).ok())
            .map(|r| r.node)
            .unwrap_or_else(|| "another node".to_string());
        return Ok(Err(node));
    }
    let request = RestartRequest {
        by: restarting.by.clone(),
        at: restarting.at,
    };
    redis::cmd("SET")
        .arg(storage.key(&restart_key(&restarting.node)))
        .arg(serde_json::to_string(&request).map_err(|e| e.to_string())?)
        .arg("EX")
        .arg(RESTART_REQUEST_SECS)
        .query_async::<()>(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Ok(()))
}

/// Take this node's request to restart, if there is one: it is taken once.
pub async fn take_restart(
    storage: &RedisStorage,
    node: &str,
) -> Result<Option<RestartRequest>, String> {
    let mut conn = storage.connection();
    let raw: Option<String> = redis::cmd("GETDEL")
        .arg(storage.key(&restart_key(node)))
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Every kind held as restarting.
pub async fn restarting(storage: &RedisStorage) -> Result<Vec<Restarting>, String> {
    let mut conn = storage.connection();
    let pattern = storage.key(&restarting_key("*"));
    let mut keys: Vec<String> = Vec::new();
    let mut cursor: u64 = 0;
    loop {
        let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg(&pattern)
            .arg("COUNT")
            .arg(100)
            .query_async(&mut conn)
            .await
            .map_err(|e| e.to_string())?;
        keys.extend(batch);
        cursor = next;
        if cursor == 0 {
            break;
        }
    }
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let values: Vec<Option<String>> = redis::cmd("MGET")
        .arg(&keys)
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(values
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_str(&v).ok())
        .collect())
}

/// Let a kind go once the node it held is back: a process started after
/// the one asked to restart, saying it serves. Returns the restarts that
/// finished.
pub async fn finish_restarts(
    storage: &RedisStorage,
    live: &[fcp_core::service_health::ServiceRecord],
) -> Result<Vec<Restarting>, String> {
    let mut done = Vec::new();
    for held in restarting(storage).await? {
        let back = live.iter().any(|r| {
            r.id == held.node
                && r.started_at > held.started_at
                && !r.restarting
                && matches!(
                    r.state,
                    fcp_core::service_health::ServiceState::Serving
                        | fcp_core::service_health::ServiceState::Degraded
                )
        });
        if back {
            let mut conn = storage.connection();
            redis::cmd("DEL")
                .arg(storage.key(&restarting_key(&held.kind)))
                .query_async::<()>(&mut conn)
                .await
                .map_err(|e| e.to_string())?;
            done.push(held);
        }
    }
    Ok(done)
}
