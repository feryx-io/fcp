//! What the rest of the platform must hear from the SBC reaches it
//! (2026-12-26): a carrier trunk going down, and the SBC's drain, are on
//! the cluster's event stream, so the events server makes webhooks and
//! SNMP traps (`fcpTrunkDown`, `fcpNodeDraining`) of them. Before, every
//! event the SBC raised stayed in the SBC. Skipped without
//! `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::{on_the_event_stream, private_redis_url};
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-sbc");

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trunk_going_down_and_a_drain_reach_the_cluster() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    // A carrier that never answers: a socket held open and never read.
    let carrier = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let carrier_addr = carrier.local_addr().unwrap();
    let sip = free_port();
    let http = free_port();
    let node_id = format!("sbc-events-{}", uuid::Uuid::new_v4().simple());
    let config = format!(
        r#"redis_url = "{redis}"

[service]
node_id = "{node_id}"
drain_wait_secs = 0

[core]
external_domain = "smoke.example.com"

[core.storage]
enabled = true
database_url = "{db}"

[[core.trunks]]
name = "silent-carrier"
enabled = true
direction = "downstream"
hosts = ["{carrier_addr}"]
priority = 1
weight = 100
register = false
max_concurrent_calls = 0

[core.trunks.failover]
max_failures = 1
recovery_interval_secs = 30
health_check_enabled = true
health_check_interval_secs = 1
"#,
        db = db.url(),
    );
    let bind = format!("127.0.0.1:{sip}");
    let health = format!("127.0.0.1:{http}");
    let _sbc = Service::start_with(
        "fcp-sbc",
        BIN,
        &config,
        &loopback(http, "/health"),
        &[
            ("FCP_SBC_BIND", bind.as_str()),
            ("FCP_SBC_HEALTH_BIND", health.as_str()),
        ],
    )
    .await;

    // The first probe goes at once and times out after five seconds.
    let changed = on_the_event_stream(
        &redis,
        "trunk",
        "health_changed",
        Duration::from_secs(30),
        |e| e["node_id"] == node_id.as_str() && e["event"]["trunk_name"] == "silent-carrier",
    )
    .await;
    let first = changed
        .first()
        .expect("the trunk's health change is on the cluster's stream");
    assert_eq!(first["event"]["status"], "down", "{first}");
    assert_eq!(
        first["event"]["node_id"],
        node_id.as_str(),
        "named after the SBC that probed: {first}"
    );

    let (code, body) = smoke::http_post(&loopback(http, "/drain"), "{}")
        .await
        .expect("drain answers");
    assert_eq!(code, 200, "{body}");
    let draining = on_the_event_stream(
        &redis,
        "system",
        "node_draining",
        Duration::from_secs(10),
        |e| e["event"]["node_id"] == node_id.as_str(),
    )
    .await;
    assert_eq!(draining.len(), 1, "the drain is on the cluster's stream");

    // Its calls are its own: none of its events but these went out.
    let calls = on_the_event_stream(&redis, "call", "initiated", Duration::ZERO, |_| true).await;
    assert!(calls.is_empty(), "{calls:?}");

    drop(carrier);
    db.drop_db().await;
}
