//! Components a setting changes, made again while the process runs
//! (`docs/LIVE_SETTINGS.md` §3.2.1).
//!
//! A [`Slot`] holds a component built from a section of the settings: a
//! TTS service, a routing service, an interval. Its users [`Slot::load`] it
//! at each use and keep the `Arc` for as long as their work lasts (a call
//! holds the TTS service it started with); [`Slot::set`] puts a new one in
//! for what starts next, and the old one is dropped when its last user lets
//! it go.
//!
//! A rebuild that fails leaves the old component in place
//! ([`Slot::rebuild`]) and is listed by [`failures`], which the service
//! beacon reports as its `rebuild` check, until a later build of the same
//! name succeeds.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use tracing::{info, warn};

static ANY: AtomicBool = AtomicBool::new(false);
static FAILURES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// A component kept current: cloned handles share one value.
pub struct Slot<T> {
    inner: Arc<ArcSwap<T>>,
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Slot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Slot").field(&self.load()).finish()
    }
}

impl<T: Default> Default for Slot<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> From<T> for Slot<T> {
    /// A slot nothing changes (a caller whose setting is not live yet, a
    /// test).
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T> Slot<T> {
    pub fn new(value: T) -> Self {
        Self {
            inner: Arc::new(ArcSwap::from_pointee(value)),
        }
    }

    /// What is in the slot now: kept by the caller for as long as its work
    /// lasts.
    pub fn load(&self) -> Arc<T> {
        self.inner.load_full()
    }

    /// Put `value` in for what starts next.
    pub fn set(&self, value: T) {
        self.inner.store(Arc::new(value));
    }

    /// Build again and put the result in, or keep what is there and say
    /// why: `name` is how the beacon's `rebuild` check names it. Returns
    /// whether the slot changed.
    pub async fn rebuild<F, E>(&self, name: &str, build: F) -> bool
    where
        F: std::future::Future<Output = Result<T, E>>,
        E: std::fmt::Display,
    {
        ANY.store(true, Ordering::Relaxed);
        match build.await {
            Ok(value) => {
                self.set(value);
                report(name, None);
                info!(component = name, "Made again with the changed settings");
                true
            }
            Err(e) => {
                let e = format!("{e:#}");
                warn!(component = name, error = %e,
                    "Could not be made with the changed settings; the one before stays");
                report(name, Some(e));
                false
            }
        }
    }
}

impl<T: Clone> Slot<T> {
    /// A copy of what is in the slot.
    pub fn get(&self) -> T {
        (*self.load()).clone()
    }
}

fn report(name: &str, error: Option<String>) {
    if let Ok(mut f) = FAILURES.lock() {
        match error {
            Some(e) => {
                f.insert(name.to_string(), e);
            }
            None => {
                f.remove(name);
            }
        }
    }
}

/// Say that `name`'s last rebuild failed (`Some`) or succeeded (`None`),
/// for a component rebuilt outside a [`Slot`] (a task started again).
pub fn report_rebuild(name: &str, error: Option<String>) {
    ANY.store(true, Ordering::Relaxed);
    report(name, error);
}

/// Whether this process has rebuilt anything: the beacon adds its
/// `rebuild` check only then.
pub fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// Each component whose last rebuild failed, by name, with the error.
pub fn failures() -> Vec<(String, String)> {
    FAILURES
        .lock()
        .map(|f| f.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

/// [`failures`] as one line for a health check: `Ok` when there are none.
pub fn status() -> Result<(), String> {
    let failures = failures();
    if failures.is_empty() {
        return Ok(());
    }
    Err(failures
        .iter()
        .map(|(name, error)| format!("{name}: {error}"))
        .collect::<Vec<_>>()
        .join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_rebuild_keeps_the_value_and_is_reported_until_one_succeeds() {
        let slot = Slot::new(1u32);
        let held = slot.load();
        assert!(
            slot.rebuild("test-slot", async { Ok::<_, String>(2) })
                .await
        );
        assert_eq!(*held, 1, "a holder keeps what it took");
        assert_eq!(slot.get(), 2);

        assert!(
            !slot
                .rebuild("test-slot", async { Err::<u32, _>("no") })
                .await
        );
        assert_eq!(slot.get(), 2);
        assert!(failures()
            .iter()
            .any(|(n, e)| n == "test-slot" && e == "no"));
        assert!(any());

        assert!(
            slot.rebuild("test-slot", async { Ok::<_, String>(3) })
                .await
        );
        assert!(!failures().iter().any(|(n, _)| n == "test-slot"));
        let copy = slot.clone();
        copy.set(4);
        assert_eq!(slot.get(), 4, "clones share one value");
    }
}
