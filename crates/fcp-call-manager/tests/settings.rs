//! The call manager on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` C5), against a real admin, Postgres
//! and Redis, over real SIP:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds, without a
//!   restart: a feature code, a B2BUA timer (session timers and their
//!   Min-SE), a presence global (the SUBSCRIBE rate) and the SIP realm a
//!   challenge names;
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file;
//! - a pin from the environment wins over the store;
//! - its `[[trunks]]` move to the trunks table at its first start, and it
//!   routes by the table from then: a trunk edited in the admin carries
//!   the next call, the file's copy drift (C9a);
//! - its `[queue.queues.*]` move to `queue_configs` in its default tenant,
//!   with every field the file had, and it runs the table's from then: a
//!   queue renamed in the admin is answered by its new name and the file's
//!   is not run again, even after a restart (C9b);
//! - its `[pbx.hunt_groups]` and `[pbx.pickup_groups]` move to their
//!   tables in its default tenant and it rings by the table's from then: a
//!   hunt group's members changed in the admin are the ones rung, before
//!   and after a restart (C9c);
//! - its SIP listener's TLS identity reloads: renewed in place, moved in
//!   the admin, a broken file keeping the old one (L1);
//! - its `[events] webhooks` move to the platform's rows of
//!   `webhook_endpoints` and it posts by the table's from then: one added
//!   in the admin is posted to, the moved one disabled is not (C9f1).
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Phone, Seed, Service, TestDatabase};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const ADMIN_TOKEN: &str = "cm-settings-admin-token";
const NODE_TOKEN: &str = "cm-settings-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "cm-settings-1";
const REALM: &str = "e2e.local";
const SOON: Duration = Duration::from_secs(5);

fn admin_config(http: u16, dir: &Path, db: &str, redis: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "cm-settings-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{ADMIN_TOKEN}"

[storage]
database_url = "{db}"
max_connections = 10

[cluster]
redis_url = "{redis}"

[settings]
node_token = "{NODE_TOKEN}"

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
    )
}

#[allow(clippy::too_many_arguments)]
fn call_manager_config(
    sip: u16,
    http: u16,
    db: &str,
    redis: &str,
    admin: u16,
    dir: &Path,
    cache: &Path,
    rtp_start: u16,
) -> String {
    format!(
        r#"[service]
node_id = "{NODE}"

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
# Four tests run at once, each an admin and a call manager, against one
# test Postgres of 100 connections: the default pools of 50 would fill it.
max_connections = 10

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "file-token"

[presence]
enabled = true

[b2bua.session_timer]
enabled = true

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{cache}"

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
        cache = smoke::toml_path(cache),
        rtp_end = rtp_start + 40,
    )
}

async fn admin_get(http: u16, path: &str) -> Value {
    reqwest::Client::new()
        .get(loopback(http, path))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .expect("the admin answers")
        .json()
        .await
        .unwrap_or(Value::Null)
}

async fn save(http: u16, changes: Value) {
    let res = reqwest::Client::new()
        .put(loopback(http, "/api/v1/system/settings"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({ "changes": changes }))
        .send()
        .await
        .expect("the admin answers");
    let code = res.status().as_u16();
    let body = res.text().await.unwrap_or_default();
    assert_eq!(code, 200, "saving {changes}: {body}");
}

async fn platform(http: u16, key: &str, value: Value) {
    save(
        http,
        json!([{"layer": "platform", "key": key, "value": value}]),
    )
    .await;
}

async fn service(http: u16, key: &str, value: Value) {
    save(
        http,
        json!([{"layer": "service", "service": "call-manager", "key": key, "value": value}]),
    )
    .await;
}

async fn beacon(redis: &fcp_storage_redis::RedisStorage, node: &str) -> Value {
    let mut conn = redis.connection();
    let raw: Option<String> = redis::cmd("GET")
        .arg(redis.key(&format!("service:{node}")))
        .query_async(&mut conn)
        .await
        .unwrap();
    raw.and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or(Value::Null)
}

async fn until_beacon(
    redis: &fcp_storage_redis::RedisStorage,
    what: &str,
    check: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let b = beacon(redis, NODE).await;
        if check(&b["settings"]) {
            return b;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {b}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn lists(v: &Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn node_setting<'a>(node: &'a Value, key: &str) -> &'a Value {
    node["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .unwrap_or_else(|| panic!("{key}: {node}"))
}

async fn status_code(http: u16, token: &str) -> u16 {
    let auth = format!("Bearer {token}");
    smoke::http_request(
        "GET",
        &loopback(http, "/status"),
        &[("Authorization", &auth)],
        None,
    )
    .await
    .map(|(code, _)| code)
    .unwrap_or(0)
}

async fn until_status(http: u16, token: &str, code: u16, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let got = status_code(http, token).await;
        if got == code {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what}: /status with {token} answered {got}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Wait for `check` to hold, trying again every half second.
async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        match check().await {
            Ok(()) => return,
            Err(e) => assert!(tokio::time::Instant::now() < deadline, "{what}: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A REGISTER without credentials over UDP: the realm its 401 names.
async fn challenge_realm(sip: u16) -> Option<String> {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();
    let branch = format!("z9hG4bK{}", uuid::Uuid::new_v4().simple());
    let call_id = uuid::Uuid::new_v4().simple().to_string();
    let request = format!(
        "REGISTER sip:127.0.0.1:{sip} SIP/2.0\r\n\
         Via: SIP/2.0/UDP {local};branch={branch};rport\r\n\
         Max-Forwards: 70\r\n\
         From: <sip:alice@127.0.0.1>;tag=a1\r\n\
         To: <sip:alice@127.0.0.1>\r\n\
         Call-ID: {call_id}\r\n\
         CSeq: 1 REGISTER\r\n\
         Contact: <sip:alice@{local}>\r\n\
         Expires: 60\r\n\
         Content-Length: 0\r\n\r\n"
    );
    socket
        .send_to(request.as_bytes(), ("127.0.0.1", sip))
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        if !text.starts_with("SIP/2.0 401") {
            continue;
        }
        let at = text.find("realm=\"")? + 7;
        let end = text[at..].find('"')?;
        return Some(text[at..at + end].to_string());
    }
    None
}

/// Whether the node answers anything (an OPTIONS) from loopback address
/// `from`.
async fn answers_from(from: &str, sip: u16) -> bool {
    let socket = tokio::net::UdpSocket::bind((from, 0)).await.unwrap();
    let local = socket.local_addr().unwrap();
    let branch = format!("z9hG4bK{}", uuid::Uuid::new_v4().simple());
    let call_id = uuid::Uuid::new_v4().simple().to_string();
    let request = format!(
        "OPTIONS sip:127.0.0.1:{sip} SIP/2.0\r\n\
         Via: SIP/2.0/UDP {local};branch={branch};rport\r\n\
         Max-Forwards: 70\r\n\
         From: <sip:probe@{from}>;tag=p1\r\n\
         To: <sip:127.0.0.1:{sip}>\r\n\
         Call-ID: {call_id}\r\n\
         CSeq: 1 OPTIONS\r\n\
         Content-Length: 0\r\n\r\n"
    );
    socket
        .send_to(request.as_bytes(), ("127.0.0.1", sip))
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    matches!(
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await,
        Ok(Ok(_))
    )
}

/// Whether `user` is in do not disturb, as the store has it.
async fn dnd(seed: &Seed, username: &str) -> bool {
    let user = fcp_core::storage::CredentialStore::get_user_in_tenant(
        seed.storage(),
        username,
        &seed.tenant_id,
    )
    .await
    .unwrap()
    .expect("the user");
    fcp_core::CallingStore::get_calling_settings(seed.storage(), &seed.tenant_id, &user.id)
        .await
        .unwrap()
        .is_some_and(|s| s.dnd)
}

/// A call to `target` asking for a 1,000 s session: what it ends in.
async fn short_session(phone: &Phone, target: &str) -> Option<u16> {
    let call = phone
        .call_with_headers(
            target,
            &[("Session-Expires", "1000"), ("Supported", "timer")],
        )
        .await
        .unwrap();
    let code = call.failed(SOON).await;
    if code.is_none() {
        let _ = call.hangup().await;
    }
    code
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_manager_runs_on_settings_the_admin_delivers() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    );
    let health = loopback(http, "/health");
    let cm = Service::start("call-manager", BIN, &conf, &health).await;

    // The first start imported its file: its node keys at its own layer,
    // the realm at the platform's, the token at the kind's.
    let node = admin_get(
        admin_http,
        &format!("/api/v1/system/settings/nodes/{NODE}?service=call-manager"),
    )
    .await;
    let udp = node_setting(&node, "sip.udp_bind");
    assert_eq!(udp["value"], format!("127.0.0.1:{sip}"), "{node}");
    assert_eq!(udp["source"]["layer"], "node", "{node}");
    assert_eq!(node_setting(&node, "registrar.realm")["value"], REALM);
    assert_eq!(
        node_setting(&node, "registrar.realm")["source"]["layer"],
        "platform"
    );
    assert_eq!(
        node_setting(&node, "b2bua.session_timer.enabled")["value"],
        true,
        "{node}"
    );
    let b = until_beacon(&redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(cache.exists(), "the last-known-good file");
    assert_eq!(status_code(http, "file-token").await, 200);

    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let alice_phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    bob_phone.auto_answer(true);

    // A feature code: do not disturb moved from *78 to *55.
    platform(admin_http, "pbx.feature_codes.dnd_on", json!("*55")).await;
    eventually("*55 sets do not disturb", || async {
        let call = alice_phone.call("*55").await.map_err(|e| e.to_string())?;
        let _ = call.answered(SOON).await;
        let _ = call.ended(Duration::from_secs(10)).await;
        if dnd(&seed, &alice.username).await {
            Ok(())
        } else {
            Err("Alice is not in do not disturb".into())
        }
    })
    .await;

    // A B2BUA timer: a session shorter than Min-SE is refused 422 once
    // Min-SE is raised above it.
    assert_ne!(
        short_session(&alice_phone, &bob.extension).await,
        Some(422),
        "1,000 s is above the default Min-SE"
    );
    service(admin_http, "b2bua.session_timer.min_se_secs", json!(1800)).await;
    eventually("Min-SE raised to 1,800 s", || async {
        match short_session(&alice_phone, &bob.extension).await {
            Some(422) => Ok(()),
            other => Err(format!("answered {other:?}")),
        }
    })
    .await;

    // A presence global: one SUBSCRIBE a minute from a source.
    let target = format!("sip:bob@{REALM}");
    for _ in 0..3 {
        let sub = alice_phone
            .subscribe(&target, "presence", 60, None)
            .await
            .unwrap();
        assert_eq!(sub.code, 200, "the default rate takes three");
    }
    service(admin_http, "presence.subscribe_rate_limit_per_ip", json!(1)).await;
    eventually("the SUBSCRIBE rate lowered", || async {
        let mut codes = Vec::new();
        for _ in 0..2 {
            let sub = alice_phone
                .subscribe(&target, "presence", 60, None)
                .await
                .map_err(|e| e.to_string())?;
            codes.push(sub.code);
        }
        if codes.contains(&503) {
            Ok(())
        } else {
            Err(format!("answered {codes:?}"))
        }
    })
    .await;

    // The operator token, a secret, and the realm a challenge names.
    save(
        admin_http,
        json!([{"layer": "service", "service": "call-manager", "key": "http.api_token", "value": "store-token"}]),
    )
    .await;
    until_status(http, "store-token", 200, "the new token").await;
    platform(admin_http, "registrar.realm", json!("store.example")).await;
    eventually("the challenge in the new realm", || async {
        match challenge_realm(sip).await {
            Some(r) if r == "store.example" => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;

    // A restart key: pending on the beacon, not applied.
    let tcp = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": "call-manager", "target": NODE, "key": "sip.tcp_bind", "value": format!("127.0.0.1:{tcp}")}]),
    )
    .await;
    let b = until_beacon(&redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"sip.tcp_bind".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", tcp))
            .await
            .is_err(),
        "a restart key is not applied live"
    );
    drop(alice_phone);
    drop(bob_phone);
    cm.stop().await;

    // The admin goes: the call manager restarts on its last-known-good
    // file, with the store's realm and token and the restart key taken.
    admin.stop().await;
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    until_beacon(&redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(status_code(http, "store-token").await, 200);
    assert_eq!(challenge_realm(sip).await.as_deref(), Some("store.example"));
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", tcp))
            .await
            .is_ok(),
        "the restart key taken at the start"
    );
    cm.stop().await;

    // A pin from the environment wins over the store.
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;
    let cm = Service::start_with(
        "call-manager",
        BIN,
        &conf,
        &health,
        &[("FCP_CALL_MANAGER_API_TOKEN", "pinned-token")],
    )
    .await;
    until_status(http, "pinned-token", 200, "the pinned token").await;
    assert_eq!(status_code(http, "store-token").await, 401);
    until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"http.api_token".to_string())
    })
    .await;
    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// A carrier: a phone that answers whatever the node sends it.
async fn carrier(name: &str) -> Phone {
    let nowhere = SocketAddr::from(([127, 0, 0, 1], 9));
    Phone::new(name, "x", REALM, nowhere)
        .await
        .expect("the carrier binds")
}

/// The node's `[[trunks]]`: one carrier, without health checks. A change
/// reaches a node on the `system.config_changed` the admin forwards through
/// the events server; there is none here, so the backstop is turned down.
fn trunk_toml(name: &str, port: u16) -> String {
    format!(
        r#"
[trunk_routing]
refresh_secs = 1

[[trunks]]
name = "{name}"
enabled = true
direction = "Upstream"
hosts = ["127.0.0.1"]
weight = 100
priority = 1

[trunks.transport]
protocol = "Udp"
port = {port}
verify_tls = false

[trunks.failover]
max_failures = 5
recovery_interval_secs = 30
health_check_enabled = false
health_check_interval_secs = 60
"#
    )
}

/// A call from `phone` to an outside number: whether `carrier` was rung
/// for it, answered and hung up.
async fn reaches(phone: &Phone, carrier: &Phone) -> Result<(), String> {
    let call = phone
        .call("+15125550100")
        .await
        .map_err(|e| e.to_string())?;
    let Some(incoming) = carrier.incoming(SOON).await else {
        let _ = call.hangup().await;
        return Err(format!(
            "the carrier was not rung; the call is {:?}",
            call.phase()
        ));
    };
    let leg = incoming.answer().await.map_err(|e| e.to_string())?;
    call.answered(SOON).await.map_err(|e| e.to_string())?;
    call.hangup().await.map_err(|e| e.to_string())?;
    leg.ended(SOON).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_trunks_move_to_the_table_and_follow_it() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let first = carrier("first-carrier").await;
    let second = carrier("second-carrier").await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + &trunk_toml("carrier", first.local_addr.port());
    let health = loopback(http, "/health");
    let cm = Service::start("call-manager", BIN, &conf, &health).await;

    // The first start moved the trunk: a platform trunk under its file's
    // key, used by call managers.
    let trunks = admin_get(admin_http, "/api/v1/system/trunks").await;
    let moved = trunks["data"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == "carrier"))
        .unwrap_or_else(|| panic!("the carrier moved: {trunks}"))
        .clone();
    assert_eq!(moved["id"], "platform:carrier", "{moved}");
    assert_eq!(moved["used_by"], json!(["call-manager"]), "{moved}");
    let b = until_beacon(&redis, "the file's trunks are drift", |s| {
        lists(s, "drift").iter().any(|k| k == "trunks")
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");

    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    reaches(&phone, &first)
        .await
        .expect("a call leaves on the moved trunk");

    // The trunk edited in the admin: the next call goes where the table
    // says, not where the file does.
    let res = reqwest::Client::new()
        .patch(loopback(
            admin_http,
            "/api/v1/system/trunks/platform:carrier",
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({ "transport_port": second.local_addr.port() }))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 200, "{}", res.text().await.unwrap_or_default());
    eventually("the edited trunk carries the call", || async {
        reaches(&phone, &second).await
    })
    .await;

    // A restart moves nothing again: the edit stands.
    drop(phone);
    cm.stop().await;
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    reaches(&phone, &second)
        .await
        .expect("the table's trunk after a restart");
    let trunks = admin_get(admin_http, "/api/v1/system/trunks").await;
    assert_eq!(trunks["data"].as_array().map(Vec::len), Some(1), "{trunks}");

    drop(phone);
    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// Whether `sink` has had a registration event for `user` posted to it.
fn posted_registration(sink: &fcp_testkit::sinks::HttpSink, user: &str) -> bool {
    sink.received().iter().any(|event| {
        let text = event.to_string();
        text.contains("registered") && text.contains(user)
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_webhooks_move_to_the_table_and_follow_it() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let first = fcp_testkit::sinks::HttpSink::start().await;
    let second = fcp_testkit::sinks::HttpSink::start().await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + &format!(
        r#"
[trunk_routing]
refresh_secs = 1

[[events.webhooks]]
url = "{first}/hook"
event_types = ["registration"]
secret = "file-secret"
"#,
        first = first.url(),
    );
    let health = loopback(http, "/health");
    // The master key: the node opens the webhook's sealed secret.
    let cm = Service::start_with("call-manager", BIN, &conf, &health, ENV).await;

    // Moved: the platform's webhook, signed, its secret never shown.
    let hooks = admin_get(admin_http, "/api/v1/system/webhooks").await;
    let moved = hooks["data"]
        .as_array()
        .and_then(|a| a.first())
        .unwrap_or_else(|| panic!("the webhook moved: {hooks}"))
        .clone();
    assert_eq!(moved["url"], format!("{}/hook", first.url()), "{moved}");
    assert_eq!(moved["events"], json!(["registration"]), "{moved}");
    assert_eq!(moved["signed"], true, "{moved}");
    assert!(!hooks.to_string().contains("file-secret"), "{hooks}");
    until_beacon(&redis, "the file's webhooks are drift", |s| {
        lists(s, "drift").iter().any(|k| k == "events.webhooks")
    })
    .await;

    // Used: a registration is posted to it, from the table.
    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    eventually("the moved webhook posted to", || async {
        if posted_registration(&first, &alice.username) {
            Ok(())
        } else {
            Err(format!("{:?}", first.received()))
        }
    })
    .await;

    // Live: one added in the admin is posted to, without a restart, and
    // the moved one disabled is not.
    let res = reqwest::Client::new()
        .post(loopback(admin_http, "/api/v1/system/webhooks"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"url": format!("{}/hook", second.url()), "events": ["registration"]}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 201, "{}", res.text().await.unwrap_or_default());
    let id = moved["id"].as_str().unwrap();
    let res = reqwest::Client::new()
        .put(loopback(
            admin_http,
            &format!("/api/v1/system/webhooks/{id}"),
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"url": format!("{}/hook", first.url()), "enabled": false}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 200, "{}", res.text().await.unwrap_or_default());
    eventually("the added webhook posted to", || async {
        assert_eq!(phone.register().await.unwrap(), 200);
        if posted_registration(&second, &alice.username) {
            Ok(())
        } else {
            Err(format!("{:?}", second.received()))
        }
    })
    .await;
    // Past the next read, and any delivery already under way.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (before, posted) = (first.received().len(), second.received().len());
    assert_eq!(phone.register().await.unwrap(), 200);
    second.wait_for(posted + 1, Duration::from_secs(5)).await;
    assert_eq!(
        first.received().len(),
        before,
        "the disabled one is not posted to"
    );

    // A restart moves nothing again.
    drop(phone);
    cm.stop().await;
    let cm = Service::start_with("call-manager", BIN, &conf, &health, ENV).await;
    let hooks = admin_get(admin_http, "/api/v1/system/webhooks").await;
    assert_eq!(hooks["data"].as_array().map(Vec::len), Some(2), "{hooks}");

    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// The queue names the node runs for its default tenant.
async fn running_queues(http: u16) -> Vec<String> {
    let (_, body) = smoke::http_request(
        "GET",
        &loopback(http, "/queues"),
        &[("Authorization", "Bearer file-token")],
        None,
    )
    .await
    .unwrap_or_default();
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let mut names: Vec<String> = v["queues"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|q| q["queue_name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_queues_move_to_the_table_and_follow_it() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let _seed = Seed::new(db.url(), REALM).await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + r#"
[queue]
enabled = true
store_sync_secs = 1

[queue.queues.sales]
name = "Sales Line"
extension = "6100"
strategy = "weighted"
agents = ["1001", "1002"]
agent_weights = { "1001" = 40, "1002" = 20 }
dtmf_exit_options = { "1" = "voicemail:6100" }
callback_enabled = true
callback_digit = "2"
timezone = "Europe/London"
closed_destination = "voicemail:6100"
recording_format = "opus"
overflow_destinations = ["queue:support"]

[[queue.queues.sales.schedule]]
days = [0, 1, 2, 3, 4]
start_time = "09:00"
end_time = "17:00"
"#;
    let health = loopback(http, "/health");
    let cm = Service::start("call-manager", BIN, &conf, &health).await;

    // The first start moved the queue, every field with it, into the
    // node's default tenant, named by its file key.
    let listed = admin_get(admin_http, "/api/v1/queue-configs").await;
    let queues = listed["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(queues.len(), 1, "{listed}");
    let q = &queues[0];
    assert_eq!(q["name"], "sales", "{q}");
    assert_eq!(q["extension"], "6100");
    assert_eq!(q["strategy"], "weighted");
    assert_eq!(q["timezone"], "Europe/London");
    assert_eq!(q["tenant_id"], fcp_core::TenantId::nil().to_string());
    let o = &q["options"];
    assert_eq!(o["display_name"], "Sales Line", "{q}");
    assert_eq!(o["agent_weights"], json!({"1001": 40, "1002": 20}));
    assert_eq!(o["dtmf_exit_options"], json!({"1": "voicemail:6100"}));
    assert_eq!(o["callback_digit"], "2");
    assert_eq!(o["recording_format"], "opus");
    assert_eq!(o["closed_destination"], "voicemail:6100");
    assert_eq!(o["overflow_destinations"], json!(["queue:support"]));
    assert_eq!(
        o["hours"],
        json!([{"days": [0, 1, 2, 3, 4], "opens": "09:00", "closes": "17:00"}])
    );
    let b = until_beacon(&redis, "the file's queues are drift", |s| {
        lists(s, "drift").iter().any(|k| k == "queue.queues")
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    eventually("the moved queue is run", || async {
        let names = running_queues(http).await;
        (names == ["sales"])
            .then_some(())
            .ok_or(format!("{names:?}"))
    })
    .await;

    // Renamed in the admin: run by its new name, and the file's copy is
    // not run beside it.
    let id = q["id"].as_str().unwrap().to_string();
    let res = reqwest::Client::new()
        .patch(loopback(admin_http, &format!("/api/v1/queue-configs/{id}")))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({ "name": "sales-east" }))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 200, "{}", res.text().await.unwrap_or_default());
    eventually("the renamed queue is run, the file's not", || async {
        let names = running_queues(http).await;
        (names == ["sales-east"])
            .then_some(())
            .ok_or(format!("{names:?}"))
    })
    .await;

    // A restart moves nothing again, and the file's queue stays drift.
    cm.stop().await;
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    eventually("after a restart, the table's queue alone", || async {
        let names = running_queues(http).await;
        (names == ["sales-east"])
            .then_some(())
            .ok_or(format!("{names:?}"))
    })
    .await;
    let listed = admin_get(admin_http, "/api/v1/queue-configs").await;
    assert_eq!(listed["data"].as_array().map(Vec::len), Some(1), "{listed}");

    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// A call from `caller` to `number`: whether `callee` was rung for it,
/// answered and hung up.
async fn rings(caller: &Phone, number: &str, callee: &Phone) -> Result<(), String> {
    let call = caller.call(number).await.map_err(|e| e.to_string())?;
    let Some(incoming) = callee.incoming(SOON).await else {
        let _ = call.hangup().await;
        return Err(format!(
            "{number} did not ring; the call is {:?}",
            call.phase()
        ));
    };
    let leg = incoming.answer().await.map_err(|e| e.to_string())?;
    call.answered(SOON).await.map_err(|e| e.to_string())?;
    call.hangup().await.map_err(|e| e.to_string())?;
    leg.ended(SOON).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_hunt_and_pickup_groups_move_to_their_tables() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;
    let carol = seed.user("carol", "carol-secret", "1003").await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + &format!(
        r#"
[pbx]
groups_sync_secs = 1

[pbx.hunt_groups.7800]
name = "Sales"
members = ["{bob}"]
ring_timeout = 10

[pbx.pickup_groups.floor1]
members = ["{alice}", "{bob}"]

[[security.acl.rules]]
cidr = "127.0.0.9/32"
action = "Deny"

[trunk_routing]
refresh_secs = 1

[header_manipulation]
enabled = true

[[header_manipulation.rules]]
name = "carrier-account"
direction = "Egress"
methods = ["INVITE"]

[[header_manipulation.rules.actions]]
action_type = "Add"
header_name = "P-Charge-Info"
value = "<sip:acct@carrier.example>"
"#,
        bob = bob.username,
        alice = alice.username,
    );
    let health = loopback(http, "/health");
    let cm = Service::start("call-manager", BIN, &conf, &health).await;

    let hunt = admin_get(admin_http, "/api/v1/hunt-groups").await;
    let groups = hunt["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 1, "{hunt}");
    assert_eq!(groups[0]["extension"], "7800");
    assert_eq!(groups[0]["members"], json!([bob.username]));
    assert_eq!(groups[0]["ring_timeout_secs"], 10);
    assert_eq!(
        groups[0]["tenant_id"],
        fcp_core::TenantId::nil().to_string()
    );
    let pickup = admin_get(admin_http, "/api/v1/pickup-groups").await;
    assert_eq!(pickup["data"][0]["name"], "floor1", "{pickup}");
    // Its header rules moved to the platform's table too (C9d).
    let rules = admin_get(admin_http, "/api/v1/system/header-rules").await;
    assert_eq!(rules["data"][0]["name"], "carrier-account", "{rules}");
    assert_eq!(rules["data"][0]["methods"], json!(["INVITE"]), "{rules}");
    until_beacon(
        &redis,
        "the file's groups, header rules and address list are drift",
        |s| {
            let drift = lists(s, "drift");
            drift.iter().any(|k| k == "pbx.hunt_groups")
                && drift.iter().any(|k| k == "pbx.pickup_groups")
                && drift.iter().any(|k| k == "header_manipulation.rules")
                && drift.iter().any(|k| k == "security.acl")
        },
    )
    .await;
    // And its address list, as access rules for call managers (C9d2):
    // enforced, saved beside its settings file, and changed live.
    let listed = admin_get(admin_http, "/api/v1/system/sign-in-security/rules").await;
    let access: Vec<&Value> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["service"] == "call-manager")
        .collect();
    assert_eq!(access.len(), 1, "{listed}");
    assert_eq!(access[0]["network"], "127.0.0.9/32");
    assert!(dir
        .path()
        .join(format!("{NODE}.access-rules.json"))
        .exists());
    assert!(!answers_from("127.0.0.9", sip).await, "the moved deny");
    assert!(answers_from("127.0.0.6", sip).await);
    let res = reqwest::Client::new()
        .post(loopback(
            admin_http,
            "/api/v1/system/sign-in-security/rules",
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"network": "127.0.0.6/32", "action": "deny", "service": "call-manager"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 201);
    eventually("the added access rule refusing", || async {
        if answers_from("127.0.0.6", sip).await {
            Err("still answered".to_string())
        } else {
            Ok(())
        }
    })
    .await;

    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let phone = |u: &fcp_testkit::seed::SeededUser| {
        let (name, password) = (u.username.clone(), u.password.clone());
        async move {
            let p = Phone::new(&name, &password, REALM, sip_addr).await.unwrap();
            assert_eq!(p.register().await.unwrap(), 200);
            p
        }
    };
    let (a, b, c) = (phone(&alice).await, phone(&bob).await, phone(&carol).await);
    rings(&a, "7800", &b)
        .await
        .expect("the moved group rings bob");

    // Its members changed in the admin: carol is rung, not bob.
    let id = groups[0]["id"].as_str().unwrap().to_string();
    let res = reqwest::Client::new()
        .put(loopback(admin_http, &format!("/api/v1/hunt-groups/{id}")))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"extension": "7800", "name": "Sales", "members": [carol.username]}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 200, "{}", res.text().await.unwrap_or_default());
    eventually("the edited group rings carol", || async {
        rings(&a, "7800", &c).await
    })
    .await;

    // A restart moves nothing again.
    drop((a, b, c));
    cm.stop().await;
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    let (a, c) = (phone(&alice).await, phone(&carol).await);
    rings(&a, "7800", &c)
        .await
        .expect("the table's group after a restart");
    let hunt = admin_get(admin_http, "/api/v1/hunt-groups").await;
    assert_eq!(
        hunt["data"][0]["members"],
        json!([carol.username]),
        "{hunt}"
    );

    drop((a, c));
    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// A check on the call manager's beacon, by name.
async fn beacon_check(redis: &fcp_storage_redis::RedisStorage, name: &str) -> Value {
    let b = beacon(redis, NODE).await;
    b["checks"]
        .as_array()
        .and_then(|c| c.iter().find(|c| c["name"] == name).cloned())
        .unwrap_or(Value::Null)
}

/// `docs/CONFIGURATION_IN_DATABASE.md` C9d2, the lazy store: a call
/// manager whose Postgres cannot be reached at start starts on its
/// last-known-good settings and saved access rules, dropping what they
/// refuse and saying the database is failing; once Postgres answers it
/// converges without a restart. With its list moved and nothing saved, it
/// does not start.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_manager_starts_without_its_database_on_what_it_saved() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let start_admin = || {
        Service::start_with(
            "admin",
            fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
            &admin_conf,
            &admin_health,
            ENV,
        )
    };
    let admin = start_admin().await;

    // The call manager reaches Postgres through a link the test can cut.
    let (link, through) = fcp_testkit::cut::CutLink::for_url(db.url()).await;
    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let saved = dir.path().join(format!("{NODE}.access-rules.json"));
    let conf = call_manager_config(
        sip,
        http,
        &through,
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + r#"
[[security.acl.rules]]
cidr = "127.0.0.9/32"
action = "Deny"

[trunk_routing]
refresh_secs = 1
"#;
    let health = loopback(http, "/health");

    // A first start with everything up: the list moved and saved, the
    // settings' last-known-good file written.
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    until_beacon(&redis, "the file's address list is drift", |s| {
        lists(s, "drift").iter().any(|k| k == "security.acl")
    })
    .await;
    assert!(saved.exists() && cache.exists());
    cm.stop().await;

    // Postgres and the admin gone: it starts on what it saved.
    admin.stop().await;
    link.cut();
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    assert!(!answers_from("127.0.0.9", sip).await, "the saved deny");
    assert!(answers_from("127.0.0.6", sip).await);
    eventually("the database check failing", || async {
        match beacon_check(&redis, "database").await["ok"].as_bool() {
            Some(false) => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    assert_eq!(beacon_check(&redis, "access_rules").await["ok"], false);
    let ready = reqwest::get(loopback(http, "/ready")).await.unwrap();
    assert_eq!(
        ready.status().as_u16(),
        503,
        "the database check is required"
    );

    // The admin back, a deny added; then Postgres: it converges.
    let admin = start_admin().await;
    let res = reqwest::Client::new()
        .post(loopback(
            admin_http,
            "/api/v1/system/sign-in-security/rules",
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"network": "127.0.0.6/32", "action": "deny", "service": "call-manager"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 201);
    link.restore().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while answers_from("127.0.0.6", sip).await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the deny added while the database was away"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    eventually("the checks clear", || async {
        let (d, a) = (
            beacon_check(&redis, "database").await,
            beacon_check(&redis, "access_rules").await,
        );
        if d["ok"] == true && a["ok"] == true {
            Ok(())
        } else {
            Err(format!("{d} {a}"))
        }
    })
    .await;
    assert!(!answers_from("127.0.0.9", sip).await);
    cm.stop().await;

    // Its list moved, nothing saved, Postgres away: it does not start.
    std::fs::remove_file(&saved).unwrap();
    link.cut();
    let refused = Service::launch_with("call-manager", BIN, &conf, &[]);
    let (status, logs) = refused.exited(Duration::from_secs(45)).await;
    assert!(!status.success(), "{logs}");
    assert!(
        logs.contains("moved to sip_source_rules") && logs.contains("no saved copy"),
        "{logs}"
    );

    admin.stop().await;
    db.drop_db().await;
}

/// A relayed push sent through this node (`POST /push`): the outcome it
/// answers, or why not.
async fn push_through(http: u16) -> String {
    use fcp_testkit::push::{APNS_TEAM, APNS_TOPIC};
    let res = reqwest::Client::new()
        .post(loopback(http, "/push"))
        .bearer_auth("file-token")
        .json(&json!({
            "to": {"provider": "apns", "param": format!("{APNS_TEAM}.{APNS_TOPIC}"), "prid": "c9e-token"},
            "message": {"type": "test", "call": "c9e", "tenant": "tenant-00000000-0000-0000-0000-000000000000", "sent": 0},
        }))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    match body["outcome"].as_str() {
        Some(o) if code == 200 => o.to_string(),
        _ => format!("{code} {body}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_push_apps_move_to_the_table_and_follow_it() {
    use fcp_testkit::push::StandInApns;
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    Seed::new(db.url(), REALM).await;
    let apns = StandInApns::start().await;
    let file = apns.config();

    let dir = smoke::temp_dir();
    // The key in a file of its own, as a deployment has it: the node reads
    // it for the move.
    let key = dir.path().join("AuthKey.p8");
    std::fs::write(&key, file.key.clone().unwrap()).unwrap();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &loopback(admin_http, "/api/v1/health"),
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    ) + &format!(
        r#"
# No events server here: a change at the admin reaches the node on the
# backstop, turned down as the trunk tests do.
[trunk_routing]
refresh_secs = 1

[push]

[[push.apns]]
team_id = "{team}"
key_id = "{key_id}"
key_file = "{key}"
topics = ["{topic}"]
endpoint = "{url}"
"#,
        team = file.team_id,
        key_id = file.key_id,
        key = smoke::toml_path(&key),
        topic = file.topics[0],
        url = file.endpoint.clone().unwrap(),
    );
    // The node opens the app's key with the master key the admin sealed it
    // under, as every database service in the stack has it.
    let cm = Service::start_with("call-manager", BIN, &conf, &loopback(http, "/health"), ENV).await;

    // The first start moved the app, its key read from its file and sealed:
    // the admin shows that it has one, never what.
    let apps = admin_get(admin_http, "/api/v1/system/push-apps").await;
    let moved = apps["data"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["team_id"] == file.team_id.as_str()))
        .unwrap_or_else(|| panic!("the app moved: {apps}"))
        .clone();
    assert_eq!(moved["has_secret"], true, "{moved}");
    assert!(!apps.to_string().contains("PRIVATE KEY"), "{apps}");
    until_beacon(&redis, "the file's apps are drift", |s| {
        lists(s, "drift").iter().any(|k| k == "push.apns")
    })
    .await;

    // The node pushes with the stored app: the file's are drift.
    eventually("a push goes out with the stored key", || async {
        match push_through(http).await.as_str() {
            "sent" => Ok(()),
            other => Err(other.to_string()),
        }
    })
    .await;
    assert!(
        apns.pushes().iter().any(|p| p.token == "c9e-token"),
        "the stand-in had it"
    );

    // Deleted at the admin, the node has no key for the team; made again,
    // it pushes again — each without a restart.
    let path = format!("/api/v1/system/push-apps/{}", moved["id"].as_str().unwrap());
    let res = reqwest::Client::new()
        .delete(loopback(admin_http, &path))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 204);
    eventually("no key once the app is gone", || async {
        match push_through(http).await.as_str() {
            "sent" => Err("still sent".to_string()),
            _ => Ok(()),
        }
    })
    .await;
    let res = reqwest::Client::new()
        .post(loopback(admin_http, "/api/v1/system/push-apps"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({
            "provider": "apns", "team_id": file.team_id, "key_id": file.key_id,
            "topics": file.topics, "endpoint": file.endpoint, "secret": file.key,
        }))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 201, "{}", res.text().await.unwrap_or_default());
    eventually("the app made at the admin pushes", || async {
        match push_through(http).await.as_str() {
            "sent" => Ok(()),
            other => Err(other.to_string()),
        }
    })
    .await;

    // A restart moves nothing again.
    cm.stop().await;
    let cm = Service::start_with("call-manager", BIN, &conf, &loopback(http, "/health"), ENV).await;
    let apps = admin_get(admin_http, "/api/v1/system/push-apps").await;
    assert_eq!(apps["data"].as_array().map(Vec::len), Some(1), "{apps}");
    eventually("pushing after a restart", || async {
        match push_through(http).await.as_str() {
            "sent" => Ok(()),
            other => Err(other.to_string()),
        }
    })
    .await;

    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// Every live key of the call manager changed through the admin, and the
/// node seen to take it (`docs/LIVE_SETTINGS.md` §4, L0b).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_live_key_is_taken() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &loopback(admin_http, "/api/v1/health"),
        ENV,
    )
    .await;
    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    );
    let health = loopback(http, "/health");
    let _cm = Service::start("call-manager", BIN, &conf, &health).await;

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: admin_http,
            admin_token: ADMIN_TOKEN,
            kind: "call-manager",
            node: NODE,
            keep: &[],
            healthy: Box::new(move || {
                let health = health.clone();
                Box::pin(async move {
                    smoke::http_request("GET", &health, &[], None)
                        .await
                        .is_ok_and(|(code, _)| code == 200)
                })
            }),
        })
        .await;
    eprintln!("{sweep:#?}");
}

/// The `tls` check on the node's beacon: `Some(ok)` once it reports one.
async fn tls_check(redis: &fcp_storage_redis::RedisStorage) -> Option<(bool, String)> {
    let b = beacon(redis, NODE).await;
    b["checks"]
        .as_array()?
        .iter()
        .find(|c| c["name"] == "tls")
        .map(|c| {
            (
                c["ok"].as_bool().unwrap_or(false),
                c["error"].as_str().unwrap_or_default().to_string(),
            )
        })
}

/// Wait until `check` holds, for up to 20 seconds.
async fn until_true<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// TLS that reloads (`docs/LIVE_SETTINGS.md` L1): the SIP listener's
/// certificate renewed in place is presented by the next handshake while a
/// connection already made keeps its own; `sip.tls_cert_path` and
/// `tls_key_path` moved in the admin are taken without a restart; a
/// certificate that will not load keeps the identity in use and says so on
/// the beacon's `tls` check until it is fixed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_tls_identity_reloads() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;

    let dir = smoke::temp_dir();
    let certs = dir.path().join("certs");
    std::fs::create_dir_all(&certs).unwrap();
    let ca = fcp_testkit::certs::ClusterCa::new(&certs);
    let first = ca.node("cm-tls");

    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http, sips) = (free_port(), free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    )
    .replacen(
        "local_ip = \"127.0.0.1\"\n",
        &format!(
            "local_ip = \"127.0.0.1\"\nsips_bind = \"127.0.0.1:{sips}\"\ntls_cert_path = \"{}\"\ntls_key_path = \"{}\"\n",
            smoke::toml_path(&first.cert_path),
            smoke::toml_path(&first.key_path),
        ),
        1,
    );
    let health = loopback(http, "/health");
    let _cm = Service::start("call-manager", BIN, &conf, &health).await;

    let addr: SocketAddr = format!("127.0.0.1:{sips}").parse().unwrap();
    let presented = |name: &'static str| {
        let ca_path = ca.ca_path.clone();
        async move {
            fcp_testkit::tls::handshake(addr, &ca_path, name)
                .await
                .map(|(_, leaf)| leaf)
        }
    };
    let (held, before) = fcp_testkit::tls::handshake(addr, &ca.ca_path, "cm-tls")
        .await
        .expect("the SIPS listener answers with the first certificate");

    // A call over TLS, kept up through the renewal and the move
    // (`docs/DEEP_TESTING_2.md` D5).
    let alice_phone = Phone::new_tls(&alice.username, &alice.password, REALM, addr, &ca.ca_path)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    let bob_phone = Phone::new_tls(&bob.username, &bob.password, REALM, addr, &ca.ca_path)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    let (call, at_bob) = connect_to(&alice_phone, &bob_phone, "1002").await;
    both_ways(&call, &at_bob, "over TLS").await;

    // Renewed in place, as certbot or cert-manager does: same paths.
    ca.node("cm-tls");
    until_true("the renewed certificate is presented", || async {
        presented("cm-tls").await.is_ok_and(|leaf| leaf != before)
    })
    .await;
    assert_eq!(
        held.get_ref().1.peer_certificates().and_then(|c| c.first()),
        Some(&before),
        "a connection made before keeps its certificate"
    );
    let renewed = presented("cm-tls").await.unwrap();
    both_ways(&call, &at_bob, "after the renewal").await;

    // The paths moved in the admin: taken without a restart.
    let other = ca.node("cm-tls-moved");
    save(
        admin_http,
        json!([
            {"layer": "node", "service": "call-manager", "target": NODE,
             "key": "sip.tls_cert_path", "value": other.cert_path.display().to_string()},
            {"layer": "node", "service": "call-manager", "target": NODE,
             "key": "sip.tls_key_path", "value": other.key_path.display().to_string()},
        ]),
    )
    .await;
    until_true("the moved certificate is presented", || async {
        presented("cm-tls-moved").await.is_ok()
    })
    .await;
    let b = beacon(&redis, NODE).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
    assert_eq!(tls_check(&redis).await.map(|c| c.0), Some(true));
    both_ways(&call, &at_bob, "after the move").await;
    // Its BYE goes over the connection opened before either.
    assert_eq!(call.hangup().await.unwrap(), 200);
    assert!(
        at_bob.ended(SOON).await,
        "the BYE did not reach Bob over TLS"
    );

    // A certificate that will not load: the identity in use is kept, and
    // the beacon says why until the file is good again.
    std::fs::write(&other.cert_path, "not a certificate").unwrap();
    until_true("the failed reload is on the beacon", || async {
        tls_check(&redis).await.is_some_and(|(ok, _)| !ok)
    })
    .await;
    let (_, error) = tls_check(&redis).await.unwrap();
    assert!(error.contains("sip"), "{error}");
    assert!(
        presented("cm-tls-moved").await.is_ok(),
        "the identity in use is kept"
    );
    assert_ne!(presented("cm-tls-moved").await.unwrap(), renewed);
    ca.node("cm-tls-moved");
    until_true("the fixed certificate clears the check", || async {
        tls_check(&redis).await.is_some_and(|(ok, _)| ok)
    })
    .await;
}

/// GET a route of the node's own HTTP API with its token.
async fn node_get(http: u16, path: &str) -> Value {
    reqwest::Client::new()
        .get(loopback(http, path))
        .bearer_auth("file-token")
        .send()
        .await
        .expect("the node answers")
        .json()
        .await
        .unwrap_or(Value::Null)
}

/// `docs/LIVE_SETTINGS.md` L2: what the call manager builds from a section
/// is built again when the section changes, with nothing pending a
/// restart. The routing service appears with its file; a file that will
/// not load keeps the service in use and fails the beacon's `rebuild`
/// check until a good one is set; a new spool directory takes the records
/// from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_components_are_made_again() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    );
    let health = loopback(http, "/health");
    let _cm = Service::start("call-manager", BIN, &conf, &health).await;

    let preview = format!("/routes/preview?tenant={}&to=1000", seed.tenant_id);
    let policy = |http: u16| {
        let preview = preview.clone();
        async move {
            node_get(http, &preview).await["policy"]["decision"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        }
    };
    assert_eq!(
        policy(http).await,
        "not_applied",
        "no rules file, no policy"
    );

    // A rules file set in the admin: the routing service is made.
    let rules = dir.path().join("routing.yaml");
    std::fs::write(&rules, "policies: []\n").unwrap();
    let set_rules = |path: String| {
        save(
            admin_http,
            json!([{"layer": "node", "service": "call-manager", "target": NODE,
                    "key": "routing.rules_file", "value": path}]),
        )
    };
    set_rules(rules.display().to_string()).await;
    until_true("the routing service is made", || async {
        policy(http).await != "not_applied"
    })
    .await;

    // A file that will not load: the service in use stays, and the beacon
    // says why.
    set_rules(dir.path().join("missing.yaml").display().to_string()).await;
    until_true("the failed rebuild is on the beacon", || async {
        beacon_check(&redis, "rebuild").await["ok"] == json!(false)
    })
    .await;
    assert_ne!(
        policy(http).await,
        "not_applied",
        "the service in use is kept"
    );
    set_rules(rules.display().to_string()).await;
    until_true("a good file clears the check", || async {
        beacon_check(&redis, "rebuild").await["ok"] == json!(true)
    })
    .await;

    // Another spool directory: the records from now go there.
    let spool = dir.path().join("cdr-moved");
    save(
        admin_http,
        json!([{"layer": "node", "service": "call-manager", "target": NODE,
                "key": "cdr.spool_dir", "value": spool.display().to_string()}]),
    )
    .await;
    until_true("the new spool is written to", || async {
        node_get(http, "/cdr/status").await["spool"]["dir"] == json!(spool.display().to_string())
    })
    .await;

    let b = beacon(&redis, NODE).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}

/// `docs/LIVE_SETTINGS.md` L2: the registrar, PBX features, queues and
/// presence switched off and on again without a restart — each answers
/// new requests as a node started without it, then as one with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_managers_features_are_switched_live() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    );
    let health = loopback(http, "/health");
    let _cm = Service::start("call-manager", BIN, &conf, &health).await;
    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);

    // The registrar: off, REGISTER is not taken here (a session manager).
    let registrar = |on: bool| {
        save(
            admin_http,
            json!([{"layer": "node", "service": "call-manager", "target": NODE,
                    "key": "registrar.enabled", "value": on}]),
        )
    };
    registrar(false).await;
    eventually("REGISTER is refused with the registrar off", || async {
        match phone.register().await {
            Ok(501) => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    registrar(true).await;
    eventually("REGISTER is taken again", || async {
        match phone.register().await {
            Ok(200) => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;

    // Presence: off, a presence SUBSCRIBE is a bad event here.
    let presence_code = || async {
        phone
            .subscribe(
                &format!("sip:{}@{REALM}", bob.username),
                "presence",
                60,
                None,
            )
            .await
            .map(|s| s.code)
            .unwrap_or(0)
    };
    service(admin_http, "presence.enabled", json!(false)).await;
    until_true("presence is off", || async { presence_code().await == 489 }).await;
    service(admin_http, "presence.enabled", json!(true)).await;
    until_true("presence is on", || async {
        (200..300).contains(&presence_code().await)
    })
    .await;

    // Queues and the PBX features, switched in one change: off, the node
    // says it runs no queues (which shows the change has landed) and *78
    // is not a feature code here.
    let queues_on = || async {
        let (_, body) = smoke::http_request(
            "GET",
            &loopback(http, "/queues"),
            &[("Authorization", "Bearer file-token")],
            None,
        )
        .await
        .unwrap_or_default();
        serde_json::from_str::<Value>(&body).unwrap_or(Value::Null)["error"].is_null()
    };
    let switch = |on: bool| {
        save(
            admin_http,
            json!([
                {"layer": "service", "service": "call-manager", "key": "queue.enabled", "value": on},
                {"layer": "service", "service": "call-manager", "key": "pbx.enabled", "value": on},
            ]),
        )
    };
    let dial_dnd = || async {
        if let Ok(call) = phone.call("*78").await {
            let _ = call.answered(SOON).await;
            let _ = call.ended(Duration::from_secs(10)).await;
        }
    };
    switch(true).await;
    until_true("queues are on", || async { queues_on().await }).await;
    switch(false).await;
    until_true("queues are off", || async { !queues_on().await }).await;
    dial_dnd().await;
    assert!(
        !dnd(&seed, &alice.username).await,
        "*78 does nothing with the PBX features off"
    );
    switch(true).await;
    until_true("queues are on", || async { queues_on().await }).await;
    eventually("*78 sets do not disturb again", || async {
        dial_dnd().await;
        if dnd(&seed, &alice.username).await {
            Ok(())
        } else {
            Err("not in do not disturb".to_string())
        }
    })
    .await;

    let b = beacon(&redis, NODE).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}

/// The port the node answers `call` on: its audio line's.
fn audio_port(sdp: &str) -> Option<u16> {
    sdp.lines()
        .find_map(|l| l.strip_prefix("m=audio "))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|port| port.parse().ok())
}

/// The RTP range is taken by the calls made after it changes
/// (`docs/LIVE_SETTINGS.md` L5): a call is anchored on a port of the new
/// range, without a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_rtp_range_is_taken_by_the_next_call() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;

    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &loopback(admin_http, "/api/v1/health"),
        ENV,
    )
    .await;
    let (sip, http) = (free_port(), free_port());
    let first = allocate_rtp_range(40);
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &dir.path().join("cm.settings.json"),
        first,
    );
    let cm = Service::start("call-manager", BIN, &conf, &loopback(http, "/health")).await;

    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let alice_phone = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    bob_phone.auto_answer(true);
    let anchored_on = || async {
        let call = alice_phone.call("1002").await.map_err(|e| e.to_string())?;
        call.answered(SOON).await.map_err(|e| e.to_string())?;
        let port = call.answer_sdp().as_deref().and_then(audio_port);
        let _ = call.hangup().await;
        port.ok_or_else(|| "no audio port in the answer".to_string())
    };
    let port = anchored_on().await.unwrap();
    assert!((first..first + 40).contains(&port), "{port} in {first}..");

    // A call kept up across the change (`docs/DEEP_TESTING_2.md` D5).
    let carol = seed.user("carol", "carol-secret", "1003").await;
    let dave = seed.user("dave", "dave-secret", "1004").await;
    let carol_phone = Phone::new(&carol.username, &carol.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(carol_phone.register().await.unwrap(), 200);
    let dave_phone = Phone::new(&dave.username, &dave.password, REALM, sip_addr)
        .await
        .unwrap();
    assert_eq!(dave_phone.register().await.unwrap(), 200);
    let (kept, kept_at_dave) = connect_to(&carol_phone, &dave_phone, "1004").await;
    both_ways(&kept, &kept_at_dave, "before the move").await;

    let moved = allocate_rtp_range(40);
    save(
        admin_http,
        json!([
            {"layer": "node", "service": "call-manager", "target": NODE,
             "key": "media.rtp_port_start", "value": moved},
            {"layer": "node", "service": "call-manager", "target": NODE,
             "key": "media.rtp_port_end", "value": moved + 40},
        ]),
    )
    .await;
    eventually("a new call is anchored in the new range", || async {
        let port = anchored_on().await?;
        if (moved..moved + 40).contains(&port) {
            Ok(())
        } else {
            Err(format!("anchored on {port}, not in {moved}.."))
        }
    })
    .await;
    both_ways(&kept, &kept_at_dave, "after the range moved").await;

    // The HTTP listener moved with the call up: the new port knows it.
    let moved_http = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": "call-manager", "target": NODE,
                "key": "http.bind_address", "value": format!("127.0.0.1:{moved_http}")}]),
    )
    .await;
    eventually("the moved listener lists the call", || async {
        let (code, body) = smoke::http_request(
            "GET",
            &loopback(moved_http, "/calls"),
            &[("Authorization", "Bearer file-token")],
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
        let calls: Value =
            serde_json::from_str(&body).map_err(|e| format!("{code} {body}: {e}"))?;
        match calls["calls"].as_array() {
            Some(c) if !c.is_empty() => Ok(()),
            _ => Err(format!("{code} {body}")),
        }
    })
    .await;
    both_ways(&kept, &kept_at_dave, "after the listener moved").await;
    kept.hangup().await.unwrap();
    assert!(kept_at_dave.ended(SOON).await);
    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// `a` calls `target`, which `b` answers.
async fn connect_to(a: &Phone, b: &Phone, target: &str) -> (fcp_testkit::Call, fcp_testkit::Call) {
    let call = a.call(target).await.unwrap();
    let Some(incoming) = b.incoming(SOON).await else {
        panic!("{target} did not ring");
    };
    let answered = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("the call is answered");
    (call, answered)
}

/// Caller and callee hear each other.
async fn both_ways(a: &fcp_testkit::Call, b: &fcp_testkit::Call, when: &str) {
    a.media().play_tone(440.0, 2000);
    assert!(
        b.media().heard(440, SOON).await,
        "{when}: Bob does not hear Alice"
    );
    b.media().play_tone(880.0, 2000);
    assert!(
        a.media().heard(880, SOON).await,
        "{when}: Alice does not hear Bob"
    );
}

/// The admin taken away with calls up (`docs/DEEP_TESTING_2.md` D5): the
/// call goes on, new calls are placed, the node restarted while the admin
/// is still away comes up on its last-known-good settings and carries
/// calls, and once the admin is back a live change reaches it without a
/// restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn calls_ride_out_the_admin_going_away_and_a_restart_without_it() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-secret", "1001").await;
    let bob = seed.user("bob", "bob-secret", "1002").await;
    let dir = smoke::temp_dir();
    let admin_http = free_port();
    let admin_conf = admin_config(admin_http, dir.path(), db.url(), &redis_url);
    let admin_health = loopback(admin_http, "/api/v1/health");
    let start_admin = || {
        Service::start_with(
            "admin",
            fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
            &admin_conf,
            &admin_health,
            ENV,
        )
    };
    let admin = start_admin().await;
    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("cm.settings.json");
    let conf = call_manager_config(
        sip,
        http,
        db.url(),
        &redis_url,
        admin_http,
        dir.path(),
        &cache,
        allocate_rtp_range(40),
    );
    let health = loopback(http, "/health");
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    until_beacon(&redis, "on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;

    let sip_addr = SocketAddr::from(([127, 0, 0, 1], sip));
    let phones = || async {
        let a = Phone::new(&alice.username, &alice.password, REALM, sip_addr)
            .await
            .unwrap();
        assert_eq!(a.register().await.unwrap(), 200);
        let b = Phone::new(&bob.username, &bob.password, REALM, sip_addr)
            .await
            .unwrap();
        assert_eq!(b.register().await.unwrap(), 200);
        (a, b)
    };
    let (alice_phone, bob_phone) = phones().await;
    let (up, up_at_bob) = connect_to(&alice_phone, &bob_phone, "1002").await;
    both_ways(&up, &up_at_bob, "before").await;

    // The admin is killed: the call goes on through several beacon ticks,
    // and a second call is placed.
    let _ = admin.kill().await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    both_ways(&up, &up_at_bob, "with the admin away").await;
    up.hangup().await.unwrap();
    assert!(up_at_bob.ended(SOON).await);
    let (second, second_at_bob) = connect_to(&alice_phone, &bob_phone, "1002").await;
    both_ways(&second, &second_at_bob, "a call placed with the admin away").await;
    second.hangup().await.unwrap();
    drop((alice_phone, bob_phone));

    // The node restarted with the admin still away: its last-known-good
    // settings, and calls.
    cm.stop().await;
    let cm = Service::start("call-manager", BIN, &conf, &health).await;
    until_beacon(&redis, "on its last-known-good settings", |s| {
        s["source"] == "last_known_good"
    })
    .await;
    let (alice_phone, bob_phone) = phones().await;
    let (third, third_at_bob) = connect_to(&alice_phone, &bob_phone, "1002").await;
    both_ways(&third, &third_at_bob, "after a restart without the admin").await;

    // The admin back: the node takes the admin's settings again, and a
    // live change reaches it with the call still up.
    let admin = start_admin().await;
    until_beacon(&redis, "back on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;
    platform(admin_http, "registrar.realm", json!("back.example")).await;
    eventually("the challenge in the new realm", || async {
        match challenge_realm(sip).await {
            Some(r) if r == "back.example" => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    both_ways(&third, &third_at_bob, "after the admin came back").await;
    third.hangup().await.unwrap();
    cm.stop().await;
    admin.stop().await;
    db.drop_db().await;
}
