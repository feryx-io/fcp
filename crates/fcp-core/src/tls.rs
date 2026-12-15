//! TLS identities that reload (`docs/LIVE_SETTINGS.md` §3.2.3).
//!
//! A [`Reloading`] holds something built from files: a rustls server or
//! client configuration, a certificate and key for a resolver. Every
//! [`check_interval`] it reads where its files are (the node's settings, so
//! a changed path is taken) and what they hold (their SHA-256, so a
//! certificate renewed in place by certbot, cert-manager or the compose
//! `certs` service is taken without anyone touching a setting), and builds
//! again when either moved.
//!
//! New connections get the new identity; a connection already made keeps
//! the one it was made with. A build that fails leaves the old value in
//! place and is listed by [`failures`], which the service beacon reports as
//! its `tls` check, until a later build succeeds. It is not tried again
//! until the files or the paths move again.
//!
//! Nothing here knows rustls: what is built is the caller's.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

static INTERVAL_MS: AtomicU64 = AtomicU64::new(5_000);
static ANY: AtomicBool = AtomicBool::new(false);
static FAILURES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
/// Each identity's certificates as last built, by name, then path.
static CERTIFICATES: Mutex<BTreeMap<String, Vec<crate::service_health::CertificateInfo>>> =
    Mutex::new(BTreeMap::new());

/// How often every reloader looks at its paths and files.
pub fn check_interval() -> Duration {
    Duration::from_millis(INTERVAL_MS.load(Ordering::Relaxed))
}

/// Look more often (tests). Takes effect from each reloader's next wait.
pub fn set_check_interval(interval: Duration) {
    INTERVAL_MS.store(interval.as_millis().max(10) as u64, Ordering::Relaxed);
}

/// Whether this process holds a reloader at all: the beacon adds its `tls`
/// check only then.
pub fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// Each reloader whose last build failed, by name, with the error. Empty
/// when every identity in use is the one its files hold.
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

/// Every certificate the process's identities were last built from, and
/// any noted by [`note_certificate`] (`docs/SNMP.md` §2.4): what the
/// service beacon reports.
pub fn certificates() -> Vec<crate::service_health::CertificateInfo> {
    CERTIFICATES
        .lock()
        .map(|c| c.values().flatten().cloned().collect())
        .unwrap_or_default()
}

/// Note a certificate this process uses outside a [`Reloading`] (the
/// STIR/SHAKEN signer's), by name; `None` forgets it.
pub fn note_certificate(name: &str, pem: Option<&[u8]>, path: Option<&str>) {
    let found = pem.and_then(|b| read_certificate(name, b, path));
    if let Ok(mut c) = CERTIFICATES.lock() {
        match found {
            Some(info) => {
                c.insert(name.to_string(), vec![info]);
            }
            None => {
                c.remove(name);
            }
        }
    }
}

/// The first certificate in what a file holds (PEM or DER).
fn read_certificate(
    name: &str,
    bytes: &[u8],
    path: Option<&str>,
) -> Option<crate::service_health::CertificateInfo> {
    use x509_parser::prelude::*;
    let der: Vec<u8> = if bytes.starts_with(b"-----") || bytes.iter().take(64).all(u8::is_ascii) {
        x509_parser::pem::Pem::iter_from_buffer(bytes)
            .filter_map(Result::ok)
            .find(|p| p.label == "CERTIFICATE")?
            .contents
    } else {
        bytes.to_vec()
    };
    let (_, cert) = X509Certificate::from_der(&der).ok()?;
    Some(crate::service_health::CertificateInfo {
        name: name.to_string(),
        path: path.map(str::to_string),
        subject: cert.subject().to_string(),
        not_after: cert.validity().not_after.timestamp().max(0) as u64,
    })
}

/// What the files an identity was built from hold of certificates.
fn note_built(name: &str, files: &[PathBuf]) {
    let found: Vec<_> = files
        .iter()
        .filter_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            read_certificate(name, &bytes, Some(&p.to_string_lossy()))
        })
        .collect();
    if let Ok(mut c) = CERTIFICATES.lock() {
        if found.is_empty() {
            c.remove(name);
        } else {
            c.insert(name.to_string(), found);
        }
    }
}

fn set_failure(name: &str, error: Option<String>) {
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

type Hook<T> = Box<dyn Fn(Arc<T>) + Send + Sync>;

/// A value built from files, rebuilt when they or their paths change.
pub struct Reloading<T> {
    name: Arc<str>,
    swap: Arc<ArcSwap<T>>,
    hooks: Arc<Mutex<Vec<Hook<T>>>>,
}

impl<T> Clone for Reloading<T> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            swap: self.swap.clone(),
            hooks: self.hooks.clone(),
        }
    }
}

impl<T: Send + Sync + 'static> Reloading<T> {
    /// Build `T` from what `source` says now, and keep it current.
    ///
    /// - `source` is read at every check: a node's settings section, or a
    ///   fixed value. A change to what it returns is a rebuild.
    /// - `files` names the files a value is built from; a change to what
    ///   any of them holds (or its appearing or going) is a rebuild.
    /// - `build` makes the value. The first build's error is returned: a
    ///   node that cannot load its identity at startup does not start, as
    ///   before. Later errors keep the old value (see [`failures`]).
    ///
    /// The watch runs on the current Tokio runtime, until the last clone
    /// of the returned value is dropped. Outside a runtime the value is
    /// built once and never reloaded.
    pub fn new<P, S, F, B>(
        name: impl Into<String>,
        source: S,
        files: F,
        build: B,
    ) -> anyhow::Result<Self>
    where
        P: PartialEq + Send + 'static,
        S: Fn() -> P + Send + Sync + 'static,
        F: Fn(&P) -> Vec<PathBuf> + Send + Sync + 'static,
        B: Fn(&P) -> anyhow::Result<T> + Send + Sync + 'static,
    {
        let name: Arc<str> = Arc::from(name.into());
        let params = source();
        let named = files(&params);
        let print = fingerprint(&named);
        let first = build(&params)?;
        note_built(&name, &named);
        let this = Self {
            name: name.clone(),
            swap: Arc::new(ArcSwap::from_pointee(first)),
            hooks: Arc::new(Mutex::new(Vec::new())),
        };
        ANY.store(true, Ordering::Relaxed);
        set_failure(&name, None);

        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return Ok(this);
        };
        let swap = Arc::downgrade(&this.swap);
        let hooks = Arc::downgrade(&this.hooks);
        runtime.spawn(watch(
            name,
            swap,
            hooks,
            (params, print),
            source,
            files,
            build,
        ));
        Ok(this)
    }

    /// The value as it is now. A user keeps the `Arc` for as long as its
    /// work lasts (a handshake, a connection).
    pub fn current(&self) -> Arc<T> {
        self.swap.load_full()
    }

    /// The swap itself, for code that loads it on each use (siphon-rs's
    /// `run_tls_with_swappable_config`).
    pub fn swappable(&self) -> Arc<ArcSwap<T>> {
        self.swap.clone()
    }

    /// Run `hook` with each new value after it is in place: for a holder
    /// that keeps its own copy (axum-server's `RustlsConfig`).
    pub fn on_swap(self, hook: impl Fn(Arc<T>) + Send + Sync + 'static) -> Self {
        if let Ok(mut h) = self.hooks.lock() {
            h.push(Box::new(hook));
        }
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Keep watching for the life of the process, with no holder left: for
    /// a listener whose server keeps its own copy (fed by [`Self::on_swap`]).
    pub fn keep_for_process(self) {
        std::mem::forget(self);
    }
}

/// What each file holds: its SHA-256, or nothing when it cannot be read.
/// What each named file holds, in order.
type Fingerprint = Vec<(PathBuf, Option<[u8; 32]>)>;

fn fingerprint(files: &[PathBuf]) -> Fingerprint {
    files
        .iter()
        .map(|p| {
            let digest = std::fs::read(p).ok().map(|b| Sha256::digest(&b).into());
            (p.clone(), digest)
        })
        .collect()
}

async fn watch<T, P, S, F, B>(
    name: Arc<str>,
    swap: Weak<ArcSwap<T>>,
    hooks: Weak<Mutex<Vec<Hook<T>>>>,
    mut seen: (P, Fingerprint),
    source: S,
    files: F,
    build: B,
) where
    T: Send + Sync + 'static,
    P: PartialEq + Send + 'static,
    S: Fn() -> P + Send + Sync + 'static,
    F: Fn(&P) -> Vec<PathBuf> + Send + Sync + 'static,
    B: Fn(&P) -> anyhow::Result<T> + Send + Sync + 'static,
{
    loop {
        tokio::time::sleep(check_interval()).await;
        let Some(target) = swap.upgrade() else {
            set_failure(&name, None);
            return;
        };
        let params = source();
        let named = files(&params);
        let print = fingerprint(&named);
        if params == seen.0 && print == seen.1 {
            continue;
        }
        let paths_moved = params != seen.0;
        match build(&params) {
            Ok(value) => {
                let value = Arc::new(value);
                target.store(value.clone());
                if let Some(hooks) = hooks.upgrade() {
                    if let Ok(h) = hooks.lock() {
                        for hook in h.iter() {
                            hook(value.clone());
                        }
                    }
                }
                set_failure(&name, None);
                note_built(&name, &named);
                info!(
                    tls = %name,
                    cause = if paths_moved { "settings" } else { "files" },
                    "TLS: identity reloaded; new connections use it"
                );
            }
            Err(e) => {
                let error = format!("{e:#}");
                warn!(tls = %name, error = %error, "TLS: reload failed; the identity in use is kept");
                set_failure(&name, Some(error));
            }
        }
        seen = (params, print);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn certificate(cn: &str, days: u8) -> (String, String) {
        let mut params = rcgen::CertificateParams::new(vec![cn.to_string()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, cn);
        // 1 January 2030, or 1 April (90 days on).
        params.not_after = rcgen::date_time_ymd(2030, if days == 0 { 1 } else { 4 }, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    #[tokio::test]
    async fn the_certificates_an_identity_is_built_from_are_kept_with_their_end() {
        set_check_interval(Duration::from_millis(20));
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("sip.pem");
        let key = dir.path().join("sip.key");
        let (pem, k) = certificate("sip.example.com", 0);
        std::fs::write(&cert, &pem).unwrap();
        std::fs::write(&key, &k).unwrap();
        let (c, kk) = (cert.clone(), key.clone());
        let held = Reloading::new(
            "sip-tls-test",
            || (),
            move |_: &()| vec![c.clone(), kk.clone()],
            |_: &()| Ok(()),
        )
        .unwrap();
        let mine = || {
            certificates()
                .into_iter()
                .filter(|c| c.name == "sip-tls-test")
                .collect::<Vec<_>>()
        };
        // The key file holds none: one certificate, from its file.
        let found = mine();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].subject.contains("CN=sip.example.com"), "{found:?}");
        assert_eq!(found[0].path.as_deref(), Some(cert.to_str().unwrap()));
        let jan_2030 = 1_893_456_000;
        assert_eq!(found[0].not_after, jan_2030);

        // Renewed in place: the new end is kept.
        let (pem, _) = certificate("sip.example.com", 90);
        std::fs::write(&cert, &pem).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while mine()[0].not_after == jan_2030 && std::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(mine()[0].not_after, jan_2030 + 90 * 86_400);

        // One noted by hand, and forgotten.
        note_certificate("stir-shaken-test", Some(pem.as_bytes()), None);
        assert!(certificates().iter().any(|c| c.name == "stir-shaken-test"));
        note_certificate("stir-shaken-test", None, None);
        assert!(!certificates().iter().any(|c| c.name == "stir-shaken-test"));
        drop(held);
    }

    #[tokio::test]
    async fn files_and_paths_are_followed_and_a_failure_keeps_the_old_value() {
        set_check_interval(Duration::from_millis(20));
        let dir = std::env::temp_dir().join(format!("fcp-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pem");
        let b = dir.join("b.pem");
        std::fs::write(&a, "one").unwrap();
        std::fs::write(&b, "two").unwrap();

        let path = Arc::new(Mutex::new(a.clone()));
        let p = path.clone();
        let hooked = Arc::new(AtomicUsize::new(0));
        let h = hooked.clone();
        let r = Reloading::new(
            "test identity",
            move || p.lock().unwrap().clone(),
            |p: &PathBuf| vec![p.clone()],
            |p: &PathBuf| {
                let s = std::fs::read_to_string(p)?;
                anyhow::ensure!(s != "bad", "refused");
                Ok(s)
            },
        )
        .unwrap()
        .on_swap(move |_| {
            h.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(*r.current(), "one");
        let held = r.current();

        let settle = || tokio::time::sleep(Duration::from_millis(150));
        std::fs::write(&a, "one renewed").unwrap();
        settle().await;
        assert_eq!(*r.current(), "one renewed");
        assert_eq!(*held, "one", "a holder keeps what it took");
        assert_eq!(hooked.load(Ordering::SeqCst), 1);

        *path.lock().unwrap() = b.clone();
        settle().await;
        assert_eq!(*r.current(), "two");

        std::fs::write(&b, "bad").unwrap();
        settle().await;
        assert_eq!(*r.current(), "two", "a failed build keeps the old value");
        assert!(failures().iter().any(|(n, _)| n == "test identity"));
        assert!(status().is_err());

        std::fs::write(&b, "three").unwrap();
        settle().await;
        assert_eq!(*r.current(), "three");
        assert!(!failures().iter().any(|(n, _)| n == "test identity"));

        drop(r);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
