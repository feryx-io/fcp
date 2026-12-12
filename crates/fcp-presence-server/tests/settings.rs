//! The presence server on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C6), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the API token,
//!   the realm a SUBSCRIBE is challenged in);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-presence");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "presence-settings-1";

fn admin_config(http: u16, dir: &Path, db: &str, redis: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "settings-delivery-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{ADMIN_TOKEN}"

[storage]
database_url = "{db}"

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

fn presence_config(sip: u16, http: u16, db: &str, redis: &str, admin: u16, cache: &Path) -> String {
    format!(
        r#"[service]
node_id = "{NODE}"
shutdown_timeout_secs = 5

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
local_uri = "sip:presence@127.0.0.1:{sip}"
auth_enabled = true
realm = "file.example"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "file-token"

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{cache}"

[logging]
level = "info"
format = "compact"
"#,
        cache = smoke::toml_path(cache),
    )
}

async fn get(url: &str, token: Option<&str>) -> Value {
    let mut req = reqwest::Client::new().get(url);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    req.send()
        .await
        .expect("it answers")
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

/// The presence server's beacon as Redis has it.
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

async fn eventually(what: &str, check: impl AsyncFn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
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

async fn api_code(http: u16, token: &str) -> u16 {
    reqwest::Client::new()
        .get(loopback(http, "/v1/metrics"))
        .bearer_auth(token)
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// A SUBSCRIBE without credentials over UDP: the realm its challenge names.
async fn challenge_realm(sip: u16) -> Option<String> {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();
    let branch = format!("z9hG4bK{}", uuid::Uuid::new_v4().simple());
    let call_id = uuid::Uuid::new_v4().simple().to_string();
    let request = format!(
        "SUBSCRIBE sip:bob@127.0.0.1:{sip} SIP/2.0\r\n\
         Via: SIP/2.0/UDP {local};branch={branch};rport\r\n\
         Max-Forwards: 70\r\n\
         From: <sip:alice@127.0.0.1>;tag=a1\r\n\
         To: <sip:bob@127.0.0.1>\r\n\
         Call-ID: {call_id}\r\n\
         CSeq: 1 SUBSCRIBE\r\n\
         Contact: <sip:alice@{local}>\r\n\
         Event: presence\r\n\
         Accept: application/pidf+xml\r\n\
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
        if !(text.starts_with("SIP/2.0 401") || text.starts_with("SIP/2.0 407")) {
            continue;
        }
        let at = text.find("realm=\"")? + 7;
        let end = text[at..].find('"')?;
        return Some(text[at..at + end].to_string());
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_presence_server_runs_on_settings_the_admin_delivers() {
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
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("presence.settings.json");
    let conf = presence_config(sip, http, db.url(), &redis_url, admin_http, &cache);
    let health = loopback(http, "/health");
    let presence = Service::start("presence", BIN, &conf, &health).await;

    // The first start imported its file: the node's binds at its own
    // layer, the realm at the platform's, the token at the kind's.
    let node = get(
        &loopback(
            admin_http,
            &format!("/api/v1/system/settings/nodes/{NODE}?service=presence"),
        ),
        Some(ADMIN_TOKEN),
    )
    .await;
    let udp = node_setting(&node, "sip.udp_bind");
    assert_eq!(udp["value"], format!("127.0.0.1:{sip}"), "{node}");
    assert_eq!(udp["source"]["layer"], "node", "{node}");
    assert_eq!(node_setting(&node, "sip.realm")["value"], "file.example");
    assert_eq!(node_setting(&node, "http.api_token")["set"], true);
    let b = until_beacon(&redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(cache.exists(), "the last-known-good file");
    assert_eq!(api_code(http, "file-token").await, 200);
    assert_eq!(challenge_realm(sip).await.as_deref(), Some("file.example"));

    // Live: the API token, read per request.
    save(
        admin_http,
        json!([{"layer": "service", "service": "presence", "key": "http.api_token", "value": "store-token"}]),
    )
    .await;
    eventually("the new token", async || {
        api_code(http, "store-token").await == 200
    })
    .await;
    assert_eq!(api_code(http, "file-token").await, 401, "the old token");

    // Live: the realm a SUBSCRIBE is challenged in.
    save(
        admin_http,
        json!([{"layer": "platform", "key": "sip.realm", "value": "store.example"}]),
    )
    .await;
    eventually("the new realm", async || {
        challenge_realm(sip).await.as_deref() == Some("store.example")
    })
    .await;

    // A restart key: pending on the beacon, not applied.
    let tcp = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": "presence", "target": NODE, "key": "sip.tcp_bind", "value": format!("127.0.0.1:{tcp}")}]),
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
    presence.stop().await;

    // The admin goes: the server restarts on its last-known-good file.
    admin.stop().await;
    let presence = Service::start("presence", BIN, &conf, &health).await;
    until_beacon(&redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(api_code(http, "store-token").await, 200);
    assert_eq!(challenge_realm(sip).await.as_deref(), Some("store.example"));
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", tcp))
            .await
            .is_ok(),
        "the restart key taken at the start"
    );
    presence.stop().await;

    // A pin from the environment wins over the store.
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;
    let presence = Service::start_with(
        "presence",
        BIN,
        &conf,
        &health,
        &[("FCP_PRESENCE_API_TOKEN", "pinned-token")],
    )
    .await;
    until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"http.api_token".to_string())
    })
    .await;
    assert_eq!(api_code(http, "pinned-token").await, 200);
    assert_eq!(api_code(http, "store-token").await, 401);
    presence.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// Every live key changed through the admin and taken by the node
/// (`docs/LIVE_SETTINGS.md` §4, L0b).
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
    let cache = dir.path().join("presence.settings.json");
    let conf = presence_config(sip, http, db.url(), &redis_url, admin_http, &cache);
    let health = loopback(http, "/health");
    let _presence = Service::start("presence", BIN, &conf, &health).await;

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: admin_http,
            admin_token: ADMIN_TOKEN,
            kind: "presence",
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

async fn code_at(http: u16, path: &str) -> u16 {
    reqwest::Client::new()
        .get(loopback(http, path))
        .bearer_auth("file-token")
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// XCAP's routes follow `[xcap]` without a restart
/// (`docs/LIVE_SETTINGS.md` L4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_xcap_routes_follow_their_settings() {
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
    let cache = dir.path().join("presence.settings.json");
    let conf = presence_config(sip, http, db.url(), &redis_url, admin_http, &cache);
    let _presence = Service::start("presence", BIN, &conf, &loopback(http, "/health")).await;

    let caps = "/xcap-root/xcap-caps/global/index";
    assert_eq!(code_at(http, caps).await, 200);
    save(
        admin_http,
        json!([{"layer": "service", "service": "presence", "key": "xcap.enabled", "value": false}]),
    )
    .await;
    eventually("XCAP off", async || code_at(http, caps).await == 404).await;
    save(
        admin_http,
        json!([
            {"layer": "service", "service": "presence", "key": "xcap.enabled", "value": true},
            {"layer": "service", "service": "presence", "key": "xcap.root_path", "value": "/xcap"}
        ]),
    )
    .await;
    eventually("XCAP under its new root", async || {
        code_at(http, "/xcap/xcap-caps/global/index").await == 200
    })
    .await;
    assert_eq!(code_at(http, caps).await, 404, "the old root gone");
    assert_eq!(code_at(http, "/health").await, 200);
    db.drop_db().await;
}
