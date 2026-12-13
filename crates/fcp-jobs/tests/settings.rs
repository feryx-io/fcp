//! fcp-jobs on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C8), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the retry
//!   policy and the job timeout, as `/status` reads them);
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

const BIN: &str = env!("CARGO_BIN_EXE_fcp-jobs");
const NODE: &str = "jobs-settings-1";
const KIND: &str = "jobs";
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

[redis]
url = "{redis}"
queue_prefix = "settings-test:"

[health]
enabled = true
bind_address = "127.0.0.1:{http}"

[workers]
count = 1

[retry]
max_retries = 4

[cdr]
database_url = "{db}"

{settings}
[logging]
level = "info"
format = "compact"
"#,
        redis = rig.redis_url,
        db = rig.db.url(),
        settings = rig.settings_section(),
    )
}

async fn status(http: u16) -> Value {
    get(&loopback(http, "/status"), None).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn jobs_runs_on_settings_the_admin_delivers() {
    let Some(rig) = Rig::new().await else { return };
    let admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;

    // The first start imported its file.
    let stored = rig.stored().await;
    assert_eq!(
        node_setting(&stored, "health.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    assert_eq!(
        node_setting(&stored, "retry.max_retries")["source"]["layer"],
        "service",
        "{stored}"
    );
    let b = until_beacon(&rig.redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(rig.cache().exists(), "the last-known-good file");
    assert_eq!(status(http).await["config"]["max_retries"], 4);

    // Live: the retry policy and the job timeout.
    save(
        rig.admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "retry.max_retries", "value": 9},
            {"layer": "service", "service": KIND, "key": "workers.job_timeout", "value": 77}
        ]),
    )
    .await;
    eventually("the new retry policy", async || {
        let s = status(http).await;
        s["config"]["max_retries"] == 9 && s["config"]["job_timeout_secs"] == 77
    })
    .await;

    // The listener moves live (`docs/LIVE_SETTINGS.md` L5); a restart key
    // saved with it is pending on the beacon, not applied.
    let moved = free_port();
    save(
        rig.admin_http,
        json!([
            {"layer": "node", "service": KIND, "target": NODE, "key": "health.bind_address", "value": format!("127.0.0.1:{moved}")},
            {"layer": "node", "service": KIND, "target": NODE, "key": "cdr.max_connections", "value": json!(7)},
        ]),
    )
    .await;
    let b = until_beacon(&rig.redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"cdr.max_connections".to_string())
            && !lists(s, "pending_restart").contains(&"health.bind_address".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    eventually("the listener moved", async || bound(moved)).await;
    node.stop().await;

    // The admin goes: the node restarts on its last-known-good file, with
    // the restart key taken at that start.
    admin.stop().await;
    let node = Service::start(KIND, BIN, &conf, &loopback(moved, "/health")).await;
    until_beacon(&rig.redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(
        status(moved).await["config"]["max_retries"],
        9,
        "the live key kept"
    );
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = rig.admin().await;
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "workers.count", "value": 2}]),
    )
    .await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &loopback(moved, "/health"),
        &[("FCP_JOBS_WORKERS", "3")],
    )
    .await;
    until_beacon(&rig.redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"workers.count".to_string())
    })
    .await;
    assert_eq!(status(moved).await["workers"]["total"], 3);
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
            // The health listener is how the sweep sees the node; the roles
            // have their own test below.
            keep: &["health.enabled", "cdr.enabled", "cdr_archive.enabled"],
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

/// The worker count, the health listener and the CDR processor follow
/// their settings without a restart (`docs/LIVE_SETTINGS.md` L4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_jobs_roles_follow_their_switches() {
    let Some(rig) = Rig::new().await else { return };
    let _admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    assert_eq!(status(http).await["workers"]["total"], 1);
    assert!(status(http).await["cdr"].is_null());

    // More workers, then fewer: those past the count leave between jobs.
    save(
        rig.admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "workers.count", "value": 3}]),
    )
    .await;
    eventually("three workers", async || {
        status(http).await["workers"]["total"] == 3
    })
    .await;
    save(
        rig.admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE, "key": "workers.count", "value": 1}]),
    )
    .await;
    eventually("one worker again", async || {
        status(http).await["workers"]["total"] == 1
    })
    .await;

    // The CDR processor started by its switch, and stopped by it.
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "cdr.enabled", "value": true}]),
    )
    .await;
    eventually("the CDR processor running", async || {
        status(http).await["cdr"].is_object()
    })
    .await;
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "cdr.enabled", "value": false}]),
    )
    .await;
    eventually("the CDR processor stopped", async || {
        status(http).await["cdr"].is_null()
    })
    .await;

    // The health listener closed, then opened again.
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "health.enabled", "value": false}]),
    )
    .await;
    eventually("the listener closed", async || !bound(http)).await;
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "health.enabled", "value": true}]),
    )
    .await;
    eventually("the listener open", async || {
        code(http, "/health", "").await == 200
    })
    .await;
    let b = beacon(&rig.redis).await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    rig.db.drop_db().await;
}
