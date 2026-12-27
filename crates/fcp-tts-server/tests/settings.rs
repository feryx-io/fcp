//! The TTS server on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C8), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it; its providers stay in
//!   its file (content, §2.9);
//! - live keys changed in the admin are used within seconds (its tokens);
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

const BIN: &str = env!("CARGO_BIN_EXE_fcp-tts");
const NODE: &str = "tts-settings-1";
const KIND: &str = "tts";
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

[http]
bind_address = "127.0.0.1:{http}"

[auth]
tokens = ["file-token"]

[tts]
default_provider = "stub"
cache_dir = "{dir}/tts-cache"

# Provider construction is lazy, so a placeholder key is enough to start.
[[tts.providers]]
name = "stub"
type = "openai"
api_key = "sk-settings-test"

[cluster]
redis_url = "{redis}"

{settings}
[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(rig.dir.path()),
        redis = rig.redis_url,
        settings = rig.settings_section(),
    )
}

const API: &str = "/v1/providers";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_tts_server_runs_on_settings_the_admin_delivers() {
    let Some(rig) = Rig::new().await else { return };
    let admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;

    // The first start imported its file: its bind at its own layer, its
    // tokens at the kind's, sealed.
    let stored = rig.stored().await;
    assert_eq!(
        node_setting(&stored, "http.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    assert_eq!(
        node_setting(&stored, "auth.tokens")["set"],
        true,
        "{stored}"
    );
    let b = until_beacon(&rig.redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(rig.cache().exists(), "the last-known-good file");
    assert_eq!(code(http, API, "file-token").await, 200);

    // Live: the tokens, read per request.
    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "auth.tokens", "value": ["store-token"]}]),
    )
    .await;
    eventually("the new token", async || {
        code(http, API, "store-token").await == 200
    })
    .await;
    assert_eq!(code(http, API, "file-token").await, 401, "the old token");

    // The listener moves live (`docs/LIVE_SETTINGS.md` L5); a restart key
    // saved with it is pending on the beacon, not applied.
    let moved = free_port();
    let dir = std::env::temp_dir().join(format!("fcp-settings-moved-{moved}"));
    save(
        rig.admin_http,
        json!([
            {"layer": "node", "service": KIND, "target": NODE, "key": "http.bind_address", "value": format!("127.0.0.1:{moved}")},
            {"layer": "node", "service": KIND, "target": NODE, "key": "tts.cache_dir", "value": dir.display().to_string()},
        ]),
    )
    .await;
    let b = until_beacon(&rig.redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"tts.cache_dir".to_string())
            && !lists(s, "pending_restart").contains(&"http.bind_address".to_string())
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
        code(moved, API, "store-token").await,
        200,
        "the live key kept"
    );
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = rig.admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &loopback(moved, "/health"),
        &[("FCP_TTS_AUTH_TOKENS", "pinned-token")],
    )
    .await;
    until_beacon(&rig.redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"auth.tokens".to_string())
    })
    .await;
    assert_eq!(code(moved, API, "pinned-token").await, 200);
    assert_eq!(code(moved, API, "store-token").await, 401);
    node.stop().await;
    admin.stop().await;
    rig.db.drop_db().await;
}

/// Every live key changed through the admin and taken by the node
/// (`docs/LIVE_SETTINGS.md` §4, L0b).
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
            // A default naming no provider is refused by a rebuild: its own
            // test below.
            keep: &["tts.default_provider", "stt.default_provider"],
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

/// The providers made again when their defaults change
/// (`docs/LIVE_SETTINGS.md` L4): a default naming no provider keeps those
/// in use and fails the beacon's `rebuild` check; a good change clears it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_speech_providers_are_made_again() {
    let Some(rig) = Rig::new().await else { return };
    let _admin = rig.admin().await;
    let http = free_port();
    let conf = node_config(&rig, http);
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    let stats = async || get(&loopback(http, "/v1/cache/stats"), Some("file-token")).await;
    assert_eq!(stats().await["max_size_mb"], 1000, "{}", stats().await);

    save(
        rig.admin_http,
        json!([{"layer": "service", "service": KIND, "key": "tts.default_provider", "value": "missing"}]),
    )
    .await;
    eventually("the rebuild refused", async || {
        rebuild_check(&rig.redis).await["ok"] == json!(false)
    })
    .await;
    assert_eq!(code(http, API, "file-token").await, 200, "still serving");

    save(
        rig.admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "tts.default_provider", "value": "stub"},
            {"layer": "node", "service": KIND, "target": NODE, "key": "tts.cache_max_size_mb", "value": 64}
        ]),
    )
    .await;
    eventually("made again with the new cache size", async || {
        stats().await["max_size_mb"] == 64
    })
    .await;
    eventually("the rebuild check clear", async || {
        rebuild_check(&rig.redis).await["ok"] == json!(true)
    })
    .await;
    rig.db.drop_db().await;
}

/// The compose stack's way: the platform's providers shipped in the seed
/// (`[settings] import_file`), not the node's file. At the first start they
/// move to the database and the server speaks with them, and the node's
/// file sets nothing the store holds, so there is no drift to warn of at
/// every start (D8, 2026-12-27: `keys=["tts.providers"]` from the shipped
/// file at each start).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn providers_shipped_in_the_seed_move_without_drift() {
    let Some(rig) = Rig::new().await else { return };
    let _admin = rig.admin().await;
    let http = free_port();
    let seed = rig.dir.path().join("seed.toml");
    std::fs::write(
        &seed,
        r#"[tts]
default_provider = "stub"

# Provider construction is lazy, so a placeholder key is enough to start.
[[tts.providers]]
name = "stub"
type = "openai"
api_key = "sk-settings-test"
"#,
    )
    .unwrap();
    let conf = node_config(&rig, http)
        .replace(
            "[[tts.providers]]\nname = \"stub\"\ntype = \"openai\"\napi_key = \"sk-settings-test\"\n",
            "",
        )
        .replace("default_provider = \"stub\"\n", "")
        .replace(
            "[settings]\n",
            &format!("[settings]\nimport_file = \"{}\"\n", smoke::toml_path(&seed)),
        );
    // A server with the database reads the moved providers back from it.
    let conf = conf.replace(
        "[cluster]\n",
        &format!(
            "[storage]\ndatabase_url = \"{}\"\n\n[cluster]\n",
            rig.db.url()
        ),
    );
    assert!(!conf.contains("[[tts.providers]]"), "{conf}");
    // and unseals their secrets with the deployment's key, as the admin does.
    let _node = Service::start_with(KIND, BIN, &conf, &loopback(http, "/health"), ENV).await;

    let b = until_beacon(&rig.redis, "imported", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(
        !lists(&b["settings"], "drift").contains(&"tts.providers".to_string()),
        "{b}"
    );
    let providers = get(&loopback(http, API), Some("file-token")).await;
    assert!(
        providers.to_string().contains("\"stub\""),
        "the seed's provider serves: {providers}"
    );
    rig.db.drop_db().await;
}
