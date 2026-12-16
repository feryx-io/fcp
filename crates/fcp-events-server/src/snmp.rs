//! The SNMP event emitter (`docs/SNMP.md` §2.2, §2.6): this region's event
//! stream read through the `snmp` consumer group, each event made a trap
//! (typed, an alarm's raise or clear paired through `snmp_alarms`, or the
//! generic notification), sent to every destination whose filter takes it
//! at the destination's rate, alarms first, informs retried. An entry is
//! acknowledged once every destination has sent, been answered, given up on
//! or dropped it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use fcp_core::service_registry::{ServiceInstance, ServiceInstanceStore};
use fcp_core::snmp::{
    ClearOutcome, Damping, NewAlarm, RaiseOutcome, SnmpDelivery, SnmpDestination, SnmpNotify,
    SnmpStore,
};
use fcp_snmp::catalog::{self, Severity, Trap};
use fcp_snmp::events::{prepare, About, Prepared, Transition};
use fcp_snmp::message::Value;
use fcp_snmp::notify::{self, AlarmPart, Content, Origin};
use fcp_snmp::{LocalEngine, Outcome, TrapSender};
use tokio::sync::{oneshot, Notify, Semaphore};
use tracing::{debug, info, warn};

use crate::config::SnmpEmitterConfig;

/// Informs one destination may have awaiting an answer at once.
const INFORMS_IN_FLIGHT: usize = 32;
/// Alarms queued for one destination before new ones are dropped. Alarms
/// are few; this is a backstop.
const ALARM_QUEUE: usize = 10_000;
/// Deliveries kept per destination for the page.
const DELIVERIES_KEPT: u32 = 1_000;

/// What one queued trap is, before its sequence number is known.
enum Body {
    Typed(&'static Trap),
    Generic {
        severity: Severity,
        event_type: String,
        event_id: String,
        details: String,
    },
}

struct Item {
    body: Body,
    origin: Origin,
    at: SystemTime,
    tenant_id: Option<String>,
    text: String,
    alarm: Option<AlarmPart>,
    own: Vec<(&'static str, Value)>,
    event_type: Option<String>,
    done: Option<oneshot::Sender<()>>,
}

impl Item {
    fn trap_name(&self) -> &'static str {
        match self.body {
            Body::Typed(t) => t.name,
            Body::Generic { .. } => "fcpEventNotification",
        }
    }
    fn finish(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

#[derive(Default)]
struct Queues {
    alarms: VecDeque<Item>,
    notes: VecDeque<Item>,
}

/// One destination's queue and sender.
struct Worker {
    destination: Mutex<SnmpDestination>,
    queues: Mutex<Queues>,
    wake: Notify,
    seq: AtomicU32,
    /// Dropped since the last `fcpTrapsDropped`.
    dropped: AtomicU64,
    stop: tokio_util::sync::CancellationToken,
}

impl Worker {
    fn new(destination: SnmpDestination) -> Arc<Self> {
        Arc::new(Self {
            destination: Mutex::new(destination),
            queues: Mutex::new(Queues::default()),
            wake: Notify::new(),
            seq: AtomicU32::new(1),
            dropped: AtomicU64::new(0),
            stop: tokio_util::sync::CancellationToken::new(),
        })
    }

    fn destination(&self) -> SnmpDestination {
        self.destination.lock().expect("lock").clone()
    }
}

/// Counted per destination and outcome, for `/metrics`.
#[derive(Default)]
pub struct Counters(Mutex<HashMap<(String, &'static str), u64>>);

impl Counters {
    fn add(&self, destination: &str, outcome: &'static str) {
        *self
            .0
            .lock()
            .expect("lock")
            .entry((destination.to_string(), outcome))
            .or_default() += 1;
    }

    /// `fcp_snmp_traps_total`, by destination name and outcome.
    pub fn prometheus(&self) -> String {
        let counts = self.0.lock().expect("lock");
        if counts.is_empty() {
            return String::new();
        }
        let mut out = String::from(
            "# HELP fcp_snmp_traps_total SNMP traps and informs by destination and outcome.\n\
             # TYPE fcp_snmp_traps_total counter\n",
        );
        let mut rows: Vec<_> = counts.iter().collect();
        rows.sort();
        for ((destination, outcome), n) in rows {
            out.push_str(&format!(
                "fcp_snmp_traps_total{{destination=\"{}\",outcome=\"{outcome}\"}} {n}\n",
                destination.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
        out
    }
}

/// The emitter: what reads the stream hands each entry to it.
pub struct Emitter {
    store: Arc<dyn SnmpStore>,
    services: Arc<dyn ServiceInstanceStore>,
    sender: Arc<TrapSender>,
    config: SnmpEmitterConfig,
    /// This events server: the origin of what the emitter says itself.
    me: Origin,
    workers: Mutex<HashMap<String, Arc<Worker>>>,
    known: Mutex<(Option<Instant>, HashMap<String, ServiceInstance>)>,
    deliveries: Mutex<Vec<SnmpDelivery>>,
    pub counters: Arc<Counters>,
    stop: tokio_util::sync::CancellationToken,
}

impl Drop for Emitter {
    fn drop(&mut self) {
        self.stop.cancel();
        for w in self.workers.lock().expect("lock").values() {
            w.stop.cancel();
        }
    }
}

impl Emitter {
    pub async fn new(
        store: Arc<dyn SnmpStore>,
        services: Arc<dyn ServiceInstanceStore>,
        engine: Arc<LocalEngine>,
        config: SnmpEmitterConfig,
        me: Origin,
        counters: Arc<Counters>,
    ) -> anyhow::Result<Arc<Self>> {
        let v4 = TrapSender::new(Arc::clone(&engine), "0.0.0.0:0".parse()?).await?;
        let emitter = Arc::new(Self {
            store,
            services,
            sender: Arc::new(v4),
            config,
            me,
            workers: Mutex::new(HashMap::new()),
            known: Mutex::new((None, HashMap::new())),
            deliveries: Mutex::new(Vec::new()),
            counters,
            stop: tokio_util::sync::CancellationToken::new(),
        });
        emitter.refresh().await;
        Emitter::spawn_housekeeping(&emitter);
        Ok(emitter)
    }

    /// Read the destinations again: workers made for new ones, changed
    /// ones updated, gone or disabled ones stopped.
    async fn refresh(self: &Arc<Self>) {
        let kept = match self.store.list_snmp_destinations().await {
            Ok(kept) => kept,
            Err(e) => {
                warn!(error = %e, "SNMP: the destinations cannot be read; keeping those known");
                return;
            }
        };
        let mut workers = self.workers.lock().expect("lock");
        let wanted: HashMap<String, SnmpDestination> = kept
            .into_iter()
            .map(|s| s.destination)
            .filter(|d| d.enabled)
            .map(|d| (d.id.clone(), d))
            .collect();
        workers.retain(|id, w| {
            let keep = wanted.contains_key(id);
            if !keep {
                w.stop.cancel();
                w.wake.notify_one();
            }
            keep
        });
        for (id, d) in wanted {
            match workers.get(&id) {
                Some(w) => *w.destination.lock().expect("lock") = d,
                None => {
                    info!(destination = %d.name, host = %d.host, "SNMP: sending to a destination");
                    let w = Worker::new(d);
                    tokio::spawn(Emitter::run_worker(Arc::clone(self), Arc::clone(&w)));
                    workers.insert(id, w);
                }
            }
        }
    }

    fn spawn_housekeeping(this: &Arc<Self>) {
        let weak = Arc::downgrade(this);
        let stop = this.stop.clone();
        let refresh = Duration::from_secs(this.config.refresh_secs.max(1));
        let report = Duration::from_secs(this.config.dropped_report_secs.max(1));
        let sweep = Duration::from_secs(this.config.flap_quiet_secs.clamp(1, 15));
        tokio::spawn(async move {
            let mut refresh_at = tokio::time::interval(refresh);
            let mut flush_at = tokio::time::interval(Duration::from_secs(1));
            // At least as often as a flapping alarm must stay quiet.
            let mut sweep_at = tokio::time::interval(sweep);
            let mut report_at = tokio::time::interval(report);
            for i in [
                &mut refresh_at,
                &mut flush_at,
                &mut sweep_at,
                &mut report_at,
            ] {
                i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            }
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = refresh_at.tick() => {
                        let Some(this) = weak.upgrade() else { break };
                        this.refresh().await;
                    }
                    _ = flush_at.tick() => {
                        let Some(this) = weak.upgrade() else { break };
                        this.flush().await;
                    }
                    _ = sweep_at.tick() => {
                        let Some(this) = weak.upgrade() else { break };
                        this.sweep().await;
                    }
                    _ = report_at.tick() => {
                        let Some(this) = weak.upgrade() else { break };
                        this.report_dropped();
                    }
                }
            }
            if let Some(this) = weak.upgrade() {
                this.flush().await;
            }
        });
    }

    /// Keep what was sent since the last flush.
    async fn flush(&self) {
        let batch = std::mem::take(&mut *self.deliveries.lock().expect("lock"));
        if batch.is_empty() {
            return;
        }
        if let Err(e) = self.store.record_snmp_deliveries(&batch).await {
            debug!(error = %e, count = batch.len(), "SNMP: deliveries not kept");
        }
    }

    /// Flapping alarms that stayed clear let go; old alarms and deliveries
    /// forgotten.
    async fn sweep(&self) {
        let quiet = Duration::from_secs(self.config.flap_quiet_secs);
        match self.store.release_flapping_snmp_alarms(quiet).await {
            Ok(released) => {
                for alarm in released {
                    info!(alarm = %alarm.alarm_id, "SNMP: a flapping alarm stayed clear; clearing it");
                    self.send_release(&alarm);
                }
            }
            Err(e) => debug!(error = %e, "SNMP: flapping alarms not looked at"),
        }
        let keep = Duration::from_secs(u64::from(self.config.alarm_history_days) * 86_400);
        let _ = self.store.prune_snmp_alarms(keep).await;
        let _ = self.store.prune_snmp_deliveries(DELIVERIES_KEPT).await;
    }

    /// The clear a released flapping alarm was held for.
    fn send_release(&self, alarm: &fcp_core::snmp::SnmpAlarm) {
        let Some(clear) = catalog::TRAPS.iter().find(|t| {
            matches!(t.kind, catalog::TrapKind::Clear { clears } if clears.contains(&alarm.trap.as_str()))
        }) else {
            return;
        };
        let raise = catalog::trap(&alarm.trap);
        let prepared = Prepared {
            event_type: String::new(),
            trap: Some(clear),
            transition: Transition::Clear {
                alarm_ids: vec![alarm.alarm_id.clone()],
            },
            severity: Severity::Cleared,
            tenant_id: alarm.tenant_id.clone(),
            about: About {
                node_id: alarm.node_id.clone(),
                service_kind: alarm.service_kind.clone(),
                host: alarm.host.clone(),
                region: alarm.region.clone(),
                site_id: alarm.site_id.clone(),
            },
            at: SystemTime::now(),
            text: format!("{} (cleared after flapping)", alarm.text),
            own: Vec::new(),
            details: None,
        };
        let origin = origin_of(&prepared.about);
        let part = AlarmPart {
            severity: Severity::Cleared,
            alarm_id: alarm.alarm_id.clone(),
            cause: raise.map_or("", |r| r.cause).to_string(),
        };
        let _ = self.enqueue(
            &prepared,
            &origin,
            Some(part),
            severity_named(&alarm.severity),
            None,
        );
    }

    /// While a destination drops traps, tell it how many, once a period.
    fn report_dropped(&self) {
        let Some(trap) = catalog::trap("fcpTrapsDropped") else {
            return;
        };
        let workers: Vec<_> = self
            .workers
            .lock()
            .expect("lock")
            .values()
            .cloned()
            .collect();
        for w in workers {
            let n = w.dropped.swap(0, Ordering::Relaxed);
            if n == 0 {
                continue;
            }
            let d = w.destination();
            warn!(destination = %d.name, dropped = n, "SNMP: the rate limit dropped traps");
            let item = Item {
                body: Body::Typed(trap),
                origin: self.me.clone(),
                at: SystemTime::now(),
                tenant_id: None,
                text: format!("{n} traps to {} dropped by its rate limit", d.name),
                alarm: None,
                own: vec![
                    ("fcpDestinationName", Value::text(&d.name)),
                    (
                        "fcpDroppedCount",
                        Value::Gauge32(u32::try_from(n).unwrap_or(u32::MAX)),
                    ),
                ],
                event_type: None,
                done: None,
            };
            w.queues.lock().expect("lock").alarms.push_front(item);
            w.wake.notify_one();
        }
    }

    /// Where an event happened: what it says, filled from the service
    /// record of the node that published it.
    async fn about(
        &self,
        prepared: &Prepared,
        publisher: &str,
        region: Option<&str>,
        site: Option<&str>,
    ) -> About {
        let mut about = prepared.about.clone();
        if about.node_id.is_empty() {
            about.node_id = publisher.to_string();
        }
        let known = self.known(&about.node_id).await;
        if let Some(k) = known {
            if about.service_kind.is_empty() {
                about.service_kind = k.kind.clone();
            }
            if about.host.is_empty() {
                about.host = k.host.clone();
            }
            if about.site_id.is_empty() {
                about.site_id = k.site_id.clone().unwrap_or_default();
            }
        }
        if about.region.is_empty() {
            about.region = region.unwrap_or_default().to_string();
        }
        if about.site_id.is_empty() {
            about.site_id = site.unwrap_or_default().to_string();
        }
        about
    }

    async fn known(&self, node_id: &str) -> Option<ServiceInstance> {
        let stale = {
            let known = self.known.lock().expect("lock");
            known
                .0
                .is_none_or(|at| at.elapsed() > Duration::from_secs(60))
        };
        if stale {
            if let Ok(all) = self.services.list_service_instances().await {
                let map = all.into_iter().map(|s| (s.id.clone(), s)).collect();
                *self.known.lock().expect("lock") = (Some(Instant::now()), map);
            } else {
                self.known.lock().expect("lock").0 = Some(Instant::now());
            }
        }
        self.known.lock().expect("lock").1.get(node_id).cloned()
    }

    /// Hand one stream entry over: its traps queued to every destination
    /// whose filter takes them, alarms paired through the table. What it
    /// returns resolves once every destination is done with it. An error
    /// (the alarm table unreachable) leaves the entry unacknowledged.
    pub async fn take(
        &self,
        entry_id: &str,
        envelope: &fcp_storage_redis::event_bus::EventEnvelope,
    ) -> anyhow::Result<Vec<oneshot::Receiver<()>>> {
        let event_type = envelope.event.event_type_name();
        let payload = serde_json::to_value(&envelope.event)?;
        let Some(mut prepared) = prepare(event_type, &payload) else {
            return Ok(Vec::new());
        };
        // With no destination there is nobody to send to, but the alarm
        // table is still kept: the agent serves it to a manager that polls
        // (docs/SNMP.md §2.7).
        if self.workers.lock().expect("lock").is_empty()
            && matches!(prepared.transition, Transition::Note)
        {
            return Ok(Vec::new());
        }
        prepared.about = self
            .about(
                &prepared,
                &envelope.node_id,
                envelope.origin_region.as_deref(),
                envelope.origin_site.as_deref(),
            )
            .await;
        let origin = origin_of(&prepared.about);
        let mut done = Vec::new();
        match prepared.transition.clone() {
            Transition::Note => {
                done.extend(self.enqueue(
                    &prepared,
                    &origin,
                    None,
                    prepared.severity,
                    Some(entry_id),
                ));
            }
            Transition::Raise { alarm_id, severity } => {
                let trap = prepared.trap.expect("an alarm is typed");
                let outcome = self
                    .store
                    .raise_snmp_alarm(&NewAlarm {
                        alarm_id: alarm_id.clone(),
                        trap: trap.name.to_string(),
                        severity: severity.name().to_string(),
                        text: prepared.text.clone(),
                        node_id: origin.node_id.clone(),
                        service_kind: origin.service_kind.clone(),
                        host: origin.host.clone(),
                        region: origin.region.clone(),
                        site_id: origin.site_id.clone(),
                        tenant_id: prepared.tenant_id.clone(),
                    })
                    .await?;
                if outcome != RaiseOutcome::Unchanged {
                    let part = AlarmPart {
                        severity,
                        alarm_id,
                        cause: trap.cause.to_string(),
                    };
                    done.extend(self.enqueue(
                        &prepared,
                        &origin,
                        Some(part),
                        severity,
                        Some(entry_id),
                    ));
                }
            }
            Transition::Clear { alarm_ids } => {
                let damping = Damping {
                    raises: self.config.flap_raises,
                    window: Duration::from_secs(self.config.flap_window_secs),
                };
                for alarm_id in alarm_ids {
                    if let ClearOutcome::Cleared(alarm) =
                        self.store.clear_snmp_alarm(&alarm_id, &damping).await?
                    {
                        let cause = catalog::trap(&alarm.trap).map_or("", |r| r.cause);
                        let part = AlarmPart {
                            severity: Severity::Cleared,
                            alarm_id,
                            cause: cause.to_string(),
                        };
                        done.extend(self.enqueue(
                            &prepared,
                            &origin,
                            Some(part),
                            severity_named(&alarm.severity),
                            Some(entry_id),
                        ));
                    }
                }
            }
        }
        Ok(done)
    }

    /// Queue `prepared` to every destination whose filter takes it at
    /// `judged` severity.
    fn enqueue(
        &self,
        prepared: &Prepared,
        origin: &Origin,
        alarm: Option<AlarmPart>,
        judged: Severity,
        event_id: Option<&str>,
    ) -> Vec<oneshot::Receiver<()>> {
        let workers: Vec<_> = self
            .workers
            .lock()
            .expect("lock")
            .values()
            .cloned()
            .collect();
        let mut done = Vec::new();
        for w in workers {
            let d = w.destination();
            if !fcp_snmp::filter::passes(&d.filter, prepared, judged, &origin.service_kind) {
                continue;
            }
            let (tx, rx) = oneshot::channel();
            let body = match prepared.trap {
                Some(t) => Body::Typed(t),
                None => Body::Generic {
                    severity: prepared.severity,
                    event_type: prepared.event_type.clone(),
                    event_id: event_id.unwrap_or_default().to_string(),
                    details: prepared.details.clone().unwrap_or_default(),
                },
            };
            let item = Item {
                body,
                origin: origin.clone(),
                at: prepared.at,
                tenant_id: prepared.tenant_id.clone(),
                text: prepared.text.clone(),
                alarm: alarm.clone(),
                own: prepared.own.clone(),
                event_type: (!prepared.event_type.is_empty()).then(|| prepared.event_type.clone()),
                done: Some(tx),
            };
            self.push(&w, &d, item);
            done.push(rx);
        }
        done
    }

    /// Queue one item, or drop it when its queue is full.
    fn push(&self, w: &Arc<Worker>, d: &SnmpDestination, mut item: Item) {
        let alarm = item.alarm.is_some();
        let mut queues = w.queues.lock().expect("lock");
        let (queue, cap) = if alarm {
            (&mut queues.alarms, ALARM_QUEUE)
        } else {
            (&mut queues.notes, d.burst.max(1) as usize)
        };
        if queue.len() >= cap {
            drop(queues);
            w.dropped.fetch_add(1, Ordering::Relaxed);
            self.record(d, &item, "dropped", 0, None);
            item.finish();
            return;
        }
        queue.push_back(item);
        drop(queues);
        w.wake.notify_one();
    }

    fn record(
        &self,
        d: &SnmpDestination,
        item: &Item,
        outcome: &'static str,
        attempts: u32,
        error: Option<String>,
    ) {
        self.counters.add(&d.name, outcome);
        self.deliveries.lock().expect("lock").push(SnmpDelivery {
            destination_id: d.id.clone(),
            at: SystemTime::now(),
            trap: item.trap_name().to_string(),
            event_type: item.event_type.clone(),
            alarm_id: item.alarm.as_ref().map(|a| a.alarm_id.clone()),
            outcome: outcome.to_string(),
            attempts,
            error,
            sender: self.me.node_id.clone(),
        });
    }

    /// One destination's sender: alarms before notifications, at its rate.
    async fn run_worker(this: Arc<Self>, w: Arc<Worker>) {
        let informs = Arc::new(Semaphore::new(INFORMS_IN_FLIGHT));
        let mut tokens = f64::from(w.destination().burst.max(1));
        let mut last = Instant::now();
        // The destination as last made ready for the wire: a v3 user's keys
        // are a megabyte of hashing, made again only when it changes, and
        // its address resolved again once a minute.
        let mut wire: Option<(SnmpDestination, fcp_snmp::Destination)> = None;
        let mut wire_at = Instant::now();
        loop {
            let next = {
                let mut q = w.queues.lock().expect("lock");
                q.alarms.pop_front().or_else(|| q.notes.pop_front())
            };
            let Some(mut item) = next else {
                tokio::select! {
                    _ = w.stop.cancelled() => break,
                    _ = w.wake.notified() => continue,
                }
            };
            if w.stop.is_cancelled() {
                item.finish();
                break;
            }
            let d = w.destination();
            // The bucket: `rate_per_sec` a second, up to `burst`.
            let rate = f64::from(d.rate_per_sec.max(1));
            let burst = f64::from(d.burst.max(1));
            tokens = (tokens + last.elapsed().as_secs_f64() * rate).min(burst);
            last = Instant::now();
            if tokens < 1.0 {
                let wait = Duration::from_secs_f64((1.0 - tokens) / rate);
                tokio::select! {
                    _ = w.stop.cancelled() => { item.finish(); break; }
                    _ = tokio::time::sleep(wait) => {}
                }
                tokens = 1.0;
                last = Instant::now();
            }
            tokens -= 1.0;

            let stale = match &wire {
                Some((made_from, _)) => {
                    *made_from != d || wire_at.elapsed() > Duration::from_secs(60)
                }
                None => true,
            };
            if stale {
                match fcp_snmp::destination::to_wire(&d).await {
                    Ok(dw) => {
                        wire = Some((d.clone(), dw));
                        wire_at = Instant::now();
                    }
                    Err(e) => {
                        wire = None;
                        this.record(&d, &item, "failed", 0, Some(e.to_string()));
                        item.finish();
                        continue;
                    }
                }
            }
            let dw = wire.as_ref().expect("made ready").1.clone();

            let seq = w.seq.fetch_add(1, Ordering::Relaxed);
            let notification = build(&item, seq);
            if dw.inform {
                let Ok(permit) = Arc::clone(&informs).acquire_owned().await else {
                    break;
                };
                let this = Arc::clone(&this);
                tokio::spawn(async move {
                    let _permit = permit;
                    let result = this.sender.send(&dw, &notification).await;
                    this.settle(&d, &mut item, result);
                });
            } else {
                let result = this.sender.send(&dw, &notification).await;
                this.settle(&d, &mut item, result);
            }
        }
        // Stopped: what is left is let go, so its entries are acknowledged.
        let left = std::mem::take(&mut *w.queues.lock().expect("lock"));
        for mut item in left.alarms.into_iter().chain(left.notes) {
            item.finish();
        }
    }

    fn settle(
        &self,
        d: &SnmpDestination,
        item: &mut Item,
        result: Result<Outcome, fcp_snmp::SnmpError>,
    ) {
        match result {
            Ok(Outcome::Sent) => self.record(d, item, "sent", 1, None),
            Ok(Outcome::Acknowledged { attempts }) => {
                self.record(d, item, "acknowledged", attempts, None);
                if d.notify == SnmpNotify::Inform && item.trap_name() != "fcpDestinationUnreachable"
                {
                    self.reachable(d, true);
                }
            }
            Err(e) => {
                let tries = if d.notify == SnmpNotify::Inform {
                    d.retries + 1
                } else {
                    1
                };
                debug!(destination = %d.name, error = %e, "SNMP: a trap was not delivered");
                self.record(d, item, "failed", tries, Some(e.to_string()));
                if d.notify == SnmpNotify::Inform && matches!(e, fcp_snmp::SnmpError::Unanswered(_))
                {
                    self.reachable(d, false);
                }
            }
        }
        item.finish();
    }

    /// `fcpDestinationUnreachable` raised when an inform runs out of tries,
    /// cleared when one is answered; sent to the other destinations.
    fn reachable(&self, d: &SnmpDestination, up: bool) {
        let alarm_id = format!("fcpDestinationUnreachable/{}", d.id);
        let store = Arc::clone(&self.store);
        let name = d.name.clone();
        let me = self.me.clone();
        let this_id = d.id.clone();
        let damping = Damping {
            raises: self.config.flap_raises,
            window: Duration::from_secs(self.config.flap_window_secs),
        };
        // Runs beside the sender; the table decides whether it is news.
        let emit = self.self_sender();
        tokio::spawn(async move {
            let (trap, part, judged) = if up {
                match store.clear_snmp_alarm(&alarm_id, &damping).await {
                    Ok(ClearOutcome::Cleared(_)) => {}
                    _ => return,
                }
                (
                    catalog::trap("fcpDestinationReachable"),
                    AlarmPart {
                        severity: Severity::Cleared,
                        alarm_id,
                        cause: "communicationsSubsystemFailure".into(),
                    },
                    Severity::Major,
                )
            } else {
                let raised = store
                    .raise_snmp_alarm(&NewAlarm {
                        alarm_id: alarm_id.clone(),
                        trap: "fcpDestinationUnreachable".into(),
                        severity: "major".into(),
                        text: format!("SNMP destination {name} does not answer informs"),
                        node_id: me.node_id.clone(),
                        service_kind: me.service_kind.clone(),
                        host: me.host.clone(),
                        region: me.region.clone(),
                        site_id: me.site_id.clone(),
                        tenant_id: None,
                    })
                    .await;
                if !matches!(
                    raised,
                    Ok(RaiseOutcome::Raised | RaiseOutcome::Changed { .. })
                ) {
                    return;
                }
                warn!(destination = %name, "SNMP: a destination does not answer informs");
                (
                    catalog::trap("fcpDestinationUnreachable"),
                    AlarmPart {
                        severity: Severity::Major,
                        alarm_id,
                        cause: "communicationsSubsystemFailure".into(),
                    },
                    Severity::Major,
                )
            };
            let Some(trap) = trap else { return };
            let text = if up {
                format!("SNMP destination {name} answers again")
            } else {
                format!("SNMP destination {name} does not answer informs")
            };
            emit(trap, part, judged, text, name, this_id);
        });
    }

    /// A way to queue the emitter's own alarms from a task that does not
    /// hold the emitter.
    #[allow(clippy::type_complexity)]
    fn self_sender(
        &self,
    ) -> impl FnOnce(&'static Trap, AlarmPart, Severity, String, String, String) + Send + 'static
    {
        let workers: Vec<_> = self
            .workers
            .lock()
            .expect("lock")
            .values()
            .cloned()
            .collect();
        let me = self.me.clone();
        move |trap, part, judged, text, name, except| {
            let prepared = Prepared {
                event_type: String::new(),
                trap: Some(trap),
                transition: Transition::Note,
                severity: judged,
                tenant_id: None,
                about: About::default(),
                at: SystemTime::now(),
                text,
                own: vec![("fcpDestinationName", Value::text(&name))],
                details: None,
            };
            for w in workers {
                let d = w.destination();
                if d.id == except
                    || !fcp_snmp::filter::passes(&d.filter, &prepared, judged, &me.service_kind)
                {
                    continue;
                }
                let item = Item {
                    body: Body::Typed(trap),
                    origin: me.clone(),
                    at: prepared.at,
                    tenant_id: None,
                    text: prepared.text.clone(),
                    alarm: Some(part.clone()),
                    own: prepared.own.clone(),
                    event_type: None,
                    done: None,
                };
                w.queues.lock().expect("lock").alarms.push_back(item);
                w.wake.notify_one();
            }
        }
    }
}

fn origin_of(about: &About) -> Origin {
    Origin {
        node_id: about.node_id.clone(),
        service_kind: about.service_kind.clone(),
        host: about.host.clone(),
        region: about.region.clone(),
        site_id: about.site_id.clone(),
    }
}

fn severity_named(name: &str) -> Severity {
    match name {
        "critical" => Severity::Critical,
        "major" => Severity::Major,
        "minor" => Severity::Minor,
        "warning" => Severity::Warning,
        "cleared" => Severity::Cleared,
        _ => Severity::Indeterminate,
    }
}

fn build(item: &Item, seq: u32) -> fcp_snmp::Notification {
    let content = Content {
        origin: &item.origin,
        seq,
        at: item.at,
        tenant_id: item.tenant_id.clone(),
        text: item.text.clone(),
        alarm: item.alarm.clone(),
        own: item.own.clone(),
    };
    match &item.body {
        Body::Typed(trap) => notify::typed(trap, content),
        Body::Generic {
            severity,
            event_type,
            event_id,
            details,
        } => notify::generic(content, *severity, event_type, event_id, details),
    }
}
