//! The admin on its own settings store (`docs/CONFIGURATION_IN_DATABASE.md`
//! §2.8, §2.10, C8b), against a real Postgres and Redis:
//! - at its first start it imports its file and seed, once, and runs on
//!   what the store resolves to for it, said on its beacon;
//! - a live key changed is used at once (public sign-up), without a
//!   restart;
//! - a lifeline changed waits for a restart on every admin, the old token
//!   still the one that works, and the admin the operator is using is
//!   asked to restart only after the other;
//! - a stored setting that stops the admin starting is undone with
//!   `--reset-setting` while it is down, or stepped round with
//!   `FCP_SETTINGS=bootstrap-only`;
//! - the session signing key is one platform setting: the events server
//!   accepts what the admin signs once both take it.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const ADMIN_TOKEN: &str = "admin-store-admin-token";
const NEW_TOKEN: &str = "admin-store-new-admin-token";
const NODE_TOKEN: &str = "admin-store-node-token";
const EVENTS_TOKEN: &str = "admin-store-events-token";
const SIGNING_KEY: &str = "one-signing-key-for-the-admin-and-events";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];

/// The admin, Postgres and Redis every test here runs against; `None`
/// (skipped) without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.
struct Rig {
    db: TestDatabase,
    redis_url: String,
    redis: fcp_storage_redis::RedisStorage,
    dir: tempfile::TempDir,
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
        Some(Self {
            db,
            redis_url,
            redis,
            dir: smoke::temp_dir(),
        })
    }

    /// An admin's file: its bootstrap, the token and listener it starts
    /// with, and a seed imported with it.
    fn admin_file(&self, node: &str, http: u16) -> PathBuf {
        let seed = self.dir.path().join(format!("{node}.seed.toml"));
        std::fs::write(
            &seed,
            format!(
                r#"prompts_dir = "{dir}/prompts"

[security]
max_failed_attempts = 7
"#,
                dir = smoke::toml_path(self.dir.path()),
            ),
        )
        .unwrap();
        let path = self.dir.path().join(format!("{node}.toml"));
        std::fs::write(
            &path,
            format!(
                r#"[service]
node_id = "{node}"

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
cache_file = "{cache}"
import_file = "{seed}"

[logging]
level = "info"
format = "compact"
"#,
                db = self.db.url(),
                redis = self.redis_url,
                cache = smoke::toml_path(&self.dir.path().join(format!("{node}.settings.json"))),
                seed = smoke::toml_path(&seed),
            ),
        )
        .unwrap();
        path
    }

    async fn admin(&self, node: &str, http: u16, env: &[(&str, &str)]) -> Service {
        let path = self.admin_file(node, http);
        let text = std::fs::read_to_string(&path).unwrap();
        let mut all: Vec<(&str, &str)> = ENV.to_vec();
        all.extend_from_slice(env);
        Service::start_with(node, BIN, &text, &loopback(http, "/api/v1/health"), &all).await
    }
}

async fn get(http: u16, path: &str, token: &str) -> (u16, Value) {
    let res = reqwest::Client::new()
        .get(loopback(http, path))
        .bearer_auth(token)
        .send()
        .await
        .expect("it answers");
    let code = res.status().as_u16();
    (code, res.json().await.unwrap_or(Value::Null))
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

async fn restart(http: u16, node: &str) -> (u16, String) {
    let res = reqwest::Client::new()
        .post(loopback(
            http,
            &format!("/api/v1/system/settings/nodes/{node}/restart"),
        ))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .expect("the admin answers");
    let code = res.status().as_u16();
    (code, res.text().await.unwrap_or_default())
}

/// A node's beacon as Redis has it.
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
    node: &str,
    what: &str,
    check: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let b = beacon(redis, node).await;
        if check(&b["settings"]) {
            return b;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {b}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn eventually(what: &str, check: impl AsyncFn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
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

fn setting<'a>(node: &'a Value, key: &str) -> &'a Value {
    node["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .unwrap_or_else(|| panic!("{key}: {node}"))
}

/// What the admin's record of services says of `id` (`docs/SERVICES.md`).
async fn known(http: u16, id: &str, what: &str, check: impl Fn(&Value) -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    loop {
        let (_, body) = get(http, "/api/v1/system/services", ADMIN_TOKEN).await;
        let s = body["data"]
            .as_array()
            .and_then(|a| a.iter().find(|s| s["id"] == id).cloned())
            .unwrap_or(Value::Null);
        if check(&s) {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {s}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Ask for `node`'s restart until the admin takes the ask (a kind is held
/// as restarting until its node is back).
async fn restart_taken(http: u16, node: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    loop {
        let (code, body) = restart(http, node).await;
        if code == 202 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "restarting {node}: {code} {body}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// What public sign-up answers: 404 or 405 while it is off.
async fn signup(http: u16) -> u16 {
    reqwest::Client::new()
        .post(loopback(http, "/api/v1/auth/signup"))
        .json(&json!({}))
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// Run `fcp-admin --config <file> <args>`: exit code and output.
fn cli(config: &Path, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
    let out = std::process::Command::new(BIN)
        .arg("--config")
        .arg(config)
        .args(args)
        .envs(ENV.iter().copied())
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// Start the admin and expect it to fail by itself within `within`.
async fn fails_to_start(config: &Path, within: Duration) -> String {
    let mut child = tokio::process::Command::new(BIN)
        .arg("--config")
        .arg(config)
        .envs(ENV.iter().copied())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let exited = tokio::time::timeout(within, child.wait()).await;
    if exited.is_err() {
        let _ = child.start_kill();
    }
    let out = child.wait_with_output().await.unwrap();
    let logs = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let status = match exited {
        Ok(status) => status.unwrap(),
        Err(_) => panic!("the admin did not exit by itself:\n{logs}"),
    };
    assert!(!status.success(), "it fails");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_admin_runs_on_its_store_and_waits_for_a_restart_for_its_lifelines() {
    let Some(rig) = Rig::new().await else { return };
    let (one, two) = ("admin-store-1", "admin-store-2");
    let (http1, http2) = (free_port(), free_port());
    let admin1 = rig.admin(one, http1, &[]).await;

    // Its first start imported its file and seed: the listener at its own
    // layer, the token at the platform's, the seed's value in force.
    let (_, stored) = get(
        http1,
        &format!("/api/v1/system/settings/nodes/{one}?service=admin"),
        ADMIN_TOKEN,
    )
    .await;
    assert_eq!(
        setting(&stored, "api.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    assert_eq!(setting(&stored, "api.auth_token")["set"], true, "{stored}");
    assert_eq!(
        setting(&stored, "security.max_failed_attempts")["value"],
        7,
        "{stored}"
    );
    let b = until_beacon(&rig.redis, one, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(rig.dir.path().join(format!("{one}.settings.json")).exists());

    // Live: public sign-up, off then on, without a restart.
    assert!(matches!(signup(http1).await, 404 | 405));
    save(
        http1,
        json!([{"layer": "platform", "key": "api.allow_public_signup", "value": true}]),
    )
    .await;
    eventually("sign-up opened live", async || {
        !matches!(signup(http1).await, 404 | 405)
    })
    .await;

    // A second admin, on the same store.
    let admin2 = rig.admin(two, http2, &[]).await;
    until_beacon(&rig.redis, two, "the second admin on the store", |s| {
        s["source"] == "admin"
    })
    .await;

    // A lifeline: the token, typed back. Pending on both, the old one in
    // force on both.
    save(
        http1,
        json!([{"layer": "platform", "key": "api.auth_token", "value": NEW_TOKEN, "confirm": NEW_TOKEN}]),
    )
    .await;
    for node in [one, two] {
        until_beacon(&rig.redis, node, "the lifeline pending", |s| {
            lists(s, "pending_restart").contains(&"api.auth_token".to_string())
        })
        .await;
    }
    assert_eq!(get(http1, "/api/v1/tenants", ADMIN_TOKEN).await.0, 200);
    assert_eq!(get(http1, "/api/v1/tenants", NEW_TOKEN).await.0, 401);

    // The admin in use goes last: refused while the other waits.
    for node in [one, two] {
        known(http1, node, "the restart known to the admin", |s| {
            lists(&s["settings"], "pending_restart").contains(&"api.auth_token".to_string())
        })
        .await;
    }
    let (code, body) = restart(http1, one).await;
    assert_eq!(code, 409, "{body}");
    assert!(body.contains(two), "{body}");
    restart_taken(http1, two).await;
    let (status, logs) = admin2.exited(Duration::from_secs(30)).await;
    assert!(status.success(), "{logs}");

    // Back (as its supervisor would start it), on the new token.
    let admin2 = rig.admin(two, http2, &[]).await;
    assert_eq!(get(http2, "/api/v1/tenants", NEW_TOKEN).await.0, 200);
    assert_eq!(get(http2, "/api/v1/tenants", ADMIN_TOKEN).await.0, 401);

    // Now the one in use may go.
    restart_taken(http1, one).await;
    let (status, logs) = admin1.exited(Duration::from_secs(30)).await;
    assert!(status.success(), "{logs}");
    admin2.stop().await;
    rig.db.drop_db().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_setting_that_stops_the_admin_is_recovered() {
    let Some(rig) = Rig::new().await else { return };
    let node = "admin-store-recover";
    let http = free_port();
    let admin = rig.admin(node, http, &[]).await;

    // Its listener moved, by its own node row, to an address this host
    // does not have: the admin's checks pass it (auth is on, with a
    // token), it is taken at the restart, and then it cannot start.
    let to = "192.0.2.1:8080";
    save(
        http,
        json!([{"layer": "node", "service": "admin", "target": node, "key": "api.bind_address", "value": to, "confirm": to}]),
    )
    .await;
    admin.stop().await;
    let path = rig.admin_file(node, http);
    let logs = fails_to_start(&path, Duration::from_secs(30)).await;
    assert!(
        logs.contains("192.0.2.1") && logs.contains("--reset-setting"),
        "{logs}"
    );

    // Undone while it is down: the row removed as a change.
    let (code, out) = cli(
        &path,
        &[
            "--reset-setting",
            "api.bind_address",
            "--service",
            "admin",
            "--node",
            node,
        ],
        &[],
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("removed"), "{out}");

    // Started on its file and defaults alone, it is reached again on the
    // file's listener: the row is gone, and the page puts it back as it
    // should be.
    let admin = rig
        .admin(node, http, &[("FCP_SETTINGS", "bootstrap-only")])
        .await;
    until_beacon(&rig.redis, node, "bootstrap-only on the beacon", |s| {
        s["source"] == "bootstrap_only"
    })
    .await;
    let (_, stored) = get(
        http,
        &format!("/api/v1/system/settings/nodes/{node}?service=admin"),
        ADMIN_TOKEN,
    )
    .await;
    assert_ne!(
        setting(&stored, "api.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    let back = format!("127.0.0.1:{http}");
    save(
        http,
        json!([{"layer": "node", "service": "admin", "target": node, "key": "api.bind_address", "value": back, "confirm": back}]),
    )
    .await;
    admin.stop().await;

    // And it starts on its store again.
    let admin = rig.admin(node, http, &[]).await;
    until_beacon(&rig.redis, node, "back on the store", |s| {
        s["source"] == "admin"
    })
    .await;
    admin.stop().await;
    rig.db.drop_db().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_admin_and_events_server_share_one_session_signing_key() {
    let Some(rig) = Rig::new().await else { return };
    let node = "admin-store-signing";
    let http = free_port();
    let admin = rig.admin(node, http, &[]).await;

    // Someone to sign in.
    let client = reqwest::Client::new();
    let made = client
        .post(loopback(http, "/api/v1/users"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"username": "bob", "password": "Str0ng-Passw0rd!"}))
        .send()
        .await
        .unwrap();
    assert!(made.status().is_success(), "{:?}", made.text().await);

    // One sealed platform secret: a lifeline, pending on the admin.
    save(
        http,
        json!([{"layer": "platform", "key": "api.session.signing_key", "value": SIGNING_KEY, "confirm": SIGNING_KEY}]),
    )
    .await;
    until_beacon(&rig.redis, node, "the signing key pending", |s| {
        lists(s, "pending_restart").contains(&"api.session.signing_key".to_string())
    })
    .await;
    // The events server's own name for it is refused at the platform.
    let res = client
        .put(loopback(http, "/api/v1/system/settings"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"changes": [{"layer": "platform", "key": "auth.session_signing_key", "value": SIGNING_KEY}]}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    let body = res.text().await.unwrap_or_default();
    assert_eq!(code, 400, "{body}");
    assert!(body.contains("api.session.signing_key"), "{body}");

    // The events server on the store reads it under its own name.
    let events_http = free_port();
    let events_conf = format!(
        r#"[service]
node_id = "admin-store-events"

[websocket]
bind_address = "127.0.0.1:{events_http}"

[auth]
token = "{EVENTS_TOKEN}"

[event_bus]
bus_type = "in-memory"

[settings]
admin_url = "http://127.0.0.1:{http}"
token = "{NODE_TOKEN}"
cache_file = "{cache}"

[logging]
level = "info"
format = "compact"
"#,
        cache = smoke::toml_path(&rig.dir.path().join("events.settings.json")),
    );
    let events = Service::start(
        "events",
        fcp_testkit::bins::path("fcp-events-server", "fcp-events-server"),
        &events_conf,
        &loopback(events_http, "/health"),
    )
    .await;
    let sign_in = async || -> String {
        let v: Value = reqwest::Client::new()
            .post(loopback(http, "/api/v1/auth/login"))
            .json(&json!({"username": "bob", "password": "Str0ng-Passw0rd!"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        v["token"].as_str().expect("Bob signs in").to_string()
    };
    // Bob is no operator: 403 says the token was read, 401 that it was not.
    let before = sign_in().await;
    assert_eq!(get(events_http, "/stats", &before).await.0, 401);

    // At its restart the admin signs with it, and the events server
    // accepts what it signs.
    admin.stop().await;
    let admin = rig.admin(node, http, &[]).await;
    let after = sign_in().await;
    assert_eq!(get(events_http, "/stats", &after).await.0, 403);
    assert_eq!(get(http, "/api/v1/me/profile", &after).await.0, 200);
    events.stop().await;
    admin.stop().await;
    rig.db.drop_db().await;
}

/// A last-known-good file that says the admin's file was imported, from
/// another database (a restore, a path two stacks share), does not stop
/// the import: it is done before the admin serves, not by a later poll
/// after nodes have fetched — which left them behind (#557's CI failure).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_last_known_good_file_from_another_database_does_not_skip_the_import() {
    let Some(before) = Rig::new().await else {
        return;
    };
    let node = "admin-store-stale-cache";
    let http = free_port();
    let admin = before.admin(node, http, &[]).await;
    admin.stop().await;
    let stale = before.dir.path().join(format!("{node}.settings.json"));
    assert!(stale.exists());

    let Some(rig) = Rig::new().await else { return };
    std::fs::copy(&stale, rig.dir.path().join(format!("{node}.settings.json"))).unwrap();
    before.db.drop_db().await;
    let http = free_port();
    let admin = rig.admin(node, http, &[]).await;
    // At once: the import is in the store by the time it answers.
    let (_, stored) = get(
        http,
        &format!("/api/v1/system/settings/nodes/{node}?service=admin"),
        ADMIN_TOKEN,
    )
    .await;
    assert_eq!(
        setting(&stored, "api.bind_address")["source"]["layer"],
        "node",
        "{stored}"
    );
    assert_eq!(
        setting(&stored, "security.max_failed_attempts")["value"],
        7,
        "{stored}"
    );
    admin.stop().await;
    rig.db.drop_db().await;
}

/// Every live key of the admin changed through itself, and the admin seen
/// to take them all and go on serving (`docs/LIVE_SETTINGS.md` §4).
/// What the admin makes from its settings, made again when they change
/// (`docs/LIVE_SETTINGS.md` L4): the call manager's clients and the link's
/// listeners.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_admin_makes_is_made_again() {
    let Some(rig) = Rig::new().await else { return };
    let node = "admin-made-1";
    let http = free_port();
    let (enroll, link) = (free_port(), free_port());
    let path = rig.admin_file(node, http);
    let mut text = std::fs::read_to_string(&path).unwrap();
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let (cert, key) = (
        rig.dir.path().join("link.crt"),
        rig.dir.path().join("link.key"),
    );
    std::fs::write(&cert, made.cert.pem()).unwrap();
    std::fs::write(&key, made.key_pair.serialize_pem()).unwrap();
    text.push_str(&format!(
        r#"
[link]
enabled = true
enroll_bind = "127.0.0.1:{enroll}"
bind = "127.0.0.1:{link}"
ca_dir = "{ca}"
cert = "{cert}"
key = "{key}"
"#,
        ca = smoke::toml_path(&rig.dir.path().join("link-ca")),
        cert = smoke::toml_path(&cert),
        key = smoke::toml_path(&key),
    ));
    let admin = Service::start_with(node, BIN, &text, &loopback(http, "/api/v1/health"), ENV).await;
    let bound = |port: u16| std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();

    // The call manager's clients: the cluster's healthy call managers (of
    // which there are none), then the one `[call_manager] url` names.
    let preview = async || get(http, "/api/v1/routing/preview?to=2000", ADMIN_TOKEN).await;
    let (code, before) = preview().await;
    assert_eq!(code, 503, "{before}");
    assert!(
        before.to_string().contains("no healthy call manager"),
        "{before}"
    );
    save(
        http,
        json!([{"layer": "platform", "key": "call_manager.url", "value": "http://127.0.0.1:1"}]),
    )
    .await;
    eventually("the call manager named asked", async || {
        !preview()
            .await
            .1
            .to_string()
            .contains("no healthy call manager")
    })
    .await;

    // The link's listeners: started again on a change to `[link]`, on the
    // same addresses, and closed when it is turned off.
    eventually("the link listening", async || bound(enroll) && bound(link)).await;
    save(
        http,
        json!([{"layer": "platform", "key": "link.heartbeat_interval_secs", "value": 7}]),
    )
    .await;
    // Made again, and said so on the beacon's `rebuild` check.
    eventually("the link started again", async || {
        let b = beacon(&rig.redis, node).await;
        b["checks"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["name"] == "rebuild" && c["ok"] == true))
    })
    .await;
    eventually("the link listening again", async || {
        bound(enroll) && bound(link)
    })
    .await;
    save(
        http,
        json!([{"layer": "service", "service": "admin", "key": "link.enabled", "value": false}]),
    )
    .await;
    eventually("the link closed", async || !bound(enroll) && !bound(link)).await;

    admin.stop().await;
    rig.db.drop_db().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_live_key_is_taken() {
    let Some(rig) = Rig::new().await else { return };
    let node = "admin-live-1";
    let http = free_port();
    let _admin = rig.admin(node, http, &[]).await;
    let health = loopback(http, "/api/v1/health");

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: http,
            admin_token: ADMIN_TOKEN,
            kind: "admin",
            node,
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
