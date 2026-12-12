//! The voicemail server on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C7), against a real
//! admin, Postgres and Redis:
//! - at its first start it imports its own file through the admin, once,
//!   and runs on what the store resolves to for it;
//! - live keys changed in the admin are used within seconds (the API token,
//!   the access extension);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store;
//! - its `[voicemail] routes` move to numbers' destinations, and a number
//!   bound to a mailbox's owner in the admin is routed within seconds
//!   (C9f2).
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-voicemail");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "voicemail-settings-1";
const KIND: &str = "voicemail";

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
    let _ = (sip, db);
    format!(
        r#"[service]
node_id = "{NODE}"
[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
local_uri = "sip:voicemail@127.0.0.1:{sip}"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "file-token"

[voicemail]
recordings_dir = "{dir}/recordings"
greetings_dir = "{dir}/greetings"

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
async fn the_voicemail_server_runs_on_settings_the_admin_delivers() {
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

    // Live: the access extension, routed to the access flow.
    save(
        admin_http,
        json!([{"layer": "service", "service": KIND, "key": "voicemail.access_extension", "value": "*97"}]),
    )
    .await;
    eventually("the access extension routed", async || {
        routes(http, "/voicemail/routes", "store-token")
            .await
            .iter()
            .any(|(did, _)| did == "*97")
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
        routes(http, "/voicemail/routes", "store-token")
            .await
            .iter()
            .any(|(did, _)| did == "*97"),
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
        &[("FCP_VOICEMAIL_API_TOKEN", "pinned-token")],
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

/// How long the server takes to read numbers' destinations again, and some.
const BACKSTOP: Duration = Duration::from_secs(35);

async fn within(what: &str, wait: Duration, check: impl AsyncFn() -> bool) {
    let deadline = tokio::time::Instant::now() + wait;
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_voicemail_routes_move_to_numbers_and_follow_them() {
    use fcp_core::storage::{CredentialStore, LineBindingStore, PhoneNumberStore, VoicemailStore};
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
    // A user with a mailbox, which the file routes a number to.
    let seed = fcp_testkit::Seed::new(db.url(), "voicemail.test").await;
    seed.user("vm-owner", "owner-password", "2001").await;
    let owner = seed
        .storage()
        .get_user("vm-owner")
        .await
        .unwrap()
        .expect("seeded");
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        owner.id,
        None,
        "2001".into(),
        "4829".into(),
    );
    seed.storage().put_mailbox(mailbox.clone()).await.unwrap();
    let flow = format!("vm-auto-{}", mailbox.id);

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
        "{}\n[[voicemail.routes]]\ndid = \"+15185550701\"\nmailbox_id = \"{}\"\n",
        node_config(
            sip,
            http,
            dir.path(),
            db.url(),
            &redis_url,
            admin_http,
            &cache
        ),
        mailbox.id
    );
    let node = Service::start(KIND, BIN, &conf, &loopback(http, "/health")).await;
    until_beacon(&redis, "imported", |s| s["imported"] == true).await;

    // Moved: the number made and bound to the mailbox's owner.
    let number = seed
        .storage()
        .get_phone_number_by_e164("+15185550701")
        .await
        .unwrap()
        .expect("the number made");
    let binding = seed
        .storage()
        .get_line_binding_by_phone_number(&number.id)
        .await
        .unwrap()
        .expect("bound");
    assert_eq!(binding.binding_type, fcp_core::BindingType::Voicemail);
    assert_eq!(binding.owner_user_id, Some(owner.id));
    until_beacon(&redis, "the file's routes are drift", |s| {
        lists(s, "drift").iter().any(|d| d == "voicemail.routes")
    })
    .await;
    let routed = async |did: &str| {
        routes(http, "/voicemail/routes", "file-token")
            .await
            .contains(&(did.to_string(), flow.clone()))
    };
    within(
        "the moved number routed to the mailbox",
        BACKSTOP,
        async || routed("+15185550701").await && routed("15185550701").await,
    )
    .await;

    // A number bound in the admin is routed; its binding gone, it is not.
    let mut added = fcp_core::PhoneNumber::new("+15185550702".into(), seed.tenant_id).unwrap();
    added.state = fcp_core::NumberState::Active;
    seed.storage()
        .put_phone_number(added.clone())
        .await
        .unwrap();
    let line = fcp_core::LineBinding::new(
        added.id,
        Some(owner.id),
        fcp_core::BindingType::Voicemail,
        seed.tenant_id,
    );
    seed.storage().put_line_binding(line.clone()).await.unwrap();
    within("a number bound in the admin routed", BACKSTOP, async || {
        routed("+15185550702").await
    })
    .await;
    seed.storage().delete_line_binding(&line.id).await.unwrap();
    within("its binding gone, not routed", BACKSTOP, async || {
        !routed("+15185550702").await
    })
    .await;
    assert!(routed("+15185550701").await);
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

/// `docs/LIVE_SETTINGS.md` L3: the voicemail service's limits taken
/// without a restart. A message's length is capped by
/// `voicemail.max_message_duration` as it is when the message starts:
/// lowered in the admin, the next caller who keeps talking is cut off at
/// the new limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_voicemail_limits_are_taken_live() {
    use fcp_core::storage::{CredentialStore, LineBindingStore, PhoneNumberStore, VoicemailStore};
    const REALM: &str = "vm.local";
    const NUMBER: &str = "+15125550402";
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

    // A mailbox on a number, there before the server starts.
    let seed = fcp_testkit::Seed::new(db.url(), REALM).await;
    seed.user("alice", "Alice-pw-2026!", "2001").await;
    let storage = seed.storage();
    let alice = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new(NUMBER.into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(alice.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        alice.id,
        binding.id,
        "2001".into(),
        "1234".into(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();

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

    // The limit lowered to two seconds, with the API token in the same
    // change so its arrival is seen.
    save(
        admin_http,
        json!([
            {"layer": "service", "service": KIND, "key": "voicemail.max_message_duration", "value": 2},
            {"layer": "service", "service": KIND, "key": "http.api_token", "value": "store-token"},
        ]),
    )
    .await;
    eventually("the change is applied", async || {
        api_code(http, "store-token").await == 200
    })
    .await;

    // A caller who keeps talking for six seconds: the message is two.
    let caller = fcp_testkit::Phone::new(
        "caller",
        "x",
        REALM,
        std::net::SocketAddr::from(([127, 0, 0, 1], sip)),
    )
    .await
    .expect("caller binds");
    let call = caller
        .call(&format!("sip:{NUMBER}@127.0.0.1:{sip}"))
        .await
        .expect("INVITE sent");
    call.answered(Duration::from_secs(10))
        .await
        .expect("the mailbox answers");
    tokio::time::sleep(Duration::from_millis(800)).await;
    call.media().play_tone(440.0, 6000);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let message = loop {
        if let Some(m) = storage
            .list_messages(&mailbox_id)
            .await
            .unwrap()
            .into_iter()
            .next()
        {
            break m;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no message was kept"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let _ = call.hangup().await;
    assert!(
        message.duration <= 3,
        "the new limit ended the message: {}s",
        message.duration
    );

    let b = beacon(&redis).await;
    assert!(
        lists(&b["settings"], "pending_restart").is_empty(),
        "nothing waits for a restart: {b}"
    );
}
