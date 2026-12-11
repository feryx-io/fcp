//! Which destinations are emergency numbers
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9f2).
//!
//! The gateway serves every tenant, so it treats as an emergency call
//! whatever any tenant's emergency configuration says is one, with the
//! platform's defaults: the admin gives it every tenant's lists together
//! (`GET /internal/v1/emergency-numbers`, by `[settings] token`), read in a
//! task of its own and never waited on at start. Beside them stay the
//! file's `[e911]` lists until they moved (the defaults after). A failed
//! read keeps what was read last; the call manager the call goes through
//! classifies it again against its tenant's own.

use fcp_core::e911::{EmergencyKind, EmergencyNumberLists};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tracing::{info, warn};

/// The file's lists and the tenants' as the admin last gave them.
#[derive(Debug, Clone)]
pub struct EmergencyNumbers {
    file: EmergencyNumberLists,
    stored: Arc<RwLock<Option<EmergencyNumberLists>>>,
}

impl EmergencyNumbers {
    pub fn new(file: EmergencyNumberLists) -> Self {
        Self {
            file,
            stored: Arc::new(RwLock::new(None)),
        }
    }

    /// The tenants' lists, as the admin gave them. Whether they changed.
    pub fn set_stored(&self, lists: EmergencyNumberLists) -> bool {
        let mut stored = self.stored.write().unwrap_or_else(|e| e.into_inner());
        let changed = stored.as_ref() != Some(&lists);
        *stored = Some(lists);
        changed
    }

    /// Whether the admin's lists have been read.
    pub fn from_admin(&self) -> bool {
        self.stored
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Every list classified by: the file's, then the tenants'.
    pub fn lists(&self) -> EmergencyNumberLists {
        let mut out = EmergencyNumberLists::default();
        out.add(&self.file);
        if let Some(stored) = self
            .stored
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            out.add(stored);
        }
        out
    }

    pub fn classify(&self, destination: &str) -> Option<EmergencyKind> {
        self.lists().classifier().classify(destination)
    }
}

/// Keep `numbers` up to date from the admin at `admin_url`, every `every`
/// once read (every five seconds until then).
pub fn spawn_fetch(
    numbers: EmergencyNumbers,
    admin_url: String,
    token: String,
    every: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let url = format!(
            "{}{}",
            admin_url.trim_end_matches('/'),
            fcp_settings::delivery::EMERGENCY_NUMBERS_PATH
        );
        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
        {
            Ok(http) => http,
            Err(e) => {
                warn!(error = %e, "Emergency numbers: no HTTP client; the file's lists alone");
                return;
            }
        };
        let mut warned = false;
        loop {
            let read = async {
                let res = http.get(&url).bearer_auth(&token).send().await?;
                res.error_for_status()?.json::<EmergencyNumberLists>().await
            }
            .await;
            match read {
                Ok(lists) => {
                    let first = !numbers.from_admin();
                    if numbers.set_stored(lists.clone()) || first {
                        info!(
                            emergency_numbers = ?lists.emergency_numbers,
                            test_numbers = ?lists.test_numbers,
                            dial_prefixes = ?lists.dial_prefixes,
                            "Emergency numbers: every tenant's, from the admin"
                        );
                    }
                    warned = false;
                }
                Err(e) => {
                    if !warned {
                        warn!(error = %e, "Emergency numbers: not read from the admin; classifying by what was read before (the file's lists until the first read)");
                        warned = true;
                    }
                }
            }
            let wait = if numbers.from_admin() {
                every
            } else {
                Duration::from_secs(5)
            };
            tokio::time::sleep(wait).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_lists_and_the_tenants_classify_together() {
        let numbers = EmergencyNumbers::new(EmergencyNumberLists::defaults());
        assert_eq!(numbers.classify("911"), Some(EmergencyKind::Live));
        assert_eq!(numbers.classify("112"), None);
        assert!(!numbers.from_admin());
        let mut tenants = EmergencyNumberLists::defaults();
        tenants.emergency_numbers.push("112".into());
        assert!(numbers.set_stored(tenants.clone()));
        assert!(!numbers.set_stored(tenants));
        assert!(numbers.from_admin());
        assert_eq!(numbers.classify("9112"), Some(EmergencyKind::Live));
        assert_eq!(numbers.classify("933"), Some(EmergencyKind::Test));
    }
}
