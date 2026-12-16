//! What the agent serves of FCP-MIB (`docs/SNMP.md` §2.7, N5): the
//! services, their numbers and the active alarms as tables, and counters.
//! The same definitions render the MIB and fill a [`Mib`].
//!
//! ```text
//! fcpObjects(1)
//!   fcpNodeTable(2)       -- one row per service: a node its own, the admin every one
//!   fcpAlarmTable(3)      -- the active alarms (the admin)
//!   fcpCounters(4)        -- scalars
//!   fcpNodeLoadTable(5)   -- each service's numbers by name
//! fcpAgents(3)            -- sysObjectID, one per kind of service
//! ```

use std::collections::BTreeMap;
use std::time::SystemTime;

use fcp_core::service_health::{ServiceRecord, ServiceState};

use crate::agent::Mib;
use crate::catalog::Severity;
use crate::message::Value;

/// A column's or scalar's type in the MIB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An index string: `OCTET STRING (SIZE (1..64))`.
    Name,
    /// A second index string: `OCTET STRING (SIZE (1..48))`, so two fit in
    /// an OID.
    ShortName,
    /// An index number: `Unsigned32 (1..4294967295)`.
    Index,
    Text,
    Gauge,
    Counter,
    Time,
    Oid,
    Truth,
    Severity,
    Status,
}

/// One column, or one scalar.
#[derive(Debug, Clone, Copy)]
pub struct Column {
    pub name: &'static str,
    pub number: u32,
    pub kind: Kind,
    pub description: &'static str,
}

/// A table under `fcpObjects`.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    pub name: &'static str,
    pub entry: &'static str,
    pub number: u32,
    pub index: &'static [&'static str],
    pub description: &'static str,
    pub columns: &'static [Column],
}

const fn col(name: &'static str, number: u32, kind: Kind, description: &'static str) -> Column {
    Column {
        name,
        number,
        kind,
        description,
    }
}

/// The longest node or load name a table row takes: an index is in the
/// OID, and an OID has at most 128 arcs.
pub const MAX_NAME: usize = 64;

/// The longest load name: two names and the table's OID within 128 arcs.
pub const MAX_LOAD_NAME: usize = 48;

pub const NODE_TABLE: Table = Table {
    name: "fcpNodeTable",
    entry: "fcpNodeEntry",
    number: 2,
    index: &["fcpNodeName"],
    description: "The services: on a node's agent its own row, on the admin's every service the admin has seen, a site's included.",
    columns: &[
        col("fcpNodeName", 1, Kind::Name, "The service's node id ([service] node_id)."),
        col("fcpNodeKind", 2, Kind::Text, "What it is: call_manager, sbc, registrar, admin, ..."),
        col("fcpNodeHost", 3, Kind::Text, "The machine or container it runs on."),
        col("fcpNodeVersion", 4, Kind::Text, "The FCP release it runs."),
        col("fcpNodeRegion", 5, Kind::Text, "Its cluster region; empty without one."),
        col("fcpNodeSiteId", 6, Kind::Text, "The site it runs at; empty in the cloud."),
        col("fcpNodeStatus", 7, Kind::Status, "serving, degraded (a check failing), draining, restarting, stopping, stopped (shut down on purpose) or down (its beacon is gone)."),
        col("fcpNodeStartedAt", 8, Kind::Time, "When it started."),
        col("fcpNodeLastSeen", 9, Kind::Time, "When its beacon was last seen."),
        col("fcpNodeChecksFailing", 10, Kind::Gauge, "How many of its checks fail."),
        col("fcpNodeCpuPercent", 11, Kind::Gauge, "Its CPU as a percentage of the host's CPUs."),
        col("fcpNodeMemoryPercent", 12, Kind::Gauge, "Its resident memory as a percentage of its limit or the host's memory."),
        col("fcpNodeMemoryKBytes", 13, Kind::Gauge, "Its resident memory, in KiB."),
        col("fcpNodeOpenFiles", 14, Kind::Gauge, "Its open file descriptors."),
        col("fcpNodeThreads", 15, Kind::Gauge, "Its threads."),
        col("fcpNodeSettingsVersion", 16, Kind::Gauge, "The settings store's version it runs on; 0 when it takes no settings from the admin."),
    ],
};

pub const LOAD_TABLE: Table = Table {
    name: "fcpNodeLoadTable",
    entry: "fcpNodeLoadEntry",
    number: 5,
    index: &["fcpNodeName", "fcpLoadName"],
    description: "The numbers each service reports in its beacon by name: calls, rooms, jobs_queued, replica_lag_ms, log_errors_per_min, ...",
    columns: &[
        col("fcpLoadName", 1, Kind::ShortName, "The number's name."),
        col("fcpLoadValue", 2, Kind::Gauge, "Its value, at most 4294967295."),
    ],
};

pub const ALARM_TABLE: Table = Table {
    name: "fcpAlarmTable",
    entry: "fcpAlarmEntry",
    number: 3,
    index: &["fcpAlarmIndex"],
    description: "The active alarms, raised by any sender and not yet cleared: what a manager reads after a gap to resynchronize.",
    columns: &[
        col("fcpAlarmIndex", 1, Kind::Index, "The alarm's row, kept until it clears."),
        col("fcpAlarmName", 2, Kind::Text, "Its instance, as the fcpAlarmId its traps carry."),
        col("fcpAlarmTrap", 3, Kind::Oid, "The notification that raised it."),
        col("fcpAlarmLevel", 4, Kind::Severity, "Its severity now."),
        col("fcpAlarmNode", 5, Kind::Text, "The node it is about."),
        col("fcpAlarmServiceKind", 6, Kind::Text, "That node's kind."),
        col("fcpAlarmTenant", 7, Kind::Text, "Whose it is; empty for the platform's."),
        col("fcpAlarmRaised", 8, Kind::Time, "When it was raised."),
        col("fcpAlarmChanged", 9, Kind::Time, "When it was last raised again or changed severity."),
        col("fcpAlarmFlapping", 10, Kind::Truth, "Whether it is held raised as flapping."),
        col("fcpAlarmText", 11, Kind::Text, "One line a person can read."),
    ],
};

pub const TABLES: [Table; 3] = [NODE_TABLE, ALARM_TABLE, LOAD_TABLE];

/// `fcpCounters`: scalars, `.0` each.
pub const COUNTERS: &[Column] = &[
    col(
        "fcpTrapsSent",
        1,
        Kind::Counter,
        "Traps and informs this process sent itself since it started.",
    ),
    col(
        "fcpTrapsFailed",
        2,
        Kind::Counter,
        "Traps and informs this process failed to send.",
    ),
    col(
        "fcpAlarmsActive",
        3,
        Kind::Gauge,
        "Active alarms (the admin's agent; 0 on a node's).",
    ),
    col(
        "fcpAlarmsCritical",
        4,
        Kind::Gauge,
        "Active critical alarms.",
    ),
    col("fcpAlarmsMajor", 5, Kind::Gauge, "Active major alarms."),
    col(
        "fcpNodesUp",
        6,
        Kind::Gauge,
        "Services whose beacon is there (the admin's agent; 1 on a node's).",
    ),
    col(
        "fcpNodesDown",
        7,
        Kind::Gauge,
        "Services lost: no beacon and not stopped on purpose.",
    ),
];

/// `sysObjectID`s: one per kind, under `fcpAgents` (`fcpMIB.3`).
pub const AGENTS: &[(&str, &str, u32)] = &[
    ("call_manager", "fcpAgentCallManager", 1),
    ("sbc", "fcpAgentSbc", 2),
    ("registrar", "fcpAgentRegistrar", 3),
    ("presence", "fcpAgentPresence", 4),
    ("voicemail", "fcpAgentVoicemail", 5),
    ("conference", "fcpAgentConference", 6),
    ("ivr", "fcpAgentIvr", 7),
    ("media", "fcpAgentMedia", 8),
    ("webrtc_gateway", "fcpAgentWebrtcGateway", 9),
    ("tts", "fcpAgentTts", 10),
    ("events", "fcpAgentEvents", 11),
    ("jobs", "fcpAgentJobs", 12),
    ("api_gateway", "fcpAgentApiGateway", 13),
    ("admin", "fcpAgentAdmin", 14),
    ("link", "fcpAgentLink", 15),
    ("backup", "fcpAgentBackup", 16),
];

/// `fcpObjects`.
pub fn objects() -> Vec<u32> {
    let mut oid = crate::fcp_mib();
    oid.push(1);
    oid
}

/// The `sysObjectID` of a kind; `fcpAgents` itself for one not listed.
pub fn agent_oid(kind: &str) -> Vec<u32> {
    let mut oid = crate::fcp_mib();
    oid.push(3);
    // Kinds are written either way (`call-manager`, `call_manager`).
    let kind = kind.replace('-', "_");
    if let Some((_, _, n)) = AGENTS.iter().find(|(k, _, _)| *k == kind) {
        oid.push(*n);
    }
    oid
}

/// `NODE_TABLE`'s statuses, as the MIB numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Serving = 1,
    Degraded = 2,
    Draining = 3,
    Restarting = 4,
    Stopping = 5,
    Stopped = 6,
    Down = 7,
}

impl Status {
    pub const ALL: [Status; 7] = [
        Status::Serving,
        Status::Degraded,
        Status::Draining,
        Status::Restarting,
        Status::Stopping,
        Status::Stopped,
        Status::Down,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Status::Serving => "serving",
            Status::Degraded => "degraded",
            Status::Draining => "draining",
            Status::Restarting => "restarting",
            Status::Stopping => "stopping",
            Status::Stopped => "stopped",
            Status::Down => "down",
        }
    }

    pub fn of(state: ServiceState) -> Self {
        match state {
            ServiceState::Serving => Status::Serving,
            ServiceState::Degraded => Status::Degraded,
            ServiceState::Draining => Status::Draining,
            ServiceState::Restarting => Status::Restarting,
            ServiceState::Stopping => Status::Stopping,
        }
    }
}

/// One service's row.
#[derive(Debug, Clone)]
pub struct NodeRow {
    pub record: ServiceRecord,
    pub site_id: Option<String>,
    pub status: Status,
    pub last_seen: SystemTime,
}

impl NodeRow {
    /// A live process's own row, from its beacon's record.
    pub fn live(record: ServiceRecord) -> Self {
        Self {
            status: Status::of(record.state),
            record,
            site_id: None,
            last_seen: SystemTime::now(),
        }
    }
}

/// One active alarm.
#[derive(Debug, Clone)]
pub struct AlarmRow {
    pub index: u32,
    pub name: String,
    pub trap: String,
    pub severity: Severity,
    pub node: String,
    pub service_kind: String,
    pub tenant: Option<String>,
    pub raised: SystemTime,
    pub changed: SystemTime,
    pub flapping: bool,
    pub text: String,
}

/// What `fcpCounters` says.
#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    pub traps_sent: u32,
    pub traps_failed: u32,
    pub alarms_active: u32,
    pub alarms_critical: u32,
    pub alarms_major: u32,
    pub nodes_up: u32,
    pub nodes_down: u32,
}

fn column_oid(table: &Table, column: u32) -> Vec<u32> {
    let mut oid = objects();
    oid.extend([table.number, 1, column]);
    oid
}

/// A string index as an OID's arcs: its length, then its bytes. `None`
/// when it is empty or too long.
fn name_index(name: &str) -> Option<Vec<u32>> {
    sized_index(name, MAX_NAME)
}

fn sized_index(name: &str, max: usize) -> Option<Vec<u32>> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > max {
        return None;
    }
    let mut arcs = vec![bytes.len() as u32];
    arcs.extend(bytes.iter().map(|b| u32::from(*b)));
    Some(arcs)
}

fn gauge(n: u64) -> Value {
    Value::Gauge32(n.min(u64::from(u32::MAX)) as u32)
}

fn time(at: SystemTime) -> Value {
    Value::OctetString(crate::notify::date_and_time(at))
}

fn put(mib: &mut Mib, table: &Table, column: u32, index: &[u32], value: Value) {
    let mut oid = column_oid(table, column);
    oid.extend_from_slice(index);
    mib.insert(oid, value);
}

/// Put `rows` in `NODE_TABLE` and their numbers in `LOAD_TABLE`.
pub fn put_nodes(mib: &mut Mib, rows: &[NodeRow]) {
    for row in rows {
        let r = &row.record;
        let Some(index) = name_index(&r.id) else {
            continue;
        };
        let t = &NODE_TABLE;
        put(mib, t, 2, &index, Value::text(&r.kind));
        put(mib, t, 3, &index, Value::text(&r.host));
        put(mib, t, 4, &index, Value::text(&r.version));
        put(
            mib,
            t,
            5,
            &index,
            Value::text(r.region.as_deref().unwrap_or("")),
        );
        put(
            mib,
            t,
            6,
            &index,
            Value::text(row.site_id.as_deref().unwrap_or("")),
        );
        put(mib, t, 7, &index, Value::Integer(row.status as i64));
        put(
            mib,
            t,
            8,
            &index,
            time(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(r.started_at)),
        );
        put(mib, t, 9, &index, time(row.last_seen));
        let failing = r.checks.iter().filter(|c| !c.ok).count() as u64;
        put(mib, t, 10, &index, gauge(failing));
        let p = r.process.as_ref();
        put(
            mib,
            t,
            11,
            &index,
            gauge(p.map(|p| p.cpu_share_percent()).unwrap_or(0)),
        );
        put(
            mib,
            t,
            12,
            &index,
            gauge(p.and_then(|p| p.memory_percent()).unwrap_or(0)),
        );
        put(
            mib,
            t,
            13,
            &index,
            gauge(p.map(|p| p.rss_bytes / 1024).unwrap_or(0)),
        );
        put(
            mib,
            t,
            14,
            &index,
            gauge(p.map(|p| p.open_fds).unwrap_or(0)),
        );
        put(mib, t, 15, &index, gauge(p.map(|p| p.threads).unwrap_or(0)));
        let settings = r
            .settings
            .as_ref()
            .map(|s| s.version.max(0) as u64)
            .unwrap_or(0);
        put(mib, t, 16, &index, gauge(settings));
        for (key, value) in &r.load {
            let Some(load) = sized_index(key, MAX_LOAD_NAME) else {
                continue;
            };
            let mut both = index.clone();
            both.extend(load);
            put(mib, &LOAD_TABLE, 2, &both, gauge(*value));
        }
    }
}

/// Put `rows` in `ALARM_TABLE`.
pub fn put_alarms(mib: &mut Mib, rows: &[AlarmRow]) {
    for row in rows {
        if row.index == 0 {
            continue;
        }
        let index = [row.index];
        let t = &ALARM_TABLE;
        put(mib, t, 2, &index, Value::text(&row.name));
        let trap = crate::catalog::trap(&row.trap)
            .map(|t| t.oid())
            .unwrap_or_else(|| vec![0, 0]);
        put(mib, t, 3, &index, Value::Oid(trap));
        put(mib, t, 4, &index, Value::Integer(row.severity as i64));
        put(mib, t, 5, &index, Value::text(&row.node));
        put(mib, t, 6, &index, Value::text(&row.service_kind));
        put(
            mib,
            t,
            7,
            &index,
            Value::text(row.tenant.as_deref().unwrap_or("")),
        );
        put(mib, t, 8, &index, time(row.raised));
        put(mib, t, 9, &index, time(row.changed));
        // TruthValue: true(1), false(2).
        put(
            mib,
            t,
            10,
            &index,
            Value::Integer(if row.flapping { 1 } else { 2 }),
        );
        put(mib, t, 11, &index, Value::text(&row.text));
    }
}

/// Put `fcpCounters`.
pub fn put_counts(mib: &mut Mib, counts: &Counts) {
    let values = [
        Value::Counter32(counts.traps_sent),
        Value::Counter32(counts.traps_failed),
        Value::Gauge32(counts.alarms_active),
        Value::Gauge32(counts.alarms_critical),
        Value::Gauge32(counts.alarms_major),
        Value::Gauge32(counts.nodes_up),
        Value::Gauge32(counts.nodes_down),
    ];
    for (c, value) in COUNTERS.iter().zip(values) {
        let mut oid = objects();
        oid.extend([4, c.number, 0]);
        mib.insert(oid, value);
    }
}

/// A severity by its name, as the alarm table keeps it.
pub fn severity(name: &str) -> Severity {
    Severity::ALL
        .into_iter()
        .find(|s| s.name() == name)
        .unwrap_or(Severity::Indeterminate)
}

/// The counts of `alarms` by severity, into `counts`.
pub fn count_alarms(counts: &mut Counts, alarms: &[AlarmRow]) {
    counts.alarms_active = alarms.len() as u32;
    counts.alarms_critical = alarms
        .iter()
        .filter(|a| a.severity == Severity::Critical)
        .count() as u32;
    counts.alarms_major = alarms
        .iter()
        .filter(|a| a.severity == Severity::Major)
        .count() as u32;
}

/// Every column of every table and every counter, by name (the MIB's
/// conformance group).
pub fn object_names() -> Vec<&'static str> {
    let mut names = Vec::new();
    for t in TABLES {
        for c in t.columns {
            // An index column is not-accessible, and an index another table
            // owns is not this one's.
            if !matches!(c.kind, Kind::Name | Kind::ShortName | Kind::Index) {
                names.push(c.name);
            }
        }
    }
    names.extend(COUNTERS.iter().map(|c| c.name));
    names
}

/// The tables' columns ordered as BTreeMap keys for the MIB's
/// `SEQUENCE`s.
pub fn sequence(table: &Table) -> BTreeMap<u32, &'static Column> {
    table.columns.iter().map(|c| (c.number, c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_found_by_its_name_and_its_numbers_by_both() {
        let mut record: ServiceRecord = serde_json::from_value(serde_json::json!({
            "id": "reg-1", "kind": "registrar", "host": "h", "version": "0.25.835",
            "started_at": 1_800_000_000u64, "beat_at": 1_800_000_000u64, "state": "serving",
            "load": {"registrations": 12}
        }))
        .unwrap();
        record.checks.clear();
        let mut mib = Mib::new();
        put_nodes(&mut mib, &[NodeRow::live(record)]);
        let mut kind = column_oid(&NODE_TABLE, 2);
        kind.extend([
            5,
            b'r' as u32,
            b'e' as u32,
            b'g' as u32,
            b'-' as u32,
            b'1' as u32,
        ]);
        assert_eq!(mib.get(&kind), Some(&Value::text("registrar")));
        let mut load = column_oid(&LOAD_TABLE, 2);
        load.extend([5, 114, 101, 103, 45, 49, 13]);
        load.extend(b"registrations".iter().map(|b| u32::from(*b)));
        assert_eq!(mib.get(&load), Some(&Value::Gauge32(12)));
        assert!(name_index(&"x".repeat(65)).is_none());
    }
}
