//! The registrar on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C3a), against a real
//! admin, Postgres and Redis:
//! - at its first start the registrar imports its own file through the
//!   admin, once, and runs on what the store resolves to for it;
//! - a live key changed in the admin is used within seconds (the operator
//!   token, the SIP realm a challenge names);
//! - a restart key changed is pending on its beacon, not applied, and taken
//!   at the next start;
//! - what its file still sets after the import is drift on its beacon;
//! - with the admin down it restarts from its last-known-good file, says so,
//!   and fetches when the admin is back;
//! - a pin from the environment wins over the store;
//! - a fresh node with neither the admin nor a cache refuses to start, and
//!   `FCP_SETTINGS=bootstrap-only` starts it on its file alone.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-registrar");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "reg-settings-1";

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

#[allow(clippy::too_many_arguments)]
fn registrar_config(
    node: &str,
    sip: u16,
    http: u16,
    db: &str,
    redis: &str,
    admin: u16,
    cache: &Path,
) -> String {
    format!(
        r#"[service]
node_id = "{node}"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"

[registrar]
auth_enabled = true
realm = "file.example"
digest_uri_check = false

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

/// The registrar's beacon as Redis has it.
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

async fn until_realm(sip: u16, realm: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let got = challenge_realm(sip).await;
        if got.as_deref() == Some(realm) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the challenge named {got:?}, not {realm}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn node_setting<'a>(node: &'a Value, key: &str) -> &'a Value {
    node["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .unwrap_or_else(|| panic!("{key}: {node}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_registrar_runs_on_settings_the_admin_delivers() {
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
    let cache = dir.path().join("reg.settings.json");
    let conf = registrar_config(NODE, sip, http, db.url(), &redis_url, admin_http, &cache);
    let health = loopback(http, "/health");
    let registrar = Service::start("registrar", BIN, &conf, &health).await;

    // The first start imported its file: its node keys at its own layer,
    // the realm at the platform's, the token at the kind's.
    let node = admin_get(
        admin_http,
        &format!("/api/v1/system/settings/nodes/{NODE}?service=registrar"),
    )
    .await;
    let udp = node_setting(&node, "sip.udp_bind");
    assert_eq!(udp["value"], format!("127.0.0.1:{sip}"), "{node}");
    assert_eq!(udp["source"]["layer"], "node", "{node}");
    assert_eq!(
        node_setting(&node, "registrar.realm")["value"],
        "file.example"
    );
    assert_eq!(
        node_setting(&node, "registrar.realm")["source"]["layer"],
        "platform"
    );
    assert_eq!(node_setting(&node, "http.api_token")["set"], true);
    assert_eq!(
        node_setting(&node, "http.api_token")["source"]["layer"],
        "service"
    );

    // Its beacon says what it runs on: the admin's settings, the file
    // imported, the store's keys the file still sets as drift, the file
    // kept as a cache.
    let b = until_beacon(&redis, NODE, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    let drift = lists(&b["settings"], "drift");
    for key in [
        "registrar.realm",
        "registrar.digest_uri_check",
        "http.api_token",
        "sip.udp_bind",
    ] {
        assert!(drift.contains(&key.to_string()), "{key} not drift: {b}");
    }
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(cache.exists(), "the last-known-good file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the cache holds secrets");
    }
    assert_eq!(status_code(http, "file-token").await, 200);
    assert_eq!(challenge_realm(sip).await.as_deref(), Some("file.example"));

    // A live key: the operator token, a secret, used within seconds.
    save(
        admin_http,
        json!([{"layer": "service", "service": "registrar", "key": "http.api_token", "value": "store-token"}]),
    )
    .await;
    until_status(http, "store-token", 200, "the new token").await;
    assert_eq!(status_code(http, "file-token").await, 401, "the old token");

    // Another: the realm, which the registrar holds, so it is made again.
    save(
        admin_http,
        json!([{"layer": "platform", "key": "registrar.realm", "value": "store.example"}]),
    )
    .await;
    until_realm(sip, "store.example").await;

    // A restart key: pending on the beacon, not applied.
    let tcp = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": "registrar", "target": NODE, "key": "sip.tcp_bind", "value": format!("127.0.0.1:{tcp}")}]),
    )
    .await;
    let b = until_beacon(&redis, NODE, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"sip.tcp_bind".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    assert!(version > 0, "{b}");
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", tcp))
            .await
            .is_err(),
        "a restart key is not applied live"
    );
    registrar.stop().await;

    // The admin goes: the registrar restarts on its last-known-good file,
    // with the store's token and the restart key taken at this start.
    admin.stop().await;
    let registrar = Service::start("registrar", BIN, &conf, &health).await;
    until_beacon(&redis, NODE, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(status_code(http, "store-token").await, 200);
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", tcp))
            .await
            .is_ok(),
        "the restart key taken at the start"
    );
    // The admin back: fetched again.
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;
    let b = until_beacon(&redis, NODE, "back on the admin's settings", |s| {
        s["source"] == "admin"
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    registrar.stop().await;

    // A pin from the environment wins over the store.
    let registrar = Service::start_with(
        "registrar",
        BIN,
        &conf,
        &health,
        &[("FCP_REGISTRAR_API_TOKEN", "pinned-token")],
    )
    .await;
    until_status(http, "pinned-token", 200, "the pinned token").await;
    assert_eq!(status_code(http, "store-token").await, 401);
    let b = until_beacon(&redis, NODE, "the pin named", |s| {
        lists(s, "pins").contains(&"http.api_token".to_string())
    })
    .await;
    assert!(!lists(&b["settings"], "drift").is_empty(), "{b}");
    save(
        admin_http,
        json!([{"layer": "service", "service": "registrar", "key": "http.api_token", "value": "store-token-2"}]),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(
        status_code(http, "pinned-token").await,
        200,
        "the pin still wins"
    );
    assert_eq!(status_code(http, "store-token-2").await, 401);
    registrar.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// Run the registrar until it exits or `within` passes: its exit code
/// (`None` if it was still running) and its output.
async fn run_briefly(
    config: &str,
    envs: &[(&str, &str)],
    args: &[&str],
    within: Duration,
) -> (Option<i32>, String) {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), config).unwrap();
    let mut child = tokio::process::Command::new(BIN)
        .arg("--config")
        .arg(file.path())
        .args(args)
        .envs(envs.iter().copied())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let code = match tokio::time::timeout(within, child.wait()).await {
        Ok(status) => status.unwrap().code(),
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            None
        }
    };
    let out = child.wait_with_output().await.unwrap();
    (
        code,
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_node_without_the_admin_refuses_and_bootstrap_only_starts() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis_url) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    let (sip, http, dead) = (free_port(), free_port(), free_port());
    let cache = dir.path().join("fresh.settings.json");
    let conf = registrar_config("reg-fresh", sip, http, db.url(), &redis_url, dead, &cache);

    // Neither the admin nor a cache: refused, naming both.
    let (code, out) = run_briefly(&conf, &[], &[], Duration::from_secs(20)).await;
    assert!(
        code.is_some_and(|c| c != 0),
        "it should refuse to start: {out}"
    );
    assert!(out.contains("could not be reached"), "{out}");
    assert!(out.contains("last-known-good"), "{out}");

    // Bootstrap-only: its file and the defaults.
    let registrar = Service::start_with(
        "registrar",
        BIN,
        &conf,
        &loopback(http, "/health"),
        &[("FCP_SETTINGS", "bootstrap-only")],
    )
    .await;
    assert_eq!(status_code(http, "file-token").await, 200);
    assert_eq!(challenge_realm(sip).await.as_deref(), Some("file.example"));
    registrar.stop().await;

    // `--check-config` names the bootstrap, the pins and the store's keys
    // in the file.
    let (code, out) = run_briefly(
        &conf,
        &[("FCP_REGISTRAR_API_TOKEN", "pinned")],
        &["--check-config"],
        Duration::from_secs(20),
    )
    .await;
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("# bootstrap: "), "{out}");
    assert!(out.contains("settings.admin_url"), "{out}");
    assert!(out.contains("# pins: http.api_token"), "{out}");
    assert!(out.contains("registrar.realm"), "{out}");
    db.drop_db().await;
}
