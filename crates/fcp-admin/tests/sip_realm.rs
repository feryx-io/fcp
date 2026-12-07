//! The admin computes digest hashes in the deployment's SIP realm
//! (`[sip] realm`, else the call managers' from the settings store): a
//! call manager's first start imports its `[registrar] realm`, the admin
//! follows it, and users it makes register at that call manager; when
//! the realm changes at System › Configuration, both follow without a
//! restart, the hashes whose passwords are kept are made again in it and
//! still register, and one made from a password that is not kept cannot
//! be and is refused. Against the admin and call manager binaries;
//! skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL` (the
//! beacon tells the call manager of a change; without a Redis it would
//! wait for its minute's poll).

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Phone, Seed, Service, TestDatabase};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const TOKEN: &str = "sip-realm-static-token-0123456789abcdef";
/// The tenant's SIP domain, which names it to the registrar.
const DOMAIN: &str = "acme.example";
/// The admin's `[settings] node_token`, the call manager's `token`.
const NODE_TOKEN: &str = "sip-realm-node-token-0123456789abcdef";

fn call_manager_config(
    db: &TestDatabase,
    redis: &str,
    dir: &Path,
    sip: u16,
    http: u16,
    admin: u16,
) -> String {
    format!(
        r#"
[service]
node_id = "realm-node"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
# Waiting for a realm change is refused REGISTERs from one address; not
# this test's business to block it.
max_auth_failures_per_source = 0

[registrar]
auth_enabled = true
realm = "{DOMAIN}"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"

[media]
prompts_dir = "{dir}/node-prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[logging]
level = "info"
format = "compact"

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{dir}/node-settings.json"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir),
    )
}

fn admin_config(db: &TestDatabase, redis: &str, dir: &Path, http: u16) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "realm-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[storage]
database_url = "{db}"

[cluster]
redis_url = "{redis}"

[logging]
level = "info"
format = "compact"

[settings]
node_token = "{NODE_TOKEN}"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir),
    )
}

/// The admin's realm, once it is `want` (the admin looks every five
/// seconds), else what it is after twenty.
async fn realm_becomes(http: u16, want: &str) -> Value {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let (_, status) = api(http, reqwest::Method::GET, "/api/v1/status", None).await;
        if status["sip_realm"] == want || tokio::time::Instant::now() > deadline {
            return status["sip_realm"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// What REGISTER answers, once it is `want`, else after ten tries a
/// second apart (the call manager applies a realm change a moment after
/// it is saved). Slowly: each refused attempt counts toward the node's
/// per-source authentication block (20 a minute by default).
async fn registers_as(username: &str, password: &str, sip: u16, want: u16) -> u16 {
    let mut code = 0;
    for _ in 0..10 {
        code = registers(username, password, sip).await;
        if code == want {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    code
}

async fn api(http: u16, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, loopback(http, path))
        .bearer_auth(TOKEN);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("the admin answers");
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn registers(username: &str, password: &str, sip: u16) -> u16 {
    let phone = Phone::new(
        username,
        password,
        DOMAIN,
        SocketAddr::from(([127, 0, 0, 1], sip)),
    )
    .await
    .expect("the phone binds");
    phone.register().await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_admin_hashes_in_the_registrars_realm_and_follows_it_when_it_changes() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    Seed::new(db.url(), DOMAIN).await;
    let (sip, node_http, admin_http) = (free_port(), free_port(), free_port());
    // The admin first: the call manager takes its settings from it, and
    // imports its file into the store at its first start.
    let admin_toml = admin_config(&db, &redis, dir.path(), admin_http);
    let admin = Service::start(
        "admin",
        BIN,
        &admin_toml,
        &loopback(admin_http, "/api/v1/health"),
    )
    .await;
    let node_config = call_manager_config(&db, &redis, dir.path(), sip, node_http, admin_http);
    let node = Service::start(
        "call-manager",
        fcp_testkit::bins::path("fcp-call-manager", "fcp-call-manager"),
        &node_config,
        &loopback(node_http, "/health"),
    )
    .await;

    // No [sip] realm: the call managers' is the admin's, followed once
    // the call manager has imported it.
    assert_eq!(realm_becomes(admin_http, DOMAIN).await, DOMAIN);

    // A user whose SIP password is kept, and one whose hash is made from
    // the login password, which is not.
    for body in [
        json!({"username": "kept", "password": "Kept-Passw0rd!", "sip_provisioning_password": "Kept-Sip-Secret-1"}),
        json!({"username": "lost", "password": "Lost-Passw0rd!"}),
    ] {
        let (code, made) = api(
            admin_http,
            reqwest::Method::POST,
            "/api/v1/users",
            Some(body),
        )
        .await;
        assert_eq!(code, 201, "{made}");
    }
    assert_eq!(
        registers("kept", "Kept-Sip-Secret-1", sip).await,
        200,
        "in the call managers' realm"
    );
    assert_eq!(registers("lost", "Lost-Passw0rd!", sip).await, 200);

    // The realm changes at System › Configuration (the platform's
    // `registrar.realm`); the call manager and the admin follow it
    // without a restart.
    let (code, saved) = api(
        admin_http,
        reqwest::Method::PUT,
        "/api/v1/system/settings",
        Some(json!({"changes": [
            {"layer": "platform", "key": "registrar.realm", "value": "beta.example"}
        ]})),
    )
    .await;
    assert_eq!(code, 200, "{saved}");
    assert_eq!(
        realm_becomes(admin_http, "beta.example").await,
        "beta.example"
    );

    // The kept password's hash was made again in the new realm; the other
    // could not be.
    assert_eq!(
        registers_as("kept", "Kept-Sip-Secret-1", sip, 200).await,
        200,
        "re-hashed"
    );
    assert_eq!(
        registers_as("lost", "Lost-Passw0rd!", sip, 401).await,
        401,
        "no password to re-hash"
    );

    admin.stop().await;
    node.stop().await;
    db.drop_db().await;
}
