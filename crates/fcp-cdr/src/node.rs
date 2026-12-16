//! The node side, wired up in one call: the spool, its fsync task, the
//! shipper to the in-process sink, and the writer the call path uses.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::processor::Processor;
use crate::shipper::{ShipTo, Shipper, ShipperConfig};
use crate::sink::LocalSink;
use crate::sink::Sink;
use crate::spool::{Spool, SpoolConfig};
use crate::writer::{CdrWriter, Parts};
use crate::{Error, Result};
use fcp_core::live::Slot;
use std::sync::Mutex;

/// Where a node's spool ships to.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SinkKind {
    /// The processor runs on the node, against its own database.
    #[default]
    Local,
    /// Records go to the Redis stream for the processor in `fcp-jobs`
    /// (`[cdr] enabled` there). Needs the node's `storage.redis_url`.
    Stream,
}

/// The `[cdr]` section of a node's configuration.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeConfig {
    /// Where records are spooled before they ship. Unset, records go straight
    /// to the processor on a task each and are lost if it refuses them; set it
    /// on any node whose records matter.
    #[setting(node, live = "records", format = "path")]
    #[serde(default)]
    pub spool_dir: Option<PathBuf>,

    /// Where records ship: `local` (the default), the node's own database;
    /// `stream`, the Redis stream an `fcp-jobs` processor reads, which needs
    /// `spool_dir`.
    #[setting(service, live = "records")]
    #[serde(default)]
    pub sink: SinkKind,

    /// Milliseconds between syncs of the open spool segment to disk. Default:
    /// 100.
    #[setting(service, live = "records")]
    #[serde(default = "default_fsync_interval_ms")]
    pub fsync_interval_ms: u64,

    /// Bytes a spool segment holds before a new one is started. Default: 16
    /// MiB.
    #[setting(service, live = "records")]
    #[serde(default = "default_segment_bytes")]
    pub segment_bytes: u64,

    /// Records shipped per batch. Default: 200.
    #[setting(service, live = "records")]
    #[serde(default = "default_ship_batch")]
    pub ship_batch: usize,

    /// Days the spool keeps records nothing could store before removing them,
    /// since they may name people an erasure has to reach. Default: 30.
    #[setting(service, live = "passes")]
    #[serde(default = "default_dead_letter_days")]
    pub dead_letter_days: u32,
}

fn default_dead_letter_days() -> u32 {
    30
}

fn default_fsync_interval_ms() -> u64 {
    100
}

fn default_segment_bytes() -> u64 {
    16 * 1024 * 1024
}

fn default_ship_batch() -> usize {
    200
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            spool_dir: None,
            sink: SinkKind::Local,
            fsync_interval_ms: default_fsync_interval_ms(),
            segment_bytes: default_segment_bytes(),
            ship_batch: default_ship_batch(),
            dead_letter_days: default_dead_letter_days(),
        }
    }
}

/// Start the node side of the pipeline over `processor` and return the
/// writer the call path hands records to. With a `spool_dir`, opens the
/// spool (draining whatever an earlier run left there) and starts its
/// fsync task and the shipper, to the in-process processor or, for `sink =
/// "stream"`, to `stream`; without one, records go to the processor
/// directly. Needs a tokio runtime. A changed `[cdr]` is taken by
/// [`reconfigure`].
pub fn start_node(
    config: &NodeConfig,
    processor: Option<Arc<Processor>>,
    stream: Option<Arc<dyn Sink>>,
) -> Result<CdrWriter> {
    let running = Arc::new(Running {
        processor,
        stream,
        state: Mutex::new(State {
            config: config.clone(),
            ship_to: None,
            retiring: Vec::new(),
        }),
    });
    let (parts, ship_to) = running.start(config)?;
    running.state().ship_to = ship_to;
    Ok(CdrWriter::from_parts(parts))
}

/// Take a changed `[cdr]` while the node runs (`docs/LIVE_SETTINGS.md`
/// L2). Within the same spool, the segment size, sync interval and
/// dead-letter age are taken from the next append, sync and pruning, and
/// the sink and batch from the next batch. A different `spool_dir` (or
/// none) starts a new spool for the records written from now; the old one
/// is shipped until empty and let go, so no record is stranded. A
/// configuration that cannot be started leaves everything as it was.
pub fn reconfigure(writer: &CdrWriter, now: &NodeConfig) -> Result<()> {
    let parts = writer.parts();
    let running = parts.running.clone().ok_or_else(|| {
        Error::Sink("this writer was not started from [cdr]; nothing to change".into())
    })?;
    let was = running.state().config.clone();
    if was == *now {
        return Ok(());
    }
    running.check(now)?;
    match (&parts.spool, &now.spool_dir) {
        (Some(spool), Some(dir)) if spool.dir() == dir.as_path() => {
            spool.set_config(&spool_config(now));
            spool.set_dead_letter_age(dead_letter_age(now));
            let to = ShipTo {
                sink: running.sink(now, spool)?,
                batch: now.ship_batch.max(1),
            };
            if let Some(slot) = &running.state().ship_to {
                slot.set(to);
            }
            info!(sink = now.sink_name(), "CDR spool settings changed");
        }
        _ => {
            if let Some(dir) = &now.spool_dir {
                let mut state = running.state();
                state
                    .retiring
                    .retain(|s| s.status().is_ok_and(|s| s.pending_bytes > 0));
                if state.retiring.iter().any(|s| s.dir() == dir.as_path()) {
                    return Err(Error::Sink(format!(
                        "{} is still being shipped from since it was let go; set it again once it is empty",
                        dir.display()
                    )));
                }
            }
            let (new_parts, ship_to) = running.start(now)?;
            writer.replace(new_parts);
            let mut state = running.state();
            state.ship_to = ship_to;
            if let Some(old) = &parts.spool {
                old.retire();
                info!(dir = %old.dir().display(), "CDR spool let go: shipped until empty");
                state.retiring.push(old.clone());
            }
        }
    }
    running.state().config = now.clone();
    Ok(())
}

/// How a node side was started: what it needs to start again.
pub(crate) struct Running {
    processor: Option<Arc<Processor>>,
    stream: Option<Arc<dyn Sink>>,
    state: Mutex<State>,
}

struct State {
    config: NodeConfig,
    /// The shipper's slot, for the spool written to now.
    ship_to: Option<Slot<ShipTo>>,
    /// Spools let go and maybe still shipping.
    retiring: Vec<Spool>,
}

fn spool_config(config: &NodeConfig) -> SpoolConfig {
    SpoolConfig {
        fsync_interval: Duration::from_millis(config.fsync_interval_ms.max(1)),
        segment_bytes: config.segment_bytes.max(4096),
    }
}

fn dead_letter_age(config: &NodeConfig) -> Duration {
    Duration::from_secs(u64::from(config.dead_letter_days.max(1)) * 86_400)
}

impl NodeConfig {
    fn sink_name(&self) -> &'static str {
        match self.sink {
            SinkKind::Local => "local",
            SinkKind::Stream => "stream",
        }
    }
}

fn needs_processor() -> Error {
    Error::Sink(
        "this node has no database: its records need [cdr] spool_dir and sink = \"stream\"".into(),
    )
}

impl Running {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What `config` needs that this node may not have.
    fn check(&self, config: &NodeConfig) -> Result<()> {
        if config.sink == SinkKind::Stream && config.spool_dir.is_none() {
            return Err(Error::Sink(
                "[cdr] sink = \"stream\" needs a spool_dir: the spool is what stands between a call and the stream".into(),
            ));
        }
        if config.spool_dir.is_none() && self.processor.is_none() {
            return Err(needs_processor());
        }
        if config.spool_dir.is_some() {
            match config.sink {
                SinkKind::Local if self.processor.is_none() => return Err(needs_processor()),
                SinkKind::Stream if self.stream.is_none() => {
                    return Err(Error::Sink(
                        "[cdr] sink = \"stream\" needs storage.redis_url on this node".into(),
                    ))
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The sink `config` ships `spool` to.
    fn sink(&self, config: &NodeConfig, spool: &Spool) -> Result<Arc<dyn Sink>> {
        Ok(match config.sink {
            SinkKind::Local => Arc::new(
                LocalSink::new(Arc::clone(
                    self.processor.as_ref().ok_or_else(needs_processor)?,
                ))
                .with_dead_letters(spool.clone()),
            ),
            SinkKind::Stream => self.stream.clone().ok_or_else(|| {
                Error::Sink("[cdr] sink = \"stream\" needs storage.redis_url on this node".into())
            })?,
        })
    }

    /// Open `config`'s spool and start its tasks, or write directly.
    fn start(self: &Arc<Self>, config: &NodeConfig) -> Result<(Parts, Option<Slot<ShipTo>>)> {
        self.check(config)?;
        let Some(dir) = &config.spool_dir else {
            warn!("No [cdr] spool_dir configured: records go straight to the database and are lost if it refuses them");
            let parts = Parts {
                direct: Some(Arc::clone(
                    self.processor.as_ref().ok_or_else(needs_processor)?,
                )),
                running: Some(Arc::clone(self)),
                ..Parts::default()
            };
            return Ok((parts, None));
        };
        let spool = Spool::open(dir, spool_config(config))?;
        let status = spool.status()?;
        // On the service beacon for the admin's thresholds (docs/SNMP.md
        // §2.4): what waits to be shipped, and how long the oldest has.
        spool.report_gauges();
        info!(
            dir = %dir.display(),
            pending_bytes = status.pending_bytes,
            segments = status.segments,
            "CDR spool open"
        );
        // Calls that were up when the last run stopped: written now, ended
        // when that run last looked (`crate::open`).
        match crate::open::OpenRecords::at(dir) {
            Ok(open) => {
                let recovered = open.recover(|record| match spool.append(&record) {
                    Ok(()) => true,
                    Err(e) => {
                        warn!(call_id = %record.call_id, error = %e, "An open record could not be spooled");
                        false
                    }
                });
                if recovered > 0 {
                    warn!(
                        recovered,
                        "Calls were up when this node last stopped; their records are written as ended then"
                    );
                }
            }
            Err(e) => warn!(error = %e, "The open records could not be read"),
        }
        let sink = self.sink(config, &spool)?;
        spool.start_fsync();
        spool.start_dead_letter_pruning(dead_letter_age(config));
        info!(sink = sink.name(), "CDR shipper sink");
        let ship_to = Slot::new(ShipTo {
            sink,
            batch: config.ship_batch.max(1),
        });
        Shipper::spawn_to(spool.clone(), ship_to.clone(), ShipperConfig::default());
        let mut parts = Parts::spooled(spool, self.processor.clone());
        parts.running = Some(Arc::clone(self));
        Ok((parts, Some(ship_to)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processor::tests::{record, MemStore};

    async fn stored(store: &MemStore, n: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while store.records.lock().unwrap().len() < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} of {n} records stored",
                store.records.lock().unwrap().len()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_new_spool_dir_loses_no_record_and_a_bad_change_keeps_the_old() {
        let store = Arc::new(MemStore::default());
        let processor = Arc::new(Processor::new(store.clone(), None));
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut config = NodeConfig {
            spool_dir: Some(a.path().to_path_buf()),
            ..NodeConfig::default()
        };
        let writer = start_node(&config, Some(processor), None).unwrap();
        let held = writer.clone();
        writer.write(record("sip:one@x"));

        // Within the spool: taken in place.
        config.ship_batch = 7;
        config.segment_bytes = 8192;
        reconfigure(&writer, &config).unwrap();
        assert_eq!(writer.spool().unwrap().dir(), a.path());

        // Another directory: records from now go there, the old one ships.
        config.spool_dir = Some(b.path().to_path_buf());
        reconfigure(&writer, &config).unwrap();
        assert_eq!(held.spool().unwrap().dir(), b.path(), "clones follow");
        held.write(record("sip:two@x"));
        stored(&store, 2).await;

        // The stream with no Redis: refused, and nothing changes.
        let mut stream = config.clone();
        stream.sink = SinkKind::Stream;
        assert!(reconfigure(&writer, &stream).is_err());
        assert_eq!(writer.spool().unwrap().dir(), b.path());

        // No spool: straight to the processor.
        config.spool_dir = None;
        reconfigure(&writer, &config).unwrap();
        assert!(writer.spool().is_none());
        writer.write(record("sip:three@x"));
        stored(&store, 3).await;
    }
}
