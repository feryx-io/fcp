//! The SNMP event emitter (`docs/SNMP.md` §2.2, §2.6, N2b) against the
//! running events server: events put on the Redis stream as a node puts
//! them there reach a stand-in manager as typed traps, alarms raised once
//! and cleared once, flapping held and let go, the default filter leaving
//! the busy families out, a rate limit dropping and saying so, and an
//! unanswered inform raising `fcpDestinationUnreachable` toward the others.
//! Needs `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`; skipped
//! otherwise.

use fcp_core::snmp::{
    SnmpAuth, SnmpDestination, SnmpFilter, SnmpNotify, SnmpPrivacy, SnmpStore, SnmpUser,
    SnmpVersion,
};
use fcp_events::{CallDirection, CallEvent, EventPublisher, PlatformEvent, TrunkEvent, UserEvent};
use fcp_snmp::{AuthProtocol, PrivProtocol, UsmUser};
use fcp_storage_redis::event_bus::RedisEventBus;
use fcp_storage_redis::{RedisConfig, RedisStorage};
use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{free_port, loopback};
use fcp_testkit::snmp::{StandInManager, Taken};
use fcp_testkit::{Seed, Service, TestDatabase};
use std::time::{Duration, SystemTime};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-events-server");

fn destination(id: &str, name: &str, manager: &StandInManager) -> SnmpDestination {
    SnmpDestination {
        id: id.into(),
        name: name.into(),
        host: "127.0.0.1".into(),
        port: manager.addr().port(),
        version: SnmpVersion::V2c,
        community: Some("public-noc".into()),
        user: None,
        notify: SnmpNotify::Trap,
        timeout_ms: 300,
        retries: 0,
        filter: SnmpFilter::default(),
        rate_per_sec: 50,
        burst: 200,
        enabled: true,
    }
}

fn trunk(status: &str, previous: &str) -> PlatformEvent {
    trunk_named("t-7", status, previous)
}

fn trunk_named(id: &str, status: &str, previous: &str) -> PlatformEvent {
    PlatformEvent::Trunk(TrunkEvent::HealthChanged {
        trunk_id: id.into(),
        trunk_name: "carrier".into(),
        tenant_id: None,
        status: status.into(),
        previous: previous.into(),
        consecutive_failures: 3,
        node_id: "sbc-1".into(),
        timestamp: SystemTime::now(),
    })
}

/// Waits for what `manager` has taken to satisfy `check`.
async fn until(
    manager: &StandInManager,
    within: Duration,
    check: impl Fn(&[Taken]) -> bool,
) -> bool {
    let deadline = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < deadline {
        if check(&manager.taken()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    check(&manager.taken())
}

/// Unless `cond` holds, stops the server and fails with its log.
macro_rules! ensure {
    ($server:ident, $cond:expr, $($msg:tt)+) => {
        if !$cond {
            let logs = $server.take().expect("running").stop().await;
            panic!("{}\n--- events server ---\n{logs}", format!($($msg)+));
        }
    };
}

fn count(taken: &[Taken], name: &str) -> usize {
    taken.iter().filter(|t| t.is(name)).count()
}

#[tokio::test]
async fn events_become_traps_alarms_pair_and_damp_and_limits_hold() {
    let (Some(redis_url), Some(db)) = (private_redis_url(), TestDatabase::create().await) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), "snmp.local").await;
    let storage = seed.storage();

    // The NOC: v3 informs, authPriv. The audit box: v2c traps, slow.
    let noc_user = UsmUser::new(
        "noc",
        AuthProtocol::Sha256,
        "auth-secret-1",
        Some((PrivProtocol::Aes128, "priv-secret-1")),
    )
    .unwrap();
    let noc = StandInManager::start(&[], vec![noc_user]).await;
    let audit = StandInManager::start(&["public-noc"], Vec::new()).await;
    let mut noc_dest = destination("snmp-noc", "NOC", &noc);
    noc_dest.version = SnmpVersion::V3;
    noc_dest.community = None;
    noc_dest.user = Some(SnmpUser {
        name: "noc".into(),
        auth: SnmpAuth::Sha256,
        auth_password: "auth-secret-1".into(),
        privacy: SnmpPrivacy::Aes128,
        privacy_password: "priv-secret-1".into(),
    });
    noc_dest.notify = SnmpNotify::Inform;
    // No retries, so an inform answered late is never counted twice; a
    // second for each exchange (discovery, then the inform), as a busy
    // runner can take more than the default's 300 ms to answer one.
    noc_dest.timeout_ms = 1000;
    noc_dest.retries = 0;
    let mut audit_dest = destination("snmp-audit", "Audit", &audit);
    audit_dest.filter.include = vec!["user.*".into()];
    audit_dest.filter.exclude = vec!["trunk.*".into()];
    storage.put_snmp_destination(&noc_dest, None).await.unwrap();
    storage
        .put_snmp_destination(&audit_dest, None)
        .await
        .unwrap();

    let redis = RedisStorage::new(RedisConfig {
        url: redis_url.clone(),
        key_prefix: "fcp:".to_string(),
    })
    .await
    .expect("Redis");
    let bus = RedisEventBus::new(redis, "sbc-1".to_string());
    // On the stream before the emitter's group exists: history, not news.
    bus.publish(trunk("down", "healthy")).await.unwrap();

    let http = free_port();
    let config = format!(
        r#"[service]
node_id = "snmp-events"

[auth]
token = "snmp-token"

[websocket]
bind_address = "127.0.0.1:{http}"

[event_bus]
bus_type = "redis"
redis_url = "{redis_url}"
claim_idle_secs = 3

[webhook]
enabled = true
database_url = "{db}"

[snmp]
refresh_secs = 1
flap_raises = 2
flap_window_secs = 600
flap_quiet_secs = 2
dropped_report_secs = 1

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
    );
    let mut server =
        Some(Service::start("events-server", BIN, &config, &loopback(http, "/health")).await);

    // Up and reading: a user made reaches the audit box (its filter takes
    // `user.*`) and the NOC (the default sends it), as the generic
    // notification. The trunk down from before the group is not sent.
    let tenant = seed.tenant_id;
    let user_created = || {
        PlatformEvent::User(UserEvent::Created {
            user_id: "u-1".into(),
            username: "alice".into(),
            tenant_id: tenant,
            timestamp: SystemTime::now(),
        })
    };
    // Published until both have one: the audit box's trap comes at once,
    // the NOC's inform after its engine's discovery.
    let mut ready = false;
    for _ in 0..60 {
        bus.publish(user_created()).await.unwrap();
        let both = |t: &[Taken]| count(t, "user.created") > 0;
        if until(&audit, Duration::from_millis(500), both).await
            && until(&noc, Duration::from_millis(1500), both).await
        {
            ready = true;
            break;
        }
    }
    ensure!(
        server,
        ready,
        "user.created did not reach both managers (audit took {}, the NOC {}; the NOC refused {:?})",
        audit.taken().len(),
        noc.taken().len(),
        noc.refused()
    );
    let generic = audit
        .taken()
        .into_iter()
        .find(|t| t.is("user.created"))
        .unwrap();
    assert_eq!(
        generic.object("fcpTenantId"),
        Some(tenant.to_string().as_str())
    );
    assert_eq!(generic.object("fcpNodeId"), Some("sbc-1"));
    assert!(generic.object("fcpEventDetails").unwrap().contains("alice"));
    assert_eq!(count(&noc.taken(), "fcpTrunkDown"), 0, "history was sent");

    // A call is a busy family: the default leaves it out.
    bus.publish(PlatformEvent::Call(CallEvent::Initiated {
        call_id: fcp_core::CallId::new(),
        tenant_id: tenant,
        from: "sip:a@snmp.local".into(),
        to: "sip:b@snmp.local".into(),
        direction: CallDirection::Outbound,
        timestamp: SystemTime::now(),
        trunk_name: None,
        trunk_id: None,
        node_id: None,
    }))
    .await
    .unwrap();

    // The trunk goes down, again, then up: one raise, one clear.
    bus.publish(trunk("down", "healthy")).await.unwrap();
    bus.publish(trunk("down", "down")).await.unwrap();
    bus.publish(trunk("healthy", "down")).await.unwrap();
    ensure!(
        server,
        until(&noc, Duration::from_secs(10), |t| count(t, "fcpTrunkUp")
            == 1)
        .await,
        "the trunk's alarm was not raised and cleared: {:?}",
        noc.taken()
            .iter()
            .map(|t| t.trap_oid().map(<[u32]>::to_vec))
            .collect::<Vec<_>>()
    );
    let taken = noc.taken();
    assert_eq!(count(&taken, "fcpTrunkDown"), 1);
    assert_eq!(count(&taken, "call.initiated"), 0);
    let down = taken.iter().find(|t| t.is("fcpTrunkDown")).unwrap();
    assert!(down.encrypted && down.authenticated);
    assert_eq!(down.object("fcpAlarmId"), Some("fcpTrunkDown/t-7@sbc-1"));
    assert_eq!(down.number("fcpSeverity"), Some(4));
    assert_eq!(down.object("fcpTrunkName"), Some("carrier"));
    assert_eq!(down.object("fcpNodeId"), Some("sbc-1"));
    let up = taken.iter().find(|t| t.is("fcpTrunkUp")).unwrap();
    assert_eq!(up.object("fcpAlarmId"), Some("fcpTrunkDown/t-7@sbc-1"));
    assert_eq!(up.number("fcpSeverity"), Some(1));
    // The audit box's filter leaves trunks out.
    assert_eq!(count(&audit.taken(), "fcpTrunkDown"), 0);

    // Flapping: raised a third time within the window, its clear is held,
    // then sent once it has stayed clear.
    bus.publish(trunk("down", "healthy")).await.unwrap();
    bus.publish(trunk("healthy", "down")).await.unwrap();
    bus.publish(trunk("down", "healthy")).await.unwrap();
    bus.publish(trunk("healthy", "down")).await.unwrap();
    assert!(
        until(&noc, Duration::from_secs(10), |t| count(t, "fcpTrunkDown")
            == 3)
        .await
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        count(&noc.taken(), "fcpTrunkUp"),
        2,
        "the flapping clear was sent at once"
    );
    let held = storage.list_snmp_alarms(true, 10).await.unwrap();
    assert!(held.iter().any(|a| a.flapping), "{held:?}");
    ensure!(
        server,
        until(&noc, Duration::from_secs(15), |t| count(t, "fcpTrunkUp")
            == 3)
        .await,
        "the flapping alarm was never let go"
    );
    assert!(storage.list_snmp_alarms(true, 10).await.unwrap().is_empty());

    // A rate limit: the audit box at one a second with room for two; what
    // it drops is counted and reported to it.
    audit_dest.rate_per_sec = 1;
    audit_dest.burst = 2;
    storage
        .put_snmp_destination(&audit_dest, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    for _ in 0..30 {
        bus.publish(user_created()).await.unwrap();
    }
    ensure!(
        server,
        until(&audit, Duration::from_secs(15), |t| count(
            t,
            "fcpTrapsDropped"
        ) > 0)
        .await,
        "no fcpTrapsDropped"
    );
    let report = audit
        .taken()
        .into_iter()
        .find(|t| t.is("fcpTrapsDropped"))
        .unwrap();
    assert_eq!(report.object("fcpDestinationName"), Some("Audit"));
    assert!(report.number("fcpDroppedCount").unwrap() > 0);
    assert_eq!(report.object("fcpNodeId"), Some("snmp-events"));

    // The NOC stops answering: its inform runs out of tries, and the audit
    // box (the default takes every alarm) hears it is unreachable; when it
    // answers again, that it is back.
    audit_dest.rate_per_sec = 50;
    audit_dest.burst = 200;
    storage
        .put_snmp_destination(&audit_dest, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    noc.set_silent(true);
    bus.publish(trunk_named("t-8", "down", "healthy"))
        .await
        .unwrap();
    ensure!(
        server,
        until(&audit, Duration::from_secs(10), |t| count(
            t,
            "fcpDestinationUnreachable"
        ) == 1)
        .await,
        "no fcpDestinationUnreachable"
    );
    let unreachable = audit
        .taken()
        .into_iter()
        .find(|t| t.is("fcpDestinationUnreachable"))
        .unwrap();
    assert_eq!(
        unreachable.object("fcpAlarmId"),
        Some("fcpDestinationUnreachable/snmp-noc")
    );
    noc.set_silent(false);
    bus.publish(trunk_named("t-8", "healthy", "down"))
        .await
        .unwrap();
    ensure!(
        server,
        until(&audit, Duration::from_secs(10), |t| count(
            t,
            "fcpDestinationReachable"
        ) == 1)
        .await,
        "no fcpDestinationReachable"
    );

    // What was sent is kept for the page.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let kept = storage
        .list_snmp_deliveries("snmp-audit", 1000)
        .await
        .unwrap();
    assert!(kept.iter().any(|d| d.outcome == "dropped"), "{kept:?}");
    assert!(kept.iter().all(|d| d.sender == "snmp-events"));
    let noc_kept = storage
        .list_snmp_deliveries("snmp-noc", 1000)
        .await
        .unwrap();
    assert!(noc_kept.iter().any(|d| d.outcome == "acknowledged"));
    assert!(noc_kept.iter().any(|d| d.outcome == "failed"));

    let metrics = reqwest::get(format!("http://127.0.0.1:{http}/metrics"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        metrics.contains("fcp_snmp_traps_total{destination=\"NOC\",outcome=\"acknowledged\"}"),
        "{metrics}"
    );
    server.take().expect("running").stop().await;
    db.drop_db().await;
}

/// A threshold crossed while the events server is down
/// (`docs/DEEP_TESTING_2.md` D5): the admin's event waits on the stream,
/// and once the server is back the manager is sent the alarm, once.
#[tokio::test]
async fn a_threshold_crossed_while_the_events_server_is_down_is_trapped_when_it_returns() {
    use fcp_events::SystemEvent;
    let (Some(redis_url), Some(db)) = (private_redis_url(), TestDatabase::create().await) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), "snmp.local").await;
    let noc = StandInManager::start(&["public-noc"], Vec::new()).await;
    seed.storage()
        .put_snmp_destination(&destination("snmp-noc", "NOC", &noc), None)
        .await
        .unwrap();
    let redis = RedisStorage::new(RedisConfig {
        url: redis_url.clone(),
        key_prefix: "fcp:".to_string(),
    })
    .await
    .expect("Redis");
    let bus = RedisEventBus::new(redis, "fcp-admin".to_string());
    let http = free_port();
    let config = format!(
        r#"[service]
node_id = "snmp-events-down"

[auth]
token = "snmp-token"

[websocket]
bind_address = "127.0.0.1:{http}"

[event_bus]
bus_type = "redis"
redis_url = "{redis_url}"
claim_idle_secs = 3

[webhook]
enabled = true
database_url = "{db}"

[snmp]
refresh_secs = 1

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
    );
    let health = loopback(http, "/health");
    let start = || Service::start("events-server", BIN, &config, &health);
    let high = |value: u64| {
        PlatformEvent::System(SystemEvent::ProcessResourceHigh {
            service_id: "cm-01".into(),
            kind: "call_manager".into(),
            host: "node-a".into(),
            site_id: None,
            resource: "memory".into(),
            value,
            threshold: 90,
            timestamp: SystemTime::now(),
        })
    };

    // A first run makes the emitter's group, as a deployment's has long
    // since; a trunk alarm shows it is reading.
    let mut server = Some(start().await);
    let mut reading = false;
    for _ in 0..60 {
        bus.publish(trunk("down", "healthy")).await.unwrap();
        if until(&noc, Duration::from_millis(500), |t| {
            count(t, "fcpTrunkDown") > 0
        })
        .await
        {
            reading = true;
            break;
        }
    }
    ensure!(server, reading, "the emitter never sent the trunk alarm");
    server.take().unwrap().stop().await;

    // Down: the admin's judgement lands on the stream and waits.
    bus.publish(high(97)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(count(&noc.taken(), "fcpProcessResourceHigh"), 0);

    // Back: the alarm is sent, once.
    server = Some(start().await);
    ensure!(
        server,
        until(&noc, Duration::from_secs(20), |t| {
            count(t, "fcpProcessResourceHigh") > 0
        })
        .await,
        "the threshold crossed while the server was down never became a trap: {:?}",
        noc.taken()
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    ensure!(
        server,
        count(&noc.taken(), "fcpProcessResourceHigh") == 1,
        "sent more than once: {:?}",
        noc.taken()
    );
    server.take().unwrap().stop().await;
    db.drop_db().await;
}
