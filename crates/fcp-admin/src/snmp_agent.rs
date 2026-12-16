//! What the admin's SNMP agent answers (`docs/SNMP.md` §2.7, N5): every
//! service the admin has seen as `fcpNodeTable` and `fcpNodeLoadTable`, the
//! active alarms as `fcpAlarmTable`, and the cluster's counts. A manager
//! polls this one address for the cluster's state, and reads the alarm
//! table again after a gap.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use fcp_core::service_registry::ServiceInstanceStore;
use fcp_core::snmp::SnmpStore;
use fcp_settings::client::SettingsClient;
use fcp_snmp::tables::{self, AlarmRow, Counts, NodeRow, Status};
use fcp_snmp::{Mib, NodeTraps};
use tracing::warn;

use crate::config::AdminConfig;

/// How often the tables are read again while the agent is on.
const EVERY: Duration = Duration::from_secs(5);

/// The most alarms the table holds.
const MAX_ALARMS: u32 = 10_000;

/// Serve the cluster from this admin's agent, read every [`EVERY`] while
/// `[snmp_agent] enabled`.
pub fn spawn(
    settings: &SettingsClient<AdminConfig>,
    instances: Arc<dyn ServiceInstanceStore>,
    alarms: Arc<dyn SnmpStore>,
) {
    let held: Arc<RwLock<Arc<Mib>>> = Arc::default();
    let serve = Arc::clone(&held);
    settings.set_snmp_mib(Arc::new(move || {
        (**serve.read().unwrap_or_else(|e| e.into_inner())).clone()
    }));
    let enabled = settings.section(|c: &AdminConfig| c.snmp_agent.enabled);
    let traps = settings.node_traps();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            if !*enabled.get() {
                continue;
            }
            match read(instances.as_ref(), alarms.as_ref(), traps.as_deref()).await {
                Ok(mib) => *held.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(mib),
                Err(e) => warn!(error = %e, "SNMP agent: the cluster's tables were not read"),
            }
        }
    });
}

/// The cluster's tables now.
pub async fn read(
    instances: &dyn ServiceInstanceStore,
    alarms: &dyn SnmpStore,
    traps: Option<&NodeTraps>,
) -> anyhow::Result<Mib> {
    let mut counts = Counts::default();
    let rows: Vec<NodeRow> = instances
        .list_service_instances()
        .await?
        .into_iter()
        .filter_map(|i| {
            let record: fcp_core::service_health::ServiceRecord =
                serde_json::from_value(i.last.clone()).ok()?;
            let status = if i.up {
                counts.nodes_up += 1;
                Status::of(record.state)
            } else if i.stopped {
                Status::Stopped
            } else {
                counts.nodes_down += 1;
                Status::Down
            };
            Some(NodeRow {
                record,
                site_id: i.site_id,
                status,
                last_seen: i.last_seen,
            })
        })
        .collect();
    let alarm_rows: Vec<AlarmRow> = alarms
        .list_snmp_alarms(true, MAX_ALARMS)
        .await?
        .into_iter()
        .map(|a| AlarmRow {
            index: u32::try_from(a.id).unwrap_or(0),
            name: a.alarm_id,
            trap: a.trap,
            severity: tables::severity(&a.severity),
            node: a.node_id,
            service_kind: a.service_kind,
            tenant: a.tenant_id,
            raised: a.raised_at,
            changed: a.changed_at,
            flapping: a.flapping,
            text: a.text,
        })
        .collect();
    tables::count_alarms(&mut counts, &alarm_rows);
    if let Some(t) = traps {
        (counts.traps_sent, counts.traps_failed) = t.counts();
    }
    let mut mib = Mib::new();
    tables::put_nodes(&mut mib, &rows);
    tables::put_alarms(&mut mib, &alarm_rows);
    tables::put_counts(&mut mib, &counts);
    Ok(mib)
}
