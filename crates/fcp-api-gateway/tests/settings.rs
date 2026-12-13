//! The API gateway on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C8), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (a backend's
//!   address, the rate limit);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

#![allow(dead_code)]

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-api-gateway");
const NODE: &str = "gateway-settings-1";
const KIND: &str = "api-gateway";
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];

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

/// Whether something holds `port` on the loopback (TCP).
fn bound(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// What `path` on the node answers `token` with.
async fn code(port: u16, path: &str, token: &str) -> u16 {
    reqwest::Client::new()
        .get(loopback(port, path))
        .bearer_auth(token)
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// The admin, Postgres and Redis every test here runs against; `None`
/// (skipped) without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.
struct Rig {
    db: TestDatabase,
    redis_url: String,
    redis: fcp_storage_redis::RedisStorage,
    dir: tempfile::TempDir,
    admin_http: u16,
    admin_conf: String,
}

impl Rig {
    async fn new() -> Option<Self> {
        let Some(db) = TestDatabase::create().await else {
            eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
            return None;
        };
        let Some(redis_url) = private_redis_url() else {
            eprintln!("FCP_TEST_REDIS_URL not set; skipping");
            return None;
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
        Some(Self {
            db,
            redis_url,
            redis,
            dir,
            admin_http,
            admin_conf,
        })
    }

    async fn admin(&self) -> Service {
        Service::start_with(
            "admin",
            fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
            &self.admin_conf,
            &loopback(self.admin_http, "/api/v1/health"),
            ENV,
        )
        .await
    }

    /// What the store holds for the node.
    async fn stored(&self) -> Value {
        get(
            &loopback(
                self.admin_http,
                &format!("/api/v1/system/settings/nodes/{NODE}?service={KIND}"),
            ),
            Some(ADMIN_TOKEN),
        )
        .await
    }

    /// The node's `[settings]`, its last-known-good file in the rig's
    /// directory.
    fn settings_section(&self) -> String {
        format!(
            r#"[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{cache}"
"#,
            admin = self.admin_http,
            cache = smoke::toml_path(&self.cache()),
        )
    }

    fn cache(&self) -> std::path::PathBuf {
        self.dir.path().join("node.settings.json")
    }
}

fn node_config(rig: &Rig, http: u16) -> String {
    format!(
        r#"[service]
node_id = "{NODE}"

[gateway]
bind_address = "127.0.0.1:{http}"

[backends.admin]
url = "http://127.0.0.1:{admin}"

[redis]
url = "{redis}"

[rate_limit]
enabled = false

[cache]
enabled = false

{settings}
[logging]
level = "info"
format = "compact"
"#,
        admin = rig.admin_http,
        redis = rig.redis_url,
        settings = rig.settings_section(),
    )
}

/// The admin backend's address as `/gateway/status` reports it.
async fn admin_backend(http: u16) -> String {
    get(&loopback(http, "/gateway/status"), None).await["backends"]["admin"]["url"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_runs_on_settings_the_admin_delivers() {
    let Some(rig) = Rig::new().await else { return };
    let admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;

    // The first start imported its file: its bind at its own layer, the
    // backend's address at the platform's.
    let stored = rig.stored().await;
    assert_eq!(
        node_setting(&stored, "gateway.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    assert_eq!(
        node_setting(&stored, "backends.admin.url")["source"]["layer"],
        "platform",
        "{stored}"
    );
    let b = until_beacon(&rig.redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(rig.cache().exists(), "the last-known-good file");

    // Live: a backend's address, read per request and probed again.
    let elsewhere = format!("http://127.0.0.1:{}", free_port());
    save(
        rig.admin_http,
        json!([{"layer": "platform", "key": "backends.admin.url", "value": elsewhere}]),
    )
    .await;
    eventually("the new backend", async || {
        admin_backend(http).await == elsewhere
    })
    .await;

    // Live: the rate limit, on at one a minute, then off again.
    save(
        rig.admin_http,
        json!([
            {"layer": "platform", "key": "rate_limit.enabled", "value": true},
            {"layer": "platform", "key": "rate_limit.default_requests_per_minute", "value": 1},
            {"layer": "platform", "key": "rate_limit.burst_size", "value": 1}
        ]),
    )
    .await;
    eventually("the rate limit", async || {
        code(http, "/health", "-").await == 429
    })
    .await;
    save(
        rig.admin_http,
        json!([{"layer": "platform", "key": "rate_limit.enabled", "value": false}]),
    )
    .await;
    eventually("no rate limit", async || {
        code(http, "/health", "-").await == 200
    })
    .await;

    // The listener moves live (`docs/LIVE_SETTINGS.md` L5): nothing is
    // pending, and the beacon names the new address.
    let moved = free_port();
    save(
        rig.admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "gateway.bind_address", "value": format!("127.0.0.1:{moved}")}]),
    )
    .await;
    eventually("the listener moved", async || bound(moved)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let b = loop {
        let b = beacon(&rig.redis).await;
        if b["http_address"] == format!("127.0.0.1:{moved}") {
            break b;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the beacon names the new address: {b}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    assert!(
        !lists(&b["settings"], "pending_restart").contains(&"gateway.bind_address".to_string()),
        "a live key is not pending"
    );
    let version = b["settings"]["version"].as_i64().unwrap();
    node.stop().await;

    // The admin goes: the node restarts on its last-known-good file, with
    // the restart key taken at that start.
    admin.stop().await;
    let node = Service::start(KIND, BIN, &conf, &loopback(moved, "/health")).await;
    until_beacon(&rig.redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(admin_backend(moved).await, elsewhere, "the live key kept");
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = rig.admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &loopback(http, "/health"),
        &[("FCP_GATEWAY_BIND_ADDR", &format!("127.0.0.1:{http}"))],
    )
    .await;
    until_beacon(&rig.redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"gateway.bind_address".to_string())
    })
    .await;
    assert!(!bound(moved), "the store's bind is not taken");
    node.stop().await;
    admin.stop().await;
    rig.db.drop_db().await;
}

/// Every live key of the service changed through the admin, and the node
/// seen to take them all and go on serving (`docs/LIVE_SETTINGS.md` §4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_live_key_is_taken() {
    let Some(rig) = Rig::new().await else { return };
    let _admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let health = loopback(http, "/health");
    let _node = Service::start(KIND, BIN, &conf, &health).await;

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: rig.admin_http,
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

/// What the gateway's CORS answers `origin` with.
async fn allowed_origin(http: u16, origin: &str) -> Option<String> {
    reqwest::Client::new()
        .get(loopback(http, "/gateway/status"))
        .header("Origin", origin)
        .send()
        .await
        .ok()?
        .headers()
        .get("access-control-allow-origin")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// The CORS policy follows `[cors]` without a restart
/// (`docs/LIVE_SETTINGS.md` L4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateways_cors_is_taken_live() {
    let Some(rig) = Rig::new().await else { return };
    let _admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    assert_eq!(
        allowed_origin(http, "https://a.example").await.as_deref(),
        Some("*")
    );

    save(
        rig.admin_http,
        json!([
            {"layer": "platform", "key": "cors.allow_all_origins", "value": false},
            {"layer": "platform", "key": "cors.allowed_origins", "value": ["https://b.example"]}
        ]),
    )
    .await;
    eventually("only b allowed", async || {
        allowed_origin(http, "https://b.example").await.as_deref() == Some("https://b.example")
    })
    .await;
    assert_eq!(allowed_origin(http, "https://a.example").await, None);

    save(
        rig.admin_http,
        json!([{"layer": "platform", "key": "cors.enabled", "value": false}]),
    )
    .await;
    eventually("CORS off", async || {
        allowed_origin(http, "https://b.example").await.is_none()
    })
    .await;
    rig.db.drop_db().await;
}
