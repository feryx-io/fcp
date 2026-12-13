//! The SBC on settings delivered by the admin
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.8, C6), against a real
//! admin, Postgres and Redis:
//! - at its first start the SBC imports its own file through the admin,
//!   once, and runs on what the store resolves to for it; its trunks move
//!   to the trunks table as platform trunks for the SBC (C9a), and are
//!   drift in its file from then;
//! - a platform trunk saved in the admin for the SBC is routed by within
//!   seconds, one for another kind of node is not;
//! - live keys changed in the admin are used within seconds (admission's
//!   calls a second, STIR/SHAKEN on, the largest message accepted);
//! - a restart key changed is pending on its beacon, not applied;
//! - with the admin down it restarts from its last-known-good file, with
//!   the restart key taken at that start;
//! - a pin from the environment wins over the store;
//! - its `[core.lcr] routes` move to the platform's rows of `lcr_routes`,
//!   and a route added in the admin is routed by within seconds (C9f1).
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-sbc");
const ADMIN_TOKEN: &str = "settings-delivery-admin-token";
const NODE_TOKEN: &str = "settings-delivery-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "sbc-settings-1";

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

fn sbc_config(db: &str, redis: &str, admin: u16, cache: &Path, ws: u16) -> String {
    format!(
        r#"redis_url = "{redis}"

[service]
node_id = "{NODE}"
drain_wait_secs = 0

[core]
external_domain = "settings.example"
ws_bind = "127.0.0.1:{ws}"

[core.admission]
max_cps = 40

[core.security]
max_message_size = 65535

[[core.security.signaling_acl.rules]]
cidr = "127.0.0.9/32"
action = "Deny"
description = "a test source"

[core.header_manipulation]
enabled = true

[[core.header_manipulation.rules]]
name = "strip-server"
direction = "Egress"

[[core.header_manipulation.rules.actions]]
action_type = "Remove"
header_name = "Server"

[core.siprec]
policy = "Selective"

[[core.siprec.servers]]
name = "recorder"
uri = "sip:recorder@127.0.0.1:5998"
enabled = true
priority = 1

[[core.siprec.rules]]
name = "record-me"
callee_pattern = "^sip:record-me@"

[core.lcr]
enabled = true

[[core.lcr.routes]]
prefix = "+44"
trunk_name = "carrier"
cost_per_minute = 0.012

[core.storage]
enabled = true
database_url = "{db}"

[core.nat]
rtp_port_start = 41000
rtp_port_end = 41099

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{cache}"

[[core.trunks]]
name = "carrier"
enabled = true
direction = "Bidirectional"
hosts = ["127.0.0.1:5999"]
inbound_sources = ["127.0.0.2/32"]
"#,
        cache = smoke::toml_path(cache),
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

/// The SBC's beacon as Redis has it.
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
    what: &str,
    check: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let b = beacon(redis, NODE).await;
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

/// An OPTIONS of about `size` bytes over UDP: the status it is answered
/// with, if any.
async fn options_status(sip: u16, size: usize) -> Option<u16> {
    options_status_from("127.0.0.1", sip, size).await
}

/// An OPTIONS from loopback address `from`.
async fn options_status_from(from: &str, sip: u16, size: usize) -> Option<u16> {
    let socket = tokio::net::UdpSocket::bind((from, 0)).await.unwrap();
    let local = socket.local_addr().unwrap();
    let branch = format!("z9hG4bK{}", uuid::Uuid::new_v4().simple());
    let call_id = uuid::Uuid::new_v4().simple().to_string();
    let head = format!(
        "OPTIONS sip:127.0.0.1:{sip} SIP/2.0\r\n\
         Via: SIP/2.0/UDP {local};branch={branch};rport\r\n\
         Max-Forwards: 70\r\n\
         From: <sip:probe@127.0.0.1>;tag=p1\r\n\
         To: <sip:127.0.0.1:{sip}>\r\n\
         Call-ID: {call_id}\r\n\
         CSeq: 1 OPTIONS\r\n"
    );
    let pad = size.saturating_sub(head.len() + 40);
    let request = format!(
        "{head}X-Pad: {}\r\nContent-Length: 0\r\n\r\n",
        "a".repeat(pad)
    );
    socket
        .send_to(request.as_bytes(), ("127.0.0.1", sip))
        .await
        .unwrap();
    let mut buf = vec![0u8; 8192];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        if let Some(code) = text
            .strip_prefix("SIP/2.0 ")
            .and_then(|t| t.get(..3))
            .and_then(|c| c.parse().ok())
        {
            if code >= 200 {
                return Some(code);
            }
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sbc_runs_on_settings_the_admin_delivers() {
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

    let (sip, http, ws) = (free_port(), free_port(), free_port());
    let cache = dir.path().join("sbc.settings.json");
    let conf = sbc_config(db.url(), &redis_url, admin_http, &cache, ws);
    let binds = [
        ("FCP_SBC_BIND", format!("127.0.0.1:{sip}")),
        ("FCP_SBC_HEALTH_BIND", format!("127.0.0.1:{http}")),
    ];
    let envs = |more: &[(&'static str, String)]| -> Vec<(&'static str, String)> {
        binds.iter().cloned().chain(more.iter().cloned()).collect()
    };
    let start = |more: Vec<(&'static str, String)>| {
        let conf = conf.clone();
        let health = loopback(http, "/health");
        async move {
            let envs: Vec<(&str, &str)> = more.iter().map(|(k, v)| (*k, v.as_str())).collect();
            Service::start_with("sbc", BIN, &conf, &health, &envs).await
        }
    };
    let sbc = start(envs(&[])).await;
    let admission = loopback(http, "/admin/admission");
    let stir = loopback(http, "/admin/stir-shaken");

    // The first start imported its file: the node's keys at its own layer,
    // its trunks moved to the table (C9a).
    let node = get(
        &loopback(
            admin_http,
            &format!("/api/v1/system/settings/nodes/{NODE}?service=sbc"),
        ),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(
        node_setting(&node, "core.admission.max_cps")["value"],
        40,
        "{node}"
    );
    assert_eq!(
        node_setting(&node, "core.ws_bind")["value"],
        format!("127.0.0.1:{ws}")
    );
    let b = until_beacon(&redis, "the beacon names its settings", |s| {
        s["source"] == "admin" && s["imported"] == true
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(cache.exists(), "the last-known-good file");
    assert_eq!(get(&admission, None).await["config"]["max_cps"], 40);
    let trunks = get(&loopback(http, "/admin/trunks"), None).await;
    assert!(trunks.to_string().contains("carrier"), "{trunks}");
    let platform = get(
        &loopback(admin_http, "/api/v1/system/trunks"),
        Some(ADMIN_TOKEN),
    )
    .await;
    let moved = platform["data"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == "carrier"))
        .unwrap_or_else(|| panic!("the carrier moved: {platform}"))
        .clone();
    assert_eq!(moved["id"], "platform:carrier", "{moved}");
    assert_eq!(moved["used_by"], json!(["sbc"]), "{moved}");
    assert_eq!(moved["inbound_sources"], json!(["127.0.0.2/32"]), "{moved}");
    let b = until_beacon(&redis, "the file's trunks are drift", |s| {
        lists(s, "drift").iter().any(|k| k == "core.trunks")
    })
    .await;
    assert!(
        lists(&b["settings"], "drift").contains(&"core.trunks".to_string()),
        "{b}"
    );

    // Its header rules moved to the platform's table (C9d), the file's
    // drift, and the SBC runs the table's.
    let rules = get(
        &loopback(admin_http, "/api/v1/system/header-rules"),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(rules["data"][0]["name"], "strip-server", "{rules}");
    assert_eq!(rules["data"][0]["direction"], "Egress", "{rules}");
    until_beacon(&redis, "the file's header rules are drift", |s| {
        lists(s, "drift")
            .iter()
            .any(|k| k == "core.header_manipulation.rules")
    })
    .await;
    let running = loopback(http, "/admin/header-rules");
    assert_eq!(get(&running, None).await["rules"], json!(["strip-server"]));
    // Live: a rule added at the admin is run, read with the trunks.
    let res = reqwest::Client::new()
        .post(loopback(admin_http, "/api/v1/system/header-rules"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({
            "name": "mark-egress", "priority": 5, "direction": "Egress",
            "actions": [{"action_type": "Add", "header_name": "X-Edge", "value": "sbc"}],
        }))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 201, "{}", res.text().await.unwrap_or_default());
    eventually("the added header rule run", async || {
        get(&running, None).await["rules"] == json!(["mark-egress", "strip-server"])
    })
    .await;

    // Its SIPREC servers and rules moved to the platform's table (C9d3),
    // the file's drift, and the SBC records by the table's.
    let servers = get(
        &loopback(admin_http, "/api/v1/system/siprec/servers"),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(servers["data"][0]["name"], "recorder", "{servers}");
    let rules = get(
        &loopback(admin_http, "/api/v1/system/siprec/rules"),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(
        rules["data"][0]["callee_pattern"], "^sip:record-me@",
        "{rules}"
    );
    until_beacon(
        &redis,
        "the file's SIPREC servers and rules are drift",
        |s| {
            let drift = lists(s, "drift");
            ["core.siprec.servers", "core.siprec.rules"]
                .iter()
                .all(|k| drift.iter().any(|d| d == k))
        },
    )
    .await;
    let siprec = loopback(http, "/admin/siprec");
    let names = async |what: &str| -> Vec<String> {
        get(&siprec, None).await[what]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(get(&siprec, None).await["policy"], "Selective");
    assert_eq!(names("servers").await, ["recorder"]);
    assert_eq!(names("rules").await, ["record-me"]);
    // Live: a server added at the admin is recorded to.
    let res = reqwest::Client::new()
        .post(loopback(admin_http, "/api/v1/system/siprec/servers"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"name": "backup", "uri": "sip:backup@127.0.0.1:5997", "priority": 0}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 201, "{}", res.text().await.unwrap_or_default());
    eventually("the added SIPREC server taken", async || {
        names("servers").await == ["backup", "recorder"]
    })
    .await;

    // Its least-cost routes moved to the platform's rows of lcr_routes
    // (C9f1), naming its moved trunk by id; the file's drift, and the SBC
    // routes by the table's.
    let routes = get(
        &loopback(admin_http, "/api/v1/system/lcr-routes"),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(routes["data"][0]["prefix"], "+44", "{routes}");
    assert_eq!(
        routes["data"][0]["trunk_id"], "platform:carrier",
        "{routes}"
    );
    until_beacon(&redis, "the file's least-cost routes are drift", |s| {
        lists(s, "drift").iter().any(|d| d == "core.lcr.routes")
    })
    .await;
    let lcr = loopback(http, "/admin/lcr/routes");
    let prefixes = async || -> Vec<String> {
        let mut p: Vec<String> = get(&lcr, None)
            .await
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["prefix"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        p.sort();
        p
    };
    assert_eq!(prefixes().await, ["+44"]);
    assert_eq!(get(&lcr, None).await[0]["trunk_name"], "carrier");
    // Live: a route added at the admin is routed by.
    let res = reqwest::Client::new()
        .post(loopback(admin_http, "/api/v1/system/lcr-routes"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"prefix": "+1", "trunk_id": "platform:carrier", "cost_per_minute": 0.004}))
        .send()
        .await
        .unwrap();
    let code = res.status().as_u16();
    assert_eq!(code, 201, "{}", res.text().await.unwrap_or_default());
    eventually("the added least-cost route taken", async || {
        prefixes().await == ["+1", "+44"]
    })
    .await;

    // Its address list moved to sip_source_rules as access rules for the
    // SBC (C9d2), saved beside its settings file, the file's drift and
    // still refusing while it stays there.
    let listed = get(
        &loopback(admin_http, "/api/v1/system/sign-in-security/rules"),
        Some(ADMIN_TOKEN),
    )
    .await;
    let access: Vec<&Value> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["service"] == "sbc")
        .collect();
    assert_eq!(access.len(), 1, "{listed}");
    assert_eq!(access[0]["network"], "127.0.0.9/32");
    assert_eq!(access[0]["action"], "deny");
    assert_eq!(access[0]["note"], "a test source");
    until_beacon(&redis, "the file's address list is drift", |s| {
        lists(s, "drift")
            .iter()
            .any(|k| k == "core.security.signaling_acl")
    })
    .await;
    assert!(dir
        .path()
        .join(format!("{NODE}.access-rules.json"))
        .exists());
    assert_eq!(options_status_from("127.0.0.9", sip, 400).await, Some(403));
    assert_eq!(options_status_from("127.0.0.7", sip, 400).await, Some(200));
    let b = beacon(&redis, NODE).await;
    let check = b["checks"]
        .as_array()
        .and_then(|c| c.iter().find(|c| c["name"] == "access_rules"))
        .unwrap_or_else(|| panic!("the access rules' check: {b}"));
    assert_eq!(check["ok"], true, "{b}");
    // Live: the moved rule removed and a deny added at the admin; once the
    // deny refuses, the removal has been read too, and the file's list
    // still refuses (drift, applied until it is removed).
    let res = reqwest::Client::new()
        .delete(loopback(
            admin_http,
            &format!(
                "/api/v1/system/sign-in-security/rules/{}",
                access[0]["id"].as_str().unwrap()
            ),
        ))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 204);
    let res = reqwest::Client::new()
        .post(loopback(
            admin_http,
            "/api/v1/system/sign-in-security/rules",
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"network": "127.0.0.7/32", "action": "deny", "service": "sbc"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 201);
    eventually("the added access rule refusing", async || {
        options_status_from("127.0.0.7", sip, 400).await == Some(403)
    })
    .await;
    assert_eq!(options_status_from("127.0.0.9", sip, 400).await, Some(403));
    assert_eq!(options_status(sip, 400).await, Some(200));

    // Live: a platform trunk for the SBC is routed by, one for the call
    // manager is not (C9a).
    for (name, used_by) in [("second", "sbc"), ("elsewhere", "call-manager")] {
        let res = reqwest::Client::new()
            .post(loopback(admin_http, "/api/v1/system/trunks"))
            .bearer_auth(ADMIN_TOKEN)
            .json(&json!({
                "name": name,
                "hosts": ["127.0.0.1:5998"],
                "used_by": [used_by],
            }))
            .send()
            .await
            .unwrap();
        let code = res.status().as_u16();
        assert_eq!(
            code,
            201,
            "{name}: {}",
            res.text().await.unwrap_or_default()
        );
    }
    eventually("the second trunk routed by", async || {
        get(&loopback(http, "/admin/trunks"), None)
            .await
            .to_string()
            .contains("\"second\"")
    })
    .await;
    let trunks = get(&loopback(http, "/admin/trunks"), None).await;
    assert!(!trunks.to_string().contains("elsewhere"), "{trunks}");

    // Live: admission's calls a second, read per call.
    save(
        admin_http,
        json!([{"layer": "node", "service": "sbc", "target": NODE, "key": "core.admission.max_cps", "value": 7}]),
    )
    .await;
    eventually("max_cps 7", async || {
        get(&admission, None).await["config"]["max_cps"] == 7
    })
    .await;

    // Live: STIR/SHAKEN on, its verifier made.
    assert_eq!(get(&stir, None).await["enabled"], false);
    save(
        admin_http,
        json!([{"layer": "service", "service": "sbc", "key": "core.stir_shaken.enabled", "value": true}]),
    )
    .await;
    eventually("STIR/SHAKEN on", async || {
        get(&stir, None).await["enabled"] == true
    })
    .await;

    // Live: the largest message accepted, read per message.
    assert_ne!(options_status(sip, 3000).await, Some(513));
    save(
        admin_http,
        json!([{"layer": "service", "service": "sbc", "key": "core.security.max_message_size", "value": 2000}]),
    )
    .await;
    eventually("a 3,000-byte message refused", async || {
        options_status(sip, 3000).await == Some(513)
    })
    .await;

    // Live (`docs/LIVE_SETTINGS.md` L4): the SIPREC policy, read per call.
    save(
        admin_http,
        json!([{"layer": "service", "service": "sbc", "key": "core.siprec.policy", "value": "All"}]),
    )
    .await;
    eventually("the SIPREC policy All", async || {
        get(&siprec, None).await["policy"] == "All"
    })
    .await;

    // Live: the trunk quality tracker records while LCR or per-trunk
    // metrics are on, and is shown only then.
    let quality = loopback(http, "/admin/quality");
    assert!(
        get(&quality, None).await.get("carrier").is_some(),
        "the carrier tracked while LCR is on"
    );
    save(
        admin_http,
        json!([
            {"layer": "service", "service": "sbc", "key": "core.lcr.enabled", "value": false},
            {"layer": "service", "service": "sbc", "key": "core.metrics.per_trunk_metrics", "value": false},
            {"layer": "service", "service": "sbc", "key": "core.lcr.quality_window_secs", "value": 600}
        ]),
    )
    .await;
    eventually("the quality tracker off", async || {
        get(&quality, None).await == json!({})
    })
    .await;
    save(
        admin_http,
        json!([{"layer": "service", "service": "sbc", "key": "core.metrics.per_trunk_metrics", "value": true}]),
    )
    .await;
    eventually("the quality tracker on again", async || {
        get(&quality, None).await.get("carrier").is_some()
    })
    .await;

    // A restart key: pending on the beacon, not applied.
    let ws2 = free_port();
    save(
        admin_http,
        json!([{"layer": "node", "service": "sbc", "target": NODE, "key": "core.ws_bind", "value": format!("127.0.0.1:{ws2}")}]),
    )
    .await;
    let b = until_beacon(&redis, "the restart key pending", |s| {
        lists(s, "pending_restart").contains(&"core.ws_bind".to_string())
    })
    .await;
    let version = b["settings"]["version"].as_i64().unwrap();
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", ws2))
            .await
            .is_err(),
        "a restart key is not applied live"
    );
    sbc.stop().await;

    // The admin goes: the SBC restarts on its last-known-good file, with
    // the store's values and the restart key taken at this start.
    admin.stop().await;
    let sbc = start(envs(&[])).await;
    until_beacon(&redis, "on the last-known-good settings", |s| {
        s["source"] == "last_known_good" && s["version"] == version
    })
    .await;
    assert_eq!(get(&admission, None).await["config"]["max_cps"], 7);
    assert_eq!(get(&stir, None).await["enabled"], true);
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", ws2))
            .await
            .is_ok(),
        "the restart key taken at the start"
    );
    sbc.stop().await;

    // A pin from the environment wins over the store.
    let admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_conf,
        &admin_health,
        ENV,
    )
    .await;
    let ws3 = free_port();
    let sbc = start(envs(&[("FCP_SBC_WS_BIND", format!("127.0.0.1:{ws3}"))])).await;
    let b = until_beacon(&redis, "the pin named", |s| {
        s["source"] == "admin" && lists(s, "pins").contains(&"core.ws_bind".to_string())
    })
    .await;
    assert!(lists(&b["settings"], "pending_restart").is_empty(), "{b}");
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", ws3))
            .await
            .is_ok(),
        "the pinned listener"
    );
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", ws2))
            .await
            .is_err(),
        "the store's listener, under the pin"
    );
    sbc.stop().await;
    admin.stop().await;
    db.drop_db().await;
}

/// A check on the SBC's beacon, by name.
async fn beacon_check(redis: &fcp_storage_redis::RedisStorage, name: &str) -> Value {
    let b = beacon(redis, NODE).await;
    b["checks"]
        .as_array()
        .and_then(|c| c.iter().find(|c| c["name"] == name).cloned())
        .unwrap_or(Value::Null)
}

/// `docs/CONFIGURATION_IN_DATABASE.md` C9d2, the lazy store: an SBC whose
/// Postgres cannot be reached at start starts on its last-known-good
/// settings and saved access rules, refusing what they refuse and saying
/// the database is failing; once Postgres answers it converges without a
/// restart. With its list moved and nothing saved, it does not start.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sbc_starts_without_its_database_on_what_it_saved() {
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

    // The SBC reaches Postgres through a link the test can cut.
    let (link, through) = fcp_testkit::cut::CutLink::for_url(db.url()).await;
    let (sip, http, ws) = (free_port(), free_port(), free_port());
    let cache = dir.path().join("sbc.settings.json");
    let saved = dir.path().join(format!("{NODE}.access-rules.json"));
    let conf = sbc_config(&through, &redis_url, admin_http, &cache, ws);
    let binds = [
        ("FCP_SBC_BIND", format!("127.0.0.1:{sip}")),
        ("FCP_SBC_HEALTH_BIND", format!("127.0.0.1:{http}")),
    ];
    let envs: Vec<(&str, &str)> = binds.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let health = loopback(http, "/health");

    // A first start with everything up: the list moved and saved, the
    // settings' last-known-good file written.
    let sbc = Service::start_with("sbc", BIN, &conf, &health, &envs).await;
    until_beacon(&redis, "the file's address list is drift", |s| {
        lists(s, "drift")
            .iter()
            .any(|k| k == "core.security.signaling_acl")
    })
    .await;
    assert!(saved.exists() && cache.exists());
    sbc.stop().await;

    // Postgres and the admin gone: it starts on what it saved.
    admin.stop().await;
    link.cut();
    let sbc = Service::start_with("sbc", BIN, &conf, &health, &envs).await;
    assert_eq!(options_status_from("127.0.0.9", sip, 400).await, Some(403));
    assert_eq!(options_status_from("127.0.0.7", sip, 400).await, Some(200));
    eventually("the database check failing", async || {
        beacon_check(&redis, "database").await["ok"] == false
    })
    .await;
    assert_eq!(beacon_check(&redis, "access_rules").await["ok"], false);
    let ready = reqwest::get(loopback(http, "/ready")).await.unwrap();
    assert_eq!(
        ready.status().as_u16(),
        503,
        "the database check is required"
    );

    // The admin back, a deny added; then Postgres: the SBC converges.
    let admin = start_admin().await;
    let res = reqwest::Client::new()
        .post(loopback(
            admin_http,
            "/api/v1/system/sign-in-security/rules",
        ))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({"network": "127.0.0.7/32", "action": "deny", "service": "sbc"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 201);
    link.restore().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while options_status_from("127.0.0.7", sip, 400).await != Some(403) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the deny added while the database was away"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    eventually("the checks clear", async || {
        beacon_check(&redis, "database").await["ok"] == true
            && beacon_check(&redis, "access_rules").await["ok"] == true
    })
    .await;
    assert_eq!(options_status_from("127.0.0.9", sip, 400).await, Some(403));
    sbc.stop().await;

    // Its list moved, nothing saved, Postgres away: it does not start.
    std::fs::remove_file(&saved).unwrap();
    link.cut();
    let refused = Service::launch_with("sbc", BIN, &conf, &envs);
    let (status, logs) = refused.exited(Duration::from_secs(45)).await;
    assert!(!status.success(), "{logs}");
    assert!(
        logs.contains("moved to sip_source_rules") && logs.contains("no saved copy"),
        "{logs}"
    );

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

    let (sip, http, ws) = (free_port(), free_port(), free_port());
    let cache = dir.path().join("sbc.settings.json");
    let conf = sbc_config(db.url(), &redis_url, admin_http, &cache, ws);
    let (sip_bind, http_bind) = (format!("127.0.0.1:{sip}"), format!("127.0.0.1:{http}"));
    let health = loopback(http, "/health");
    let _sbc = Service::start_with(
        "sbc",
        BIN,
        &conf,
        &health,
        &[
            ("FCP_SBC_BIND", sip_bind.as_str()),
            ("FCP_SBC_HEALTH_BIND", http_bind.as_str()),
        ],
    )
    .await;

    let sweep =
        fcp_testkit::live_settings::change_every_live_key(&fcp_testkit::live_settings::Sweep {
            admin: admin_http,
            admin_token: ADMIN_TOKEN,
            kind: "sbc",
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
