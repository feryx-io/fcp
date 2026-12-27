//! What a standalone registrar does reaches the rest of the platform
//! (2026-12-26): a phone registering here is announced on the cluster's
//! event stream, so the call managers forget the address they had cached
//! for it and the events server makes webhooks and traps of it; and so is
//! the registrar's drain. Before, the registrar published nothing at all.
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::{on_the_event_stream, private_redis_url};
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Phone, Seed, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-registrar");
const TOKEN: &str = "registrar-cluster-events-token";
const REALM: &str = "fcp.local";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_registration_and_a_drain_reach_the_cluster() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    seed.user("alice", "Alice-Passw0rd!", "1001").await;

    let sip = free_port();
    let http = free_port();
    let node_id = "cluster-events-registrar";
    let config = format!(
        r#"[service]
node_id = "{node_id}"
drain_wait_secs = 0

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"

[registrar]
auth_enabled = true
realm = "{REALM}"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "{TOKEN}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
    );
    let _registrar =
        Service::start("fcp-registrar", BIN, &config, &loopback(http, "/health")).await;

    let server = SocketAddr::from(([127, 0, 0, 1], sip));
    let phone = Phone::new("alice", "Alice-Passw0rd!", REALM, server)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);

    let registered = on_the_event_stream(
        &redis,
        "registration",
        "registered",
        Duration::from_secs(10),
        |e| e["node_id"] == node_id && e["event"]["aor"].to_string().contains("alice"),
    )
    .await;
    assert_eq!(
        registered.len(),
        1,
        "alice's registration is on the cluster's stream once"
    );

    let (code, body) = smoke::http_request(
        "POST",
        &loopback(http, "/drain"),
        &[("Authorization", &format!("Bearer {TOKEN}"))],
        Some("{}"),
    )
    .await
    .expect("drain answers");
    assert_eq!(code, 200, "{body}");
    let draining = on_the_event_stream(
        &redis,
        "system",
        "node_draining",
        Duration::from_secs(10),
        |e| e["event"]["node_id"] == node_id,
    )
    .await;
    assert_eq!(draining.len(), 1, "the drain is on the cluster's stream");

    db.drop_db().await;
}
