//! What the admin's API changes reaches the call managers (D8, 2026-12-26):
//! a phone's password reset by an administrator works at the next REGISTER.
//! Before, the API announced a change on the admin's own bus alone, so a
//! call manager kept the credentials it had cached for up to a minute and
//! refused the new password — and tenant webhooks and SNMP never heard
//! `user.created` and the rest. An admin, an events server and a call
//! manager on one Redis, as a deployment runs them. Skipped without
//! `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Phone, Seed, Service, TestDatabase};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const TOKEN: &str = "cluster-changes-static-token-0123456789";
const EVENTS_TOKEN: &str = "cluster-changes-events-token-0123456789";
const REALM: &str = "fcp.local";
/// Well inside the call manager's credential cache (60 s).
const SOON: Duration = Duration::from_secs(5);

/// The events of a family and type on the cluster's stream, as JSON.
async fn on_the_stream(redis: &str, family: &str, kind: &str) -> Vec<Value> {
    let client = redis::Client::open(redis).unwrap();
    let mut conn = client.get_multiplexed_async_connection().await.unwrap();
    let entries: Vec<(String, Vec<(String, String)>)> = redis::cmd("XRANGE")
        .arg("fcp:event_stream")
        .arg("-")
        .arg("+")
        .query_async(&mut conn)
        .await
        .unwrap_or_default();
    entries
        .into_iter()
        .flat_map(|(_, fields)| fields.into_iter().map(|(_, v)| v))
        .filter(|v| {
            v.contains(&format!("\"event_type\":\"{family}\""))
                && v.contains(&format!("\"type\":\"{kind}\""))
        })
        .filter_map(|v| serde_json::from_str(&v).ok())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_password_reset_reaches_the_call_managers_cache() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    Seed::new(db.url(), REALM).await;

    let events_http = free_port();
    let events_config = format!(
        r#"[service]
node_id = "cluster-changes-events"

[auth]
token = "{EVENTS_TOKEN}"

[websocket]
bind_address = "127.0.0.1:{events_http}"

[event_bus]
bus_type = "redis"
redis_url = "{redis}"

[logging]
level = "info"
format = "compact"
"#
    );
    let _events = Service::start(
        "events-server",
        fcp_testkit::bins::path("fcp-events-server", "fcp-events-server"),
        &events_config,
        &loopback(events_http, "/health"),
    )
    .await;

    let (sip, node_http) = (free_port(), free_port());
    let node_config = format!(
        r#"
[service]
node_id = "cluster-changes-node"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
realm = "{REALM}"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[events]
use_redis = true

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{node_http}"

[media]
prompts_dir = "{dir}/node-prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir.path()),
    );
    let _node = Service::start(
        "call-manager",
        fcp_testkit::bins::path("fcp-call-manager", "fcp-call-manager"),
        &node_config,
        &loopback(node_http, "/health"),
    )
    .await;

    let http = free_port();
    let admin_config = format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "cluster-changes-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[sip]
realm = "{REALM}"

[storage]
database_url = "{db}"

[events]
server_url = "http://127.0.0.1:{events_http}/ingest"
auth_token = "{EVENTS_TOKEN}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir.path()),
    );
    let _admin = Service::start(
        "admin",
        BIN,
        &admin_config,
        &loopback(http, "/api/v1/health"),
    )
    .await;

    let client = reqwest::Client::new();
    let made = client
        .post(loopback(http, "/api/v1/users"))
        .bearer_auth(TOKEN)
        .json(&json!({"username": "alice", "password": "First-Passw0rd!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status().as_u16(), 201, "{:?}", made.text().await);

    // Alice's phone registers: the call manager caches her credentials.
    let server = SocketAddr::from(([127, 0, 0, 1], sip));
    let before = Phone::new("alice", "First-Passw0rd!", REALM, server)
        .await
        .unwrap();
    assert_eq!(before.register().await.unwrap(), 200);

    // An administrator resets her password; her phone is given the new one
    // and registers again at once.
    let reset = client
        .put(loopback(http, "/api/v1/users/alice/password"))
        .bearer_auth(TOKEN)
        .json(&json!({"password": "Second-Passw0rd!"}))
        .send()
        .await
        .unwrap();
    assert!(reset.status().is_success(), "{:?}", reset.text().await);
    let after = Phone::new("alice", "Second-Passw0rd!", REALM, server)
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + SOON;
    let mut code = String::new();
    while tokio::time::Instant::now() < deadline {
        // Refused again and again, the phone may give up altogether.
        code = match after.register().await {
            Ok(200) => break,
            Ok(other) => other.to_string(),
            Err(e) => e.to_string(),
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        code.is_empty(),
        "the new password is refused ({code}): the call manager still has the old one"
    );
    // And the old one no longer works.
    let stale = Phone::new("alice", "First-Passw0rd!", REALM, server)
        .await
        .unwrap();
    assert_ne!(stale.register().await.unwrap(), 200);

    // The user's creation is on the cluster's stream for webhooks and SNMP.
    let created = on_the_stream(&redis, "user", "created").await;
    assert_eq!(created.len(), 1, "{created:?}");
}
