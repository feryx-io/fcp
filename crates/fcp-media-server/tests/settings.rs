//! The media server on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C7), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - nothing in it is live: forge-api's server is built once, so its
//!   tokens wait for a restart;
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store.
//! - a node with no token is refused by `--check-config`.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-media");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "media-settings-1";
const KIND: &str = "media";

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
        .get(loopback(http, "/v1/metrics"))
        .bearer_auth(token)
        .send()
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
    let _ = (sip, db);
    format!(
        r#"[service]
node_id = "{NODE}"
shutdown_timeout_secs = 5

[storage]
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"

[recording]
base_dir = "{dir}/recordings"
root_jail = "{dir}"
prompts_dir = "{dir}/prompts"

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
        dir = smoke::toml_path(dir),
        cache = smoke::toml_path(cache),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_media_server_runs_on_settings_the_admin_delivers() {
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

    let (sip, http) = (0, free_port());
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
    let bind = node_setting(&stored, "http.bind_address");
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

    // Nothing in the media server is live: its tokens are a restart key,
    // pending on the beacon, and the old one still answers.
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "auth.tokens", "value": ["store-token"]}]),
    )
    .await;
    let b = until_beacon(&redis, "the tokens pending", |s| {
        lists(s, "pending_restart").contains(&"auth.tokens".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    assert_eq!(api_code(http, "file-token").await, 200);
    assert_eq!(api_code(http, "store-token").await, 401);
    node.stop().await;

    // The admin goes: the node restarts on its last-known-good file, with
    // the tokens taken at that start.
    admin.stop().await;
    let node = Service::start(KIND, BIN, &conf, &health).await;
    until_beacon(&redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(api_code(http, "store-token").await, 200);
    assert_eq!(api_code(http, "file-token").await, 401);
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = start_admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &health,
        &[("FCP_MEDIA_AUTH_TOKENS", "pinned-token")],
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

/// A node with auth on and no token is refused before it starts, by
/// `--check-config` as at a start (#367).
#[test]
fn a_node_without_a_token_is_refused() {
    let dir = smoke::temp_dir();
    let path = dir.path().join("no-token.toml");
    std::fs::write(
        &path,
        format!(
            r#"[service]
node_id = "media-no-token"

[http]
bind_address = "127.0.0.1:{http}"

[recording]
base_dir = "{dir}/recordings"
root_jail = "{dir}"
prompts_dir = "{dir}/prompts"
"#,
            http = free_port(),
            dir = smoke::toml_path(dir.path()),
        ),
    )
    .unwrap();
    let refused = std::process::Command::new(BIN)
        .arg("--check-config")
        .arg("--config")
        .arg(&path)
        .env_remove("FCP_MEDIA_AUTH_TOKENS")
        .output()
        .unwrap();
    assert!(!refused.status.success(), "a file with no token is refused");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("no auth.tokens"), "{stderr}");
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
    let (sip, http) = (0, free_port());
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
