//! A node's own traps (`docs/SNMP.md` §2.2, the second sender; N3): what
//! the central path cannot report, because it is about the central path or
//! because the node is its only witness.
//!
//! - Its lifecycle: `fcpNodeStarted` and `fcpNodeStopping`.
//! - Its own checks turning red and green: `fcpCheckFailed` (major for a
//!   check its readiness requires, warning for another) and
//!   `fcpCheckRecovered`.
//! - What it depends on going and coming back: Redis, the database, the
//!   settings admin and the services it calls (`fcpDependencyLost`,
//!   `fcpDependencyRestored`).
//!
//! Sent straight to every destination whose filter takes it, from the
//! process's own engine, needing nothing but the destinations (delivered
//! by the admin and kept in the node's last-known-good file). Only
//! transitions are sent: a raise when something fails that was not raised
//! (or was raised at another severity), a clear when what was raised
//! passes again. Nothing is kept in the alarm table: the node may have no
//! database, and these are the traps sent when it cannot be reached.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use fcp_core::snmp::SnmpDestination;
use tokio::sync::watch;
use tracing::{debug, warn};

use crate::catalog::{self, Severity, Trap};
use crate::events::{About, Prepared, Transition};
use crate::message::Value;
use crate::notify::{self, AlarmPart, Content, Origin};
use crate::sender::{Destination, Outcome, TrapSender};
use crate::LocalEngine;

/// How long a wire destination (its address resolved, its keys made) is
/// used before it is made again: a name's address may move.
const WIRE_FOR: Duration = Duration::from_secs(60);

/// One trap, before a destination's filter has a say.
#[derive(Debug, Clone)]
struct Item {
    trap: &'static Trap,
    event_type: &'static str,
    transition: Transition,
    /// What filters judge it by: a raise's own, a clear's raise's.
    judged: Severity,
    alarm: Option<AlarmPart>,
    text: String,
    own: Vec<(&'static str, Value)>,
    at: SystemTime,
}

/// The node's sender. Made once per process by its settings client;
/// the service beacon reports into it.
pub struct NodeTraps {
    engine: Arc<LocalEngine>,
    origin: Mutex<Origin>,
    destinations: watch::Receiver<Arc<Vec<SnmpDestination>>>,
    /// What this process raised and has not cleared, by alarm id.
    raised: Mutex<HashMap<String, Severity>>,
    started: AtomicBool,
    seq: AtomicU32,
    /// Traps sent, and not sent, since it started (`fcpTrapsSent`,
    /// `fcpTrapsFailed`).
    sent: AtomicU32,
    failed: AtomicU32,
    v4: tokio::sync::Mutex<Option<Arc<TrapSender>>>,
    v6: tokio::sync::Mutex<Option<Arc<TrapSender>>>,
    wires: Mutex<HashMap<String, (SnmpDestination, Destination, Instant)>>,
}

impl std::fmt::Debug for NodeTraps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeTraps")
            .field("engine", &hex::encode(self.engine.id()))
            .finish_non_exhaustive()
    }
}

impl NodeTraps {
    /// A sender from `engine` for `node_id` of `service_kind`, sending to
    /// whatever `destinations` holds when it sends.
    pub fn new(
        engine: Arc<LocalEngine>,
        node_id: &str,
        service_kind: &str,
        destinations: watch::Receiver<Arc<Vec<SnmpDestination>>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            engine,
            origin: Mutex::new(Origin {
                node_id: node_id.to_string(),
                service_kind: service_kind.to_string(),
                host: host_name(),
                region: String::new(),
                site_id: String::new(),
            }),
            destinations,
            raised: Mutex::new(HashMap::new()),
            started: AtomicBool::new(false),
            seq: AtomicU32::new(1),
            sent: AtomicU32::new(0),
            failed: AtomicU32::new(0),
            v4: tokio::sync::Mutex::new(None),
            v6: tokio::sync::Mutex::new(None),
            wires: Mutex::new(HashMap::new()),
        })
    }

    /// The process's engine: every trap it sends names it.
    /// Traps this process sent, and failed to send, since it started.
    pub fn counts(&self) -> (u32, u32) {
        (
            self.sent.load(Ordering::Relaxed),
            self.failed.load(Ordering::Relaxed),
        )
    }

    pub fn engine(&self) -> Arc<LocalEngine> {
        Arc::clone(&self.engine)
    }

    /// Where the traps say they come from, as the service beacon names
    /// the process: its kind and region.
    pub fn set_origin(&self, service_kind: &str, region: Option<&str>) {
        let mut o = self.origin.lock().unwrap_or_else(|e| e.into_inner());
        o.service_kind = service_kind.to_string();
        o.region = region.unwrap_or_default().to_string();
    }

    fn node_id(&self) -> String {
        self.origin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .node_id
            .clone()
    }

    /// `fcpNodeStarted`, once per process.
    pub fn started(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::Relaxed) {
            return;
        }
        let (kind, node) = {
            let o = self.origin.lock().unwrap_or_else(|e| e.into_inner());
            (o.service_kind.clone(), o.node_id.clone())
        };
        let item = note(
            "fcpNodeStarted",
            "system.started",
            format!(
                "{kind} {node} started (engine boots {})",
                self.engine.boots()
            ),
        );
        let this = Arc::clone(self);
        tokio::spawn(async move { this.deliver(item).await });
    }

    /// `fcpNodeStopping`, waited for up to `within`: the process is on its
    /// way out.
    pub async fn stopping(self: &Arc<Self>, within: Duration) {
        let (kind, node) = {
            let o = self.origin.lock().unwrap_or_else(|e| e.into_inner());
            (o.service_kind.clone(), o.node_id.clone())
        };
        let item = note(
            "fcpNodeStopping",
            "system.stopping",
            format!("{kind} {node} is stopping"),
        );
        if tokio::time::timeout(within, self.deliver(item))
            .await
            .is_err()
        {
            debug!("SNMP: fcpNodeStopping not sent everywhere before the process stopped");
        }
    }

    /// A check's outcome this round: a dependency's (Redis, the database,
    /// a service called) or the node's own. Sends only what changed.
    pub fn check(
        self: &Arc<Self>,
        name: &str,
        required: bool,
        dependency: bool,
        outcome: &Result<(), String>,
    ) {
        let (raise, clear, event_raise, event_clear, name_object, severity) = if dependency {
            (
                "fcpDependencyLost",
                "fcpDependencyRestored",
                "system.dependency_lost",
                "system.dependency_restored",
                "fcpDependencyName",
                Severity::Major,
            )
        } else {
            (
                "fcpCheckFailed",
                "fcpCheckRecovered",
                "system.check_failed",
                "system.check_recovered",
                "fcpCheckName",
                if required {
                    Severity::Major
                } else {
                    Severity::Warning
                },
            )
        };
        let node = self.node_id();
        let alarm_id = format!("{raise}/{name}@{node}");
        let item = {
            let mut raised = self.raised.lock().unwrap_or_else(|e| e.into_inner());
            match outcome {
                Err(reason) => {
                    if raised.get(&alarm_id) == Some(&severity) {
                        return;
                    }
                    raised.insert(alarm_id.clone(), severity);
                    let trap = catalog::trap(raise).expect("in the catalog");
                    Item {
                        trap,
                        event_type: event_raise,
                        transition: Transition::Raise {
                            alarm_id: alarm_id.clone(),
                            severity,
                        },
                        judged: severity,
                        alarm: Some(AlarmPart {
                            severity,
                            alarm_id,
                            cause: trap.cause.to_string(),
                        }),
                        text: if dependency {
                            format!("{node} cannot reach {name}: {reason}")
                        } else {
                            format!("{node}'s check {name} fails: {reason}")
                        },
                        own: vec![
                            (name_object, Value::text(name)),
                            ("fcpReason", Value::text(reason)),
                        ],
                        at: SystemTime::now(),
                    }
                }
                Ok(()) => {
                    let Some(was) = raised.remove(&alarm_id) else {
                        return;
                    };
                    let trap = catalog::trap(clear).expect("in the catalog");
                    Item {
                        trap,
                        event_type: event_clear,
                        transition: Transition::Clear {
                            alarm_ids: vec![alarm_id.clone()],
                        },
                        judged: was,
                        alarm: Some(AlarmPart {
                            severity: Severity::Cleared,
                            alarm_id,
                            cause: trap.cause.to_string(),
                        }),
                        text: if dependency {
                            format!("{node} reaches {name} again")
                        } else {
                            format!("{node}'s check {name} passes again")
                        },
                        own: vec![(name_object, Value::text(name))],
                        at: SystemTime::now(),
                    }
                }
            }
        };
        let this = Arc::clone(self);
        tokio::spawn(async move { this.deliver(item).await });
    }

    /// The watchdog's own alarm about another node (`docs/SNMP.md` §2.2,
    /// the third sender): `fcpServiceDown` when its beacon went, and
    /// `fcpServiceUp` when it is back. Sent without asking what this
    /// process raised before — the admin holding the sweep may have changed
    /// since — so the caller decides from its kept record: the admin clears
    /// only a node it found lost, never one that stopped on purpose.
    pub fn peer(self: &Arc<Self>, peer_id: &str, peer_kind: &str, down: Option<&str>) {
        let alarm_id = format!("fcpServiceDown/{peer_id}");
        let item = match down {
            Some(why) => {
                let trap = catalog::trap("fcpServiceDown").expect("in the catalog");
                Item {
                    trap,
                    event_type: "system.service_down",
                    transition: Transition::Raise {
                        alarm_id: alarm_id.clone(),
                        severity: trap.severity,
                    },
                    judged: trap.severity,
                    alarm: Some(AlarmPart {
                        severity: trap.severity,
                        alarm_id,
                        cause: trap.cause.to_string(),
                    }),
                    text: format!("{peer_kind} {peer_id} is down: {why}"),
                    own: vec![("fcpPeerNodeId", Value::text(peer_id))],
                    at: SystemTime::now(),
                }
            }
            None => {
                let trap = catalog::trap("fcpServiceUp").expect("in the catalog");
                Item {
                    trap,
                    event_type: "system.service_up",
                    transition: Transition::Clear {
                        alarm_ids: vec![alarm_id.clone()],
                    },
                    judged: catalog::trap("fcpServiceDown")
                        .expect("in the catalog")
                        .severity,
                    alarm: Some(AlarmPart {
                        severity: Severity::Cleared,
                        alarm_id,
                        cause: trap.cause.to_string(),
                    }),
                    text: format!("{peer_kind} {peer_id} is up"),
                    own: vec![("fcpPeerNodeId", Value::text(peer_id))],
                    at: SystemTime::now(),
                }
            }
        };
        let this = Arc::clone(self);
        tokio::spawn(async move { this.deliver(item).await });
    }

    /// `fcpTestTrap` to the destination `destination_id` from this process,
    /// at `by`'s request, whatever its filter says.
    pub async fn test(&self, destination_id: &str, by: &str) -> TestOutcome {
        let destination = self
            .destinations
            .borrow()
            .iter()
            .find(|d| d.id == destination_id)
            .cloned();
        let Some(d) = destination else {
            return TestOutcome::failed(
                format!(
                    "this process does not have destination {destination_id} yet: nodes ask \
                     for destinations every 30 s"
                ),
                None,
            );
        };
        let wire = match self.wire(&d).await {
            Ok(w) => w,
            Err(e) => return TestOutcome::failed(e.to_string(), None),
        };
        let address = wire.address.to_string();
        let sender = match self.sender(wire.address).await {
            Ok(s) => s,
            Err(e) => return TestOutcome::failed(e.to_string(), Some(address)),
        };
        let origin = self
            .origin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let trap = catalog::trap("fcpTestTrap").expect("in the catalog");
        let notification = notify::typed(
            trap,
            Content {
                origin: &origin,
                seq: self.seq.fetch_add(1, Ordering::Relaxed),
                at: SystemTime::now(),
                tenant_id: None,
                text: format!(
                    "Test trap to {} from {} at {by}'s request",
                    d.name, origin.node_id
                ),
                alarm: None,
                own: Vec::new(),
            },
        );
        match sender.send(&wire, &notification).await {
            Ok(Outcome::Sent) => TestOutcome {
                sent: true,
                acknowledged: false,
                attempts: 1,
                error: None,
                address: Some(address),
            },
            Ok(Outcome::Acknowledged { attempts }) => TestOutcome {
                sent: true,
                acknowledged: true,
                attempts,
                error: None,
                address: Some(address),
            },
            Err(e) => TestOutcome {
                attempts: if wire.inform { wire.retries + 1 } else { 0 },
                ..TestOutcome::failed(e.to_string(), Some(address))
            },
        }
    }

    /// What this process has raised and not cleared, by alarm id.
    pub fn raised(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .raised
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// Send `item` to every destination whose filter takes it, and wait.
    async fn deliver(self: &Arc<Self>, item: Item) {
        let destinations = Arc::clone(&self.destinations.borrow());
        let origin = self
            .origin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let prepared = Prepared {
            event_type: item.event_type.to_string(),
            trap: Some(item.trap),
            transition: item.transition.clone(),
            severity: item.judged,
            tenant_id: None,
            about: About {
                node_id: origin.node_id.clone(),
                service_kind: origin.service_kind.clone(),
                host: origin.host.clone(),
                region: origin.region.clone(),
                site_id: origin.site_id.clone(),
            },
            at: item.at,
            text: item.text.clone(),
            own: item.own.clone(),
            details: None,
        };
        // At once to every destination: one not answering its informs
        // holds up no other.
        let mut sends = tokio::task::JoinSet::new();
        for d in destinations.iter().filter(|d| {
            d.enabled
                && crate::filter::passes(&d.filter, &prepared, item.judged, &origin.service_kind)
        }) {
            let (this, d, item, origin) =
                (Arc::clone(self), d.clone(), item.clone(), origin.clone());
            sends.spawn(async move { this.send_one(&d, &item, &origin).await });
        }
        while sends.join_next().await.is_some() {}
    }

    async fn send_one(&self, d: &SnmpDestination, item: &Item, origin: &Origin) {
        let wire = match self.wire(d).await {
            Ok(w) => w,
            Err(e) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                warn!(destination = %d.name, error = %e, trap = item.trap.name, "SNMP: the node's trap could not be sent");
                return;
            }
        };
        let sender = match self.sender(wire.address).await {
            Ok(s) => s,
            Err(e) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                warn!(destination = %d.name, error = %e, "SNMP: no socket to send from");
                return;
            }
        };
        let notification = notify::typed(
            item.trap,
            Content {
                origin,
                seq: self.seq.fetch_add(1, Ordering::Relaxed),
                at: item.at,
                tenant_id: None,
                text: item.text.clone(),
                alarm: item.alarm.clone(),
                own: item.own.clone(),
            },
        );
        match sender.send(&wire, &notification).await {
            Ok(Outcome::Sent) | Ok(Outcome::Acknowledged { .. }) => {
                self.sent.fetch_add(1, Ordering::Relaxed);
                debug!(destination = %d.name, trap = item.trap.name, "SNMP: the node's trap sent");
            }
            Err(e) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                warn!(destination = %d.name, error = %e, trap = item.trap.name, "SNMP: the node's trap was not answered");
            }
        }
    }

    async fn wire(&self, d: &SnmpDestination) -> Result<Destination, crate::SnmpError> {
        if let Some((kept, wire, at)) = self
            .wires
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&d.id)
        {
            if kept == d && at.elapsed() < WIRE_FOR {
                return Ok(wire.clone());
            }
        }
        let wire = crate::destination::to_wire(d).await?;
        self.wires
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(d.id.clone(), (d.clone(), wire.clone(), Instant::now()));
        Ok(wire)
    }

    async fn sender(&self, to: SocketAddr) -> Result<Arc<TrapSender>, crate::SnmpError> {
        let (slot, bind) = if to.is_ipv4() {
            (&self.v4, "0.0.0.0:0")
        } else {
            (&self.v6, "[::]:0")
        };
        let mut slot = slot.lock().await;
        if let Some(s) = slot.as_ref() {
            return Ok(Arc::clone(s));
        }
        let s = Arc::new(TrapSender::new(self.engine(), bind.parse().expect("an address")).await?);
        *slot = Some(Arc::clone(&s));
        Ok(s)
    }
}

/// What a test trap from a process did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestOutcome {
    pub sent: bool,
    pub acknowledged: bool,
    pub attempts: u32,
    pub error: Option<String>,
    pub address: Option<String>,
}

impl TestOutcome {
    fn failed(error: String, address: Option<String>) -> Self {
        Self {
            error: Some(error),
            address,
            ..Default::default()
        }
    }
}

fn note(trap: &str, event_type: &'static str, text: String) -> Item {
    let trap = catalog::trap(trap).expect("in the catalog");
    Item {
        trap,
        event_type,
        transition: Transition::Note,
        judged: trap.severity,
        alarm: None,
        text,
        own: Vec::new(),
        at: SystemTime::now(),
    }
}

fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_default()
}
