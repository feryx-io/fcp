//! Every process says it is there (`docs/SERVICES.md` phase S1), against a
//! real Redis. Gated on `FCP_TEST_REDIS_URL`; skipped with a notice when
//! unset.
//!
//! A beacon is written and refreshed; a failing dependency makes the
//! service degraded but still ready, a failing database makes it not
//! ready; draining is said; a shutdown leaves `stopping` behind, which
//! expires; a beacon started while Redis is away says so and writes once
//! Redis is there.

use fcp_cluster::{Check, ServiceBeacon, ServiceIdentity, ServiceRecord};
use fcp_core::service_health::ServiceState;
use fcp_storage_redis::{RedisConfig, RedisStorage};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn redis_url() -> Option<String> {
    let url = std::env::var("FCP_TEST_REDIS_URL").ok();
    if url.is_none() {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping the service beacon test");
    }
    url
}

fn config(url: &str, prefix: &str) -> RedisConfig {
    RedisConfig {
        url: url.to_string(),
        key_prefix: prefix.to_string(),
    }
}

async fn read(storage: &RedisStorage, id: &str) -> Option<ServiceRecord> {
    ServiceBeacon::read_all(storage)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
}

async fn until(
    what: &str,
    storage: &RedisStorage,
    id: &str,
    check: impl Fn(&Option<ServiceRecord>) -> bool,
) -> Option<ServiceRecord> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let r = read(storage, id).await;
        if check(&r) {
            return r;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {r:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_service_says_what_it_is_how_it_is_and_when_it_stops() {
    let Some(url) = redis_url() else { return };
    let prefix = format!("svc-{}:", uuid::Uuid::new_v4().simple());
    let storage = RedisStorage::new(config(&url, &prefix)).await.unwrap();

    let tts_up = Arc::new(AtomicBool::new(true));
    let db_up = Arc::new(AtomicBool::new(true));
    let draining = Arc::new(AtomicBool::new(false));
    let (t, d, dr) = (tts_up.clone(), db_up.clone(), draining.clone());
    let beacon = ServiceBeacon::new(
        ServiceIdentity::new("vm-01", "voicemail")
            .version("9.9.9")
            .http("10.0.0.5:8083"),
    )
    .check(Check::database(move || {
        let up = d.load(Ordering::Relaxed);
        async move {
            if up {
                Ok(())
            } else {
                Err("timed out".to_string())
            }
        }
    }))
    .check(Check::new("tts", false, move || {
        let up = t.load(Ordering::Relaxed);
        async move {
            if up {
                Ok(())
            } else {
                Err("refused".to_string())
            }
        }
    }))
    .load(|| async { BTreeMap::from([("calls".to_string(), 3)]) })
    .draining(move || dr.load(Ordering::Relaxed))
    .with_intervals(Duration::from_millis(200), 2);
    let handle = beacon.start(config(&url, &prefix));
    let health = handle.health();

    let r = until("serving", &storage, "vm-01", |r| {
        r.as_ref().is_some_and(|r| r.state == ServiceState::Serving)
    })
    .await
    .unwrap();
    assert_eq!(r.kind, "voicemail");
    assert_eq!(r.version, "9.9.9");
    assert_eq!(r.http_address.as_deref(), Some("10.0.0.5:8083"));
    assert_eq!(r.load.get("calls"), Some(&3));
    let names: Vec<_> = r.checks.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"database") && names.contains(&"tts") && names.contains(&"redis"));
    assert!(health.ready());

    // A dependency it can serve without.
    tts_up.store(false, Ordering::Relaxed);
    let r = until("degraded", &storage, "vm-01", |r| {
        r.as_ref()
            .is_some_and(|r| r.state == ServiceState::Degraded)
    })
    .await
    .unwrap();
    let tts = r.checks.iter().find(|c| c.name == "tts").unwrap();
    assert!(!tts.ok && tts.error.as_deref() == Some("refused"));
    assert!(health.ready(), "a dependency's outage is not a refusal");

    // The database it cannot.
    db_up.store(false, Ordering::Relaxed);
    until("database failing", &storage, "vm-01", |r| {
        r.as_ref()
            .is_some_and(|r| r.checks.iter().any(|c| c.name == "database" && !c.ok))
    })
    .await;
    assert!(!health.ready());
    db_up.store(true, Ordering::Relaxed);
    tts_up.store(true, Ordering::Relaxed);

    draining.store(true, Ordering::Relaxed);
    until("draining", &storage, "vm-01", |r| {
        r.as_ref()
            .is_some_and(|r| r.state == ServiceState::Draining)
    })
    .await;

    // A shutdown is said, then expires.
    handle.shutdown().await;
    let r = read(&storage, "vm-01").await.unwrap();
    assert_eq!(r.state, ServiceState::Stopping);
    until("expired", &storage, "vm-01", |r| r.is_none()).await;
}

#[tokio::test]
async fn a_beacon_started_without_redis_writes_once_redis_is_there() {
    let Some(url) = redis_url() else { return };
    let prefix = format!("svc-{}:", uuid::Uuid::new_v4().simple());
    // Nothing listens on port 1.
    let handle = ServiceBeacon::new(ServiceIdentity::new("jobs-01", "jobs"))
        .with_intervals(Duration::from_millis(200), 2)
        .start(config("redis://127.0.0.1:1", &prefix));
    let health = handle.health();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !health.checks().iter().any(|c| c.name == "redis" && !c.ok) {
        assert!(tokio::time::Instant::now() < deadline, "redis said failing");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!health.ready(), "redis is required");
    handle.shutdown().await;

    // And one with Redis there is listed.
    let storage = RedisStorage::new(config(&url, &prefix)).await.unwrap();
    let handle = ServiceBeacon::new(ServiceIdentity::new("jobs-01", "jobs"))
        .with_intervals(Duration::from_millis(200), 2)
        .start(config(&url, &prefix));
    until("listed", &storage, "jobs-01", |r| r.is_some()).await;
    handle.shutdown().await;
}

/// Drain and restart (`docs/CONFIGURATION_IN_DATABASE.md` C3b): a request
/// left for a node is taken once by its beacon, which does what the
/// process restarts by and says `restarting` until its last word; a kind
/// is held for one node at a time and let go when a newer process of the
/// node serves.
#[tokio::test]
async fn a_node_asked_to_restart_takes_the_request_once() {
    use fcp_cluster::settings::{self, Restarting};
    let Some(url) = redis_url() else { return };
    let prefix = format!("svc-{}:", uuid::Uuid::new_v4().simple());
    let storage = RedisStorage::new(config(&url, &prefix)).await.unwrap();

    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let a = asked.clone();
    let handle = ServiceBeacon::new(ServiceIdentity::new("reg-01", "registrar"))
        .on_restart(move || {
            a.fetch_add(1, Ordering::SeqCst);
        })
        .with_intervals(Duration::from_millis(200), 2)
        .start(config(&url, &prefix));
    let first = until("serving", &storage, "reg-01", |r| {
        r.as_ref().is_some_and(|r| r.state == ServiceState::Serving)
    })
    .await
    .unwrap();
    assert!(!first.restarting);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ask = Restarting {
        node: "reg-01".into(),
        kind: "registrar".into(),
        started_at: first.started_at,
        by: "tester".into(),
        at: now,
    };
    assert_eq!(
        settings::request_restart(&storage, &ask).await.unwrap(),
        Ok(())
    );
    // Another of the kind while it restarts: refused, naming it.
    let other = Restarting {
        node: "reg-02".into(),
        ..ask.clone()
    };
    assert_eq!(
        settings::request_restart(&storage, &other).await.unwrap(),
        Err("reg-01".to_string())
    );
    let r = until("restarting", &storage, "reg-01", |r| {
        r.as_ref()
            .is_some_and(|r| r.state == ServiceState::Restarting)
    })
    .await
    .unwrap();
    assert!(r.restarting);
    // Taken once.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        settings::take_restart(&storage, "reg-01").await.unwrap(),
        None
    );
    // Its last word still says so.
    handle.shutdown().await;
    let last = read(&storage, "reg-01").await.unwrap();
    assert_eq!(last.state, ServiceState::Stopping);
    assert!(last.restarting);

    // The kind stays held while only the old process is seen.
    assert!(
        settings::finish_restarts(&storage, std::slice::from_ref(&last))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(settings::restarting(&storage).await.unwrap().len(), 1);
    // A newer process serving lets it go.
    let mut back = last.clone();
    back.started_at = last.started_at + 10;
    back.state = ServiceState::Serving;
    back.restarting = false;
    let done = settings::finish_restarts(&storage, &[back]).await.unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].node, "reg-01");
    assert!(settings::restarting(&storage).await.unwrap().is_empty());
    assert_eq!(
        settings::request_restart(&storage, &other).await.unwrap(),
        Ok(())
    );

    // A request older than the process is not its own.
    let stale = ServiceBeacon::new(ServiceIdentity::new("reg-02", "registrar"))
        .on_restart({
            let a = asked.clone();
            move || {
                a.fetch_add(1, Ordering::SeqCst);
            }
        })
        .with_intervals(Duration::from_millis(200), 2);
    let mut conn = storage.connection();
    let _: () = redis::cmd("SET")
        .arg(storage.key(&settings::restart_key("reg-02")))
        .arg(r#"{"by":"tester","at":1000}"#)
        .query_async(&mut conn)
        .await
        .unwrap();
    let handle = stale.start(config(&url, &prefix));
    until("the second serving", &storage, "reg-02", |r| {
        r.as_ref().is_some_and(|r| r.state == ServiceState::Serving)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        asked.load(Ordering::SeqCst),
        1,
        "a stale request is ignored"
    );
    handle.shutdown().await;
}
