//! The WebRTC gateway on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C7), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the operator
//!   tokens, the join page);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store;
//! - its `[e911]` lists are checked against the tenants' emergency
//!   configurations and are drift after, and it classifies by every
//!   tenant's numbers, a change taken within seconds (C9f2).
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-webrtc-gw");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "webrtc-settings-1";
const KIND: &str = "webrtc-gateway";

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

/// The node's beacon as Redis has it.
async fn beacon(redis: &fcp_storage_redis::RedisStorage) -> Value {
    let mut conn = redis.connection();
    let raw: Option<String> = redis::cmd("GET")
        .arg(redis.key(&format!("service:{NODE}")))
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
        let b = beacon(redis).await;
        if check(&b["settings"]) {
            return b;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {b}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[allow(dead_code)]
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

/// What the node's operator route answers `token` with.
async fn api_code(http: u16, token: &str) -> u16 {
    reqwest::Client::new()
        .get(loopback(http, "/status"))
        .bearer_auth(token)
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// Whether something holds `port` on the loopback (UDP).
fn bound(port: u16) -> bool {
    std::net::UdpSocket::bind(("127.0.0.1", port)).is_err()
}

async fn join_page(http: u16) -> u16 {
    reqwest::get(loopback(http, "/join"))
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}
#[allow(clippy::too_many_arguments)]
fn node_config(
    sip: u16,
    http: u16,
    dir: &Path,
    db: &str,
    redis: &str,
    admin: u16,
    cache: &Path,
) -> String {
    let _ = (sip, db, dir);
    format!(
        r#"[service]
node_id = "{NODE}"
shutdown_timeout_secs = 5

[sip]
udp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"

[storage]
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
serve_join_page = true

[tls]
enabled = false

[auth]
tokens = ["file-token"]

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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_runs_on_settings_the_admin_delivers() {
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

    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("node.settings.json");
    let conf = node_config(
        sip,
        http,
        dir.path(),
        db.url(),
        &redis_url,
        admin_http,
        &cache,
    );
    let health = loopback(http, "/health");
    let node = Service::start(KIND, BIN, &conf, &health).await;

    // The first start imported its file: its binds at its own layer, its
    // token at the kind's, sealed.
    let stored = get(
        &loopback(
            admin_http,
            &format!("/api/v1/system/settings/nodes/{NODE}?service={KIND}"),
        ),
        Some(ADMIN_TOKEN),
    )
    .await;
    let bind = node_setting(&stored, "sip.udp_bind");
    assert_eq!(bind["source"]["layer"], "node", "{stored}");
    assert_eq!(
        node_setting(&stored, "auth.tokens")["set"],
        true,
        "{stored}"
    );
    let b = until_beacon(&redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(cache.exists(), "the last-known-good file");
    assert_eq!(api_code(http, "file-token").await, 200);

    // Live: the API token, read per request.
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "auth.tokens", "value": ["store-token"]}]),
    )
    .await;
    eventually("the new token", async || {
        api_code(http, "store-token").await == 200
    })
    .await;
    assert_eq!(api_code(http, "file-token").await, 401, "the old token");

    // Live: the join page, served or not per request.
    assert_eq!(join_page(http).await, 200);
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "http.serve_join_page", "value": false}]),
    )
    .await;
    eventually("the join page gone", async || join_page(http).await == 404).await;

    // A restart key: pending on the beacon, not applied.
    let moved = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "sip.udp_bind", "value": format!("127.0.0.1:{moved}")}]),
    )
    .await;
    let b = until_beacon(&redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"sip.udp_bind".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    assert!(!bound(moved), "a restart key is not applied live");
    node.stop().await;

    // The admin goes: the node restarts on its last-known-good file, with
    // the restart key taken at that start.
    admin.stop().await;
    let node = Service::start(KIND, BIN, &conf, &health).await;
    until_beacon(&redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(api_code(http, "store-token").await, 200);
    assert!(bound(moved), "the restart key taken at the start");
    assert_eq!(join_page(http).await, 404, "the live key kept");
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = start_admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &health,
        &[("FCP_WEBRTC_GW_AUTH_TOKENS", "pinned-token")],
    )
    .await;
    until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"auth.tokens".to_string())
    })
    .await;
    assert_eq!(api_code(http, "pinned-token").await, 200);
    assert_eq!(api_code(http, "store-token").await, 401);
    node.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// The emergency numbers the node treats as such, and whether the
/// tenants' were read from the admin.
async fn emergency(http: u16) -> (Vec<String>, bool) {
    let status = get(&loopback(http, "/status"), Some("file-token")).await;
    (
        lists(&status["emergency"]["numbers"], "emergency_numbers"),
        status["emergency"]["from_admin"] == true,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_classifies_by_every_tenants_emergency_numbers() {
    use fcp_core::e911::EmergencyStore;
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
    // A tenant dialing 112 as well.
    let seed = fcp_testkit::Seed::new(db.url(), "gateway.test").await;
    let emergency_store =
        fcp_storage_postgres::emergency::PostgresEmergencyStore::new(seed.storage().pool().clone());
    let mut config = fcp_core::e911::EmergencyConfig::defaults(seed.tenant_id);
    config.emergency_numbers = vec!["911".into(), "112".into()];
    emergency_store.put_emergency_config(&config).await.unwrap();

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
    let cache = dir.path().join("node.settings.json");
    let conf = format!(
        "{}\n[e911]\nemergency_numbers = [\"911\", \"112\"]\n",
        node_config(
            sip,
            http,
            dir.path(),
            db.url(),
            &redis_url,
            admin_http,
            &cache
        )
    );
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    until_beacon(&redis, "imported", |s| s["imported"] == true).await;
    // The file's list is the tenants' now: drift.
    until_beacon(&redis, "the file's list is drift", |s| {
        lists(s, "drift")
            .iter()
            .any(|d| d == "e911.emergency_numbers")
    })
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
    loop {
        let (numbers, from_admin) = emergency(http).await;
        if from_admin && numbers.contains(&"112".to_string()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the tenants' numbers read: {numbers:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // A tenant's number added in the admin is classified within seconds.
    config.emergency_numbers.push("999".into());
    emergency_store.put_emergency_config(&config).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
    while !emergency(http).await.0.contains(&"999".to_string()) {
        assert!(tokio::time::Instant::now() < deadline, "999 classified");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // A browser dialing it with no caller is refused as an emergency call.
    let res = reqwest::Client::new()
        .post(loopback(http, "/v1/calls"))
        .bearer_auth("file-token")
        .json(&json!({"destination": "9999"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        res.status().as_u16(),
        403,
        "{}",
        res.text().await.unwrap_or_default()
    );
    node.stop().await;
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
    let cache = dir.path().join("node.settings.json");
    let conf = node_config(
        sip,
        http,
        dir.path(),
        db.url(),
        &redis_url,
        admin_http,
        &cache,
    );
    let health = loopback(http, "/health");
    let _node = Service::start(KIND, BIN, &conf, &health).await;

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: admin_http,
            admin_token: ADMIN_TOKEN,
            kind: KIND,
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

/// The node's `rebuild` check as its beacon has it.
async fn rebuild_check(redis: &fcp_storage_redis::RedisStorage) -> Value {
    let b = beacon(redis).await;
    b["checks"]
        .as_array()
        .and_then(|c| c.iter().find(|c| c["name"] == "rebuild").cloned())
        .unwrap_or(Value::Null)
}

/// `docs/LIVE_SETTINGS.md` L3: what the gateway made once at startup taken
/// again — CORS and the rate limit per request, the session records'
/// spool started when `[cdr]` comes to name one and a spool that cannot be
/// started refused, keeping the one in use and saying so on the beacon —
/// with nothing waiting for a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateways_components_are_made_again() {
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
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;
    let (sip, http) = (free_port(), free_port());
    let cache = dir.path().join("node.settings.json");
    let conf = node_config(
        sip,
        http,
        dir.path(),
        db.url(),
        &redis_url,
        admin_http,
        &cache,
    );
    let health = loopback(http, "/health");
    let _node = Service::start(KIND, BIN, &conf, &health).await;
    until_beacon(&redis, "on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;
    // CORS: off, no origin is allowed; on with the origin listed, it is.
    const ORIGIN: &str = "https://app.example";
    let allowed = || async {
        reqwest::Client::new()
            .get(loopback(http, "/health"))
            .header("Origin", ORIGIN)
            .send()
            .await
            .ok()
            .and_then(|r| {
                r.headers()
                    .get("access-control-allow-origin")
                    .map(|v| v.to_str().unwrap_or_default().to_string())
            })
    };
    assert_eq!(allowed().await, None, "CORS starts off");
    save(
        admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "http.enable_cors", "value": true},
            {"layer": "service", "service": KIND, "key": "http.allowed_origins", "value": [ORIGIN]},
        ]),
    )
    .await;
    eventually("the origin is allowed", async || {
        allowed().await.as_deref() == Some(ORIGIN)
    })
    .await;

    // The session records' spool: started when `[cdr]` names one, and a
    // directory that cannot be made refused with the spool kept.
    let spool = dir.path().join("cdr-spool");
    save(
        admin_http,
        json!([
            {"layer": "node", "service": KIND, "target": NODE, "key": "cdr.spool_dir",
             "value": spool.display().to_string()},
            {"layer": "service", "service": KIND, "key": "cdr.sink", "value": "stream"},
        ]),
    )
    .await;
    eventually("the spool is started", async || spool.is_dir()).await;
    let blocker = dir.path().join("a-file");
    std::fs::write(&blocker, b"not a directory").unwrap();
    save(
        admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "cdr.spool_dir",
                "value": blocker.join("spool").display().to_string()}]),
    )
    .await;
    eventually("the refused spool is on the beacon", async || {
        rebuild_check(&redis).await["ok"] == json!(false)
    })
    .await;
    save(
        admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "cdr.spool_dir",
                "value": dir.path().join("cdr-moved").display().to_string()}]),
    )
    .await;
    eventually("a good spool clears the check", async || {
        rebuild_check(&redis).await["ok"] == json!(true)
    })
    .await;
    assert!(dir.path().join("cdr-moved").is_dir(), "the new spool");

    // The rate limit: two requests a minute, the third refused.
    save(
        admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "http.rate_limit_requests", "value": 2},
            {"layer": "service", "service": KIND, "key": "http.rate_limit_window_secs", "value": 60},
        ]),
    )
    .await;
    eventually("the third request in the window is refused", async || {
        api_code(http, "file-token").await == 429
    })
    .await;

    let b = beacon(&redis).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}
