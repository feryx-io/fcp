//! The conference server on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C7), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the HTTP
//!   token, `[conference]` reloaded into the handler);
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

const BIN: &str = env!("CARGO_BIN_EXE_fcp-conference");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "conference-settings-1";
const KIND: &str = "conference";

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

/// Whether something holds `port` on the loopback (TCP).
fn bound(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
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
    let _ = (sip, db);
    format!(
        r#"[service]
node_id = "{NODE}"
shutdown_timeout_secs = 5
[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
local_uri = "sip:conference@127.0.0.1:{sip}"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "file-token"

[conference]
recordings_dir = "{dir}/recordings"
announcements_dir = "{dir}/announcements"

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
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_conference_server_runs_on_settings_the_admin_delivers() {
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
        node_setting(&stored, "http.auth_token")["set"],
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
        json!([{"layer": "service", "service": KIND, "key": "http.auth_token", "value": "store-token"}]),
    )
    .await;
    eventually("the new token", async || {
        api_code(http, "store-token").await == 200
    })
    .await;
    assert_eq!(api_code(http, "file-token").await, 401, "the old token");

    // A restart key: pending on the beacon, not applied.
    let moved = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "sip.tcp_bind", "value": format!("127.0.0.1:{moved}")}]),
    )
    .await;
    let b = until_beacon(&redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"sip.tcp_bind".to_string())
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
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = start_admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &health,
        &[("FCP_CONFERENCE_AUTH_TOKEN", "pinned-token")],
    )
    .await;
    until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"http.auth_token".to_string())
    })
    .await;
    assert_eq!(api_code(http, "pinned-token").await, 200);
    assert_eq!(api_code(http, "store-token").await, 401);
    node.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// Every live key of the service changed through the admin, and the node
/// seen to take it (`docs/LIVE_SETTINGS.md` §4, L0b).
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

/// `docs/LIVE_SETTINGS.md` L3: what the conference server made once at
/// startup is made or set again — the video budget, the room's speech
/// (a provider that cannot be made keeps the one in use and says so on
/// the beacon), the HTTP API's body limit and rate limit — with nothing
/// waiting for a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_conference_servers_components_are_made_again() {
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
    let set = |key: &'static str, value: Value| {
        save(
            admin_http,
            json!([{"layer": "node", "service": KIND, "target": NODE, "key": key, "value": value}]),
        )
    };
    let status = || get_status(http);

    // The video budget: the link and the headroom, from the next join.
    set("conference.video_egress_mbps", json!(123)).await;
    eventually("the egress budget", async || {
        status().await["video_capacity"]["egress"]["total"] == json!(123_000)
    })
    .await;
    let total = |v: &Value| v["video_capacity"]["total"].as_u64().unwrap_or(0);
    let before = total(&status().await);
    set("conference.video_budget_headroom", json!(0.4)).await;
    eventually("the budget at the new headroom", async || {
        let now = total(&status().await);
        now > 0 && now < before
    })
    .await;

    // The room's speech: a provider that cannot be made keeps the one in
    // use and fails the `rebuild` check until one can.
    save(
        admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "tts.enabled", "value": true},
            {"layer": "service", "service": KIND, "key": "tts.provider", "value": "openai"},
        ]),
    )
    .await;
    eventually("the failed rebuild on the beacon", async || {
        rebuild_check(&redis).await["ok"] == json!(false)
    })
    .await;
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "tts.enabled", "value": false}]),
    )
    .await;
    eventually("speech off clears the check", async || {
        rebuild_check(&redis).await["ok"] == json!(true)
    })
    .await;

    // The body limit, per request.
    let post = |bytes: usize| async move {
        reqwest::Client::new()
            .post(loopback(http, "/meetings"))
            .bearer_auth("file-token")
            .header("content-type", "application/json")
            .body(vec![b' '; bytes])
            .send()
            .await
            .map(|r| r.status().as_u16())
            .unwrap_or(0)
    };
    assert_ne!(post(4096).await, 413, "4 KiB fits the default");
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "http.max_body_size_kb", "value": 1}]),
    )
    .await;
    eventually("4 KiB is refused at 1 KiB", async || {
        post(4096).await == 413
    })
    .await;

    // The rate limit, per request.
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "http.rate_limit_rps", "value": 1}]),
    )
    .await;
    eventually(
        "a second request within the second is refused",
        async || {
            let _ = api_code(http, "file-token").await;
            api_code(http, "file-token").await == 429
        },
    )
    .await;

    let b = beacon(&redis).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}

async fn get_status(http: u16) -> Value {
    get(&loopback(http, "/status"), Some("file-token")).await
}
