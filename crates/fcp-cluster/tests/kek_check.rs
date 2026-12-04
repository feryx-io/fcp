//! A beacon reports the process's key-encryption key as its `kek` check
//! (`docs/KEY_MANAGEMENT.md` K2): from the status the storage registered,
//! never required, so a KEK that stops answering makes the service degraded
//! and not unready. Its own test binary, since the status is the process's.
//! Gated on `FCP_TEST_REDIS_URL`; skipped with a notice when unset.

use fcp_cluster::{ServiceBeacon, ServiceIdentity};
use fcp_core::service_health::{KekStatus, ServiceState};
use fcp_storage_redis::{RedisConfig, RedisStorage};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Kek(Mutex<Result<(), String>>);

impl KekStatus for Kek {
    fn kek_status(&self) -> Result<(), String> {
        self.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn a_beacon_reports_the_kek_and_is_degraded_not_unready_without_it() {
    let Ok(url) = std::env::var("FCP_TEST_REDIS_URL") else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping the KEK check test");
        return;
    };
    let config = RedisConfig {
        url,
        key_prefix: format!("kek-{}:", uuid::Uuid::new_v4().simple()),
    };
    let storage = RedisStorage::new(config.clone()).await.unwrap();
    let kek = Arc::new(Kek(Mutex::new(Ok(()))));
    fcp_core::service_health::set_kek_status(Arc::clone(&kek) as Arc<dyn KekStatus>);

    let handle = ServiceBeacon::new(ServiceIdentity::new("cm-01", "call_manager"))
        .with_intervals(Duration::from_millis(200), 2)
        .start(config);
    let health = handle.health();

    let seen = |ok: bool, state: ServiceState| {
        let storage = &storage;
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let r = ServiceBeacon::read_all(storage)
                    .await
                    .unwrap()
                    .into_iter()
                    .find(|r| r.id == "cm-01");
                if let Some(r) = &r {
                    if r.state == state
                        && r.checks
                            .iter()
                            .any(|c| c.name == "kek" && c.ok == ok && !c.required)
                    {
                        return r.clone();
                    }
                }
                assert!(tokio::time::Instant::now() < deadline, "{r:?}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };

    seen(true, ServiceState::Serving).await;
    *kek.0.lock().unwrap() = Err(
        "gcp-kms:projects/p/locations/l/keyRings/r/cryptoKeys/k: Decrypt: PERMISSION_DENIED".into(),
    );
    let r = seen(false, ServiceState::Degraded).await;
    let c = r.checks.iter().find(|c| c.name == "kek").unwrap();
    assert!(c.error.as_deref().unwrap().starts_with("gcp-kms:"), "{c:?}");
    assert!(
        health.ready(),
        "a failing KEK took the service out of /ready"
    );
    *kek.0.lock().unwrap() = Ok(());
    seen(true, ServiceState::Serving).await;
    handle.shutdown().await;
}
