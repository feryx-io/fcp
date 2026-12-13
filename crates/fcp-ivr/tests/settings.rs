//! The IVR on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C7), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the API token,
//!   the default flow);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store;
//! - its `[flows] routes` move to numbers' destinations, and a number bound
//!   to a flow in the admin is routed within seconds (C9f2).
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-ivr");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "ivr-settings-1";
const KIND: &str = "ivr";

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

/// The DIDs the node routes, as its API lists them.
async fn routes(http: u16, path: &str, token: &str) -> Vec<(String, String)> {
    get(&loopback(http, path), Some(token)).await["routes"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    (
                        r["did"].as_str().unwrap_or_default().to_string(),
                        r["flow_id"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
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
[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
local_uri = "sip:ivr@127.0.0.1:{sip}"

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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ivr_runs_on_settings_the_admin_delivers() {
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
        node_setting(&stored, "http.api_token")["set"],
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
        json!([{"layer": "service", "service": KIND, "key": "http.api_token", "value": "store-token"}]),
    )
    .await;
    eventually("the new token", async || {
        api_code(http, "store-token").await == 200
    })
    .await;
    assert_eq!(api_code(http, "file-token").await, 401, "the old token");

    // Live: the default flow, routed again.
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "flows.default_flow_id", "value": "store-flow"}]),
    )
    .await;
    eventually("the default flow routed", async || {
        routes(http, "/flows/routes", "store-token")
            .await
            .contains(&("_default".to_string(), "store-flow".to_string()))
    })
    .await;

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
    assert!(
        routes(http, "/flows/routes", "store-token")
            .await
            .contains(&("_default".to_string(), "store-flow".to_string())),
        "the live key kept"
    );
    node.stop().await;

    // A pin from the environment wins over the store.
    let admin = start_admin().await;
    let node = Service::start_with(
        KIND,
        BIN,
        &conf,
        &health,
        &[("FCP_IVR_API_TOKEN", "pinned-token")],
    )
    .await;
    until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"http.api_token".to_string())
    })
    .await;
    assert_eq!(api_code(http, "pinned-token").await, 200);
    assert_eq!(api_code(http, "store-token").await, 401);
    node.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// How long the IVR takes to read numbers' destinations again, and some.
const BACKSTOP: Duration = Duration::from_secs(35);

async fn within(what: &str, wait: Duration, check: impl AsyncFn() -> bool) {
    let deadline = tokio::time::Instant::now() + wait;
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ivrs_routes_move_to_numbers_and_follow_them() {
    use fcp_core::storage::{LineBindingStore, PhoneNumberStore};
    use fcp_flow::FlowStore;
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
    // The tenant's flow the file routes to.
    let seed = fcp_testkit::Seed::new(db.url(), "ivr.test").await;
    let flow: fcp_flow::FlowDefinition = serde_json::from_value(json!({
        "id": "ivr-menu",
        "name": "Menu",
        "version": 1,
        "initial_node": "answer",
        "nodes": {
            "answer": {"id": "answer", "type": "answer", "next": "hangup"},
            "hangup": {"id": "hangup", "type": "hangup", "reason": "normal"}
        },
        "tenant_id": seed.tenant_id.to_string(),
    }))
    .unwrap();
    seed.storage().insert_flow(flow).await.unwrap();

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
        "{}\n[[flows.routes]]\ndid = \"+15185550601\"\nflow_id = \"ivr-menu\"\n",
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

    // Moved: the number made and bound to the flow; the file's route drift.
    let number = seed
        .storage()
        .get_phone_number_by_e164("+15185550601")
        .await
        .unwrap()
        .expect("the number made");
    let binding = seed
        .storage()
        .get_line_binding_by_phone_number(&number.id)
        .await
        .unwrap()
        .expect("bound");
    assert_eq!(binding.binding_type, fcp_core::BindingType::Ivr);
    assert_eq!(binding.flow_id.as_deref(), Some("ivr-menu"));
    until_beacon(&redis, "the file's routes are drift", |s| {
        lists(s, "drift").iter().any(|d| d == "flows.routes")
    })
    .await;
    // Routed from the table: by its E.164 and its digits.
    let routed = async |did: &str| {
        routes(http, "/flows/routes", "file-token")
            .await
            .contains(&(did.to_string(), "ivr-menu".to_string()))
    };
    within(
        "the moved number routed from the table",
        BACKSTOP,
        async || routed("+15185550601").await && routed("15185550601").await,
    )
    .await;

    // A number bound in the admin is routed; its binding gone, it is not.
    let mut added = fcp_core::PhoneNumber::new("+15185550602".into(), seed.tenant_id).unwrap();
    added.state = fcp_core::NumberState::Active;
    seed.storage()
        .put_phone_number(added.clone())
        .await
        .unwrap();
    let mut line =
        fcp_core::LineBinding::new(added.id, None, fcp_core::BindingType::Ivr, seed.tenant_id);
    line.flow_id = Some("ivr-menu".into());
    seed.storage().put_line_binding(line.clone()).await.unwrap();
    within("a number bound in the admin routed", BACKSTOP, async || {
        routed("+15185550602").await
    })
    .await;
    seed.storage().delete_line_binding(&line.id).await.unwrap();
    within("its binding gone, not routed", BACKSTOP, async || {
        !routed("+15185550602").await
    })
    .await;
    assert!(routed("+15185550601").await);

    // Restarted, it moves nothing again and routes the table's.
    node.stop().await;
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    within("routed again after a restart", BACKSTOP, async || {
        routed("15185550601").await
    })
    .await;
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

/// `docs/LIVE_SETTINGS.md` L3: the IVR's speech service made again when
/// `[flows] tts_*` changes. A provider that cannot start keeps the one in
/// use and fails the beacon's `rebuild` check; one that starts clears it;
/// nothing waits for a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ivrs_speech_is_made_again() {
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
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    until_beacon(&redis, "on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;
    let provider = |name: &'static str| {
        save(
            admin_http,
            json!([{"layer": "service", "service": KIND, "key": "flows.tts_provider", "value": name}]),
        )
    };

    // A local worker that is not installed: refused, on the beacon.
    provider("local").await;
    eventually("the refused speech service is on the beacon", async || {
        rebuild_check(&redis).await["ok"] == json!(false)
    })
    .await;
    // The shared server: made, and the check cleared.
    provider("remote").await;
    eventually("a service that starts clears the check", async || {
        rebuild_check(&redis).await["ok"] == json!(true)
    })
    .await;

    let b = beacon(&redis).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}

/// The node's heartbeat record, as its peers read it.
async fn heartbeat(redis: &fcp_storage_redis::RedisStorage) -> Option<Value> {
    let mut conn = redis.connection();
    let raw: Option<String> = redis::cmd("GET")
        .arg(redis.key(&format!("cluster:node:{NODE}")))
        .query_async(&mut conn)
        .await
        .ok()?;
    serde_json::from_str(&raw?).ok()
}

/// Joining the cluster, its region and leaving it are taken without a
/// restart, under the same node id (`docs/LIVE_SETTINGS.md` L5).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ivr_joins_and_leaves_its_cluster_live() {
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
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    until_beacon(&redis, "on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;
    assert!(heartbeat(&redis).await.is_none(), "not in a cluster yet");

    save(
        admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "cluster.enabled", "value": true},
            {"layer": "service", "service": KIND, "key": "cluster.region", "value": "eu-west"},
            {"layer": "service", "service": KIND, "key": "cluster.heartbeat_interval_secs", "value": 1},
        ]),
    )
    .await;
    eventually("the node joins in its region", async || {
        heartbeat(&redis)
            .await
            .is_some_and(|h| h["region"] == "eu-west" && h["node_id"] == NODE)
    })
    .await;

    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "cluster.region", "value": "us-east"}]),
    )
    .await;
    eventually("the next heartbeat names the new region", async || {
        heartbeat(&redis)
            .await
            .is_some_and(|h| h["region"] == "us-east")
    })
    .await;
    eventually("the beacon too", async || {
        beacon(&redis).await["region"] == "us-east"
    })
    .await;

    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "cluster.enabled", "value": false}]),
    )
    .await;
    eventually("the node leaves", async || {
        heartbeat(&redis).await.is_none()
    })
    .await;
    // Still serving, never restarted.
    assert!(bound(http));
    assert_eq!(beacon(&redis).await["state"], "serving");
}

/// The HTTP API moves to a new address without a restart: the new one
/// serves at once, the old one through its grace (`docs/LIVE_SETTINGS.md`
/// L5), and the beacon names the new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ivrs_http_listener_moves() {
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
    let _node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    until_beacon(&redis, "on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;

    let moved = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": KIND, "target": NODE,
                "key": "http.bind_address", "value": format!("127.0.0.1:{moved}")}]),
    )
    .await;
    let healthy = async |port: u16| {
        reqwest::get(loopback(port, "/health"))
            .await
            .is_ok_and(|r| r.status().is_success())
    };
    eventually("the new address serves", async || healthy(moved).await).await;
    assert!(
        healthy(http).await,
        "the old one still serves, through its grace"
    );
    eventually("the beacon names the new address", async || {
        beacon(&redis)
            .await
            .to_string()
            .contains(&format!(":{moved}"))
    })
    .await;
    assert_eq!(beacon(&redis).await["state"], "serving", "never restarted");
}
