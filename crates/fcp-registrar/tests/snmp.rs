//! A node's own SNMP traps (`docs/SNMP.md` §2.2, N3) from a real
//! registrar against a real admin, Postgres and Redis:
//! - the admin delivers the destinations to the node by its settings token
//!   (`/internal/v1/snmp/destinations`, `304` while unchanged, `401` for
//!   another token);
//! - the registrar says it started, once;
//! - its Redis taken away: `fcpDependencyLost` from the node itself, and
//!   `fcpDependencyRestored` when it is back;
//! - its database taken away: `fcpDependencyLost` naming it, and back;
//! - a test trap sent from it at the admin's request (`?node=`);
//! - killed: the admin's watchdog says `fcpServiceDown`, and
//!   `fcpServiceUp` when it is back;
//! - stopped: `fcpNodeStopping`, and nothing from the watchdog;
//! - started again with the admin gone: from its last-known-good
//!   destinations, it says it started and that the settings admin is lost.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::cut::CutLink;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::snmp::{StandInManager, Taken};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-registrar");
const ADMIN_TOKEN: &str = "snmp-node-admin-token";
const NODE_TOKEN: &str = "snmp-node-node-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "reg-snmp-1";

fn admin_config(http: u16, dir: &Path, db: &str, redis: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "snmp-node-admin"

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

fn registrar_config(
    sip: u16,
    http: u16,
    db: &str,
    redis: &str,
    admin: u16,
    cache: &Path,
) -> String {
    format!(
        r#"[service]
node_id = "{NODE}"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"

[registrar]
auth_enabled = true
realm = "snmp.example"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "reg-token"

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

async fn until(
    manager: &StandInManager,
    within: Duration,
    check: impl Fn(&[Taken]) -> bool,
) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if check(&manager.taken()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    check(&manager.taken())
}

/// The registrar's traps named `name`.
fn from_node(taken: &[Taken], name: &str) -> Vec<Taken> {
    taken
        .iter()
        .filter(|t| t.is(name) && t.object("fcpNodeId") == Some(NODE))
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_registrar_sends_its_own_traps() {
    let (Some(redis_url), Some(db)) = (private_redis_url(), TestDatabase::create().await) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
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

    let manager = StandInManager::start(&["noc-node"], Vec::new()).await;
    let http = reqwest::Client::new();
    let made = http
        .post(loopback(admin_http, "/api/v1/system/snmp/destinations"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({ "name": "NOC", "host": "127.0.0.1",
                       "port": manager.addr().port(), "version": "v2c",
                       "community": "noc-node" }))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), 201);
    let made: Value = made.json().await.unwrap();
    let destination_id = made["id"].as_str().unwrap().to_string();

    // Delivered to nodes by their token, with the secret opened; 304 while
    // unchanged; refused to another token.
    let delivered: Value = http
        .get(loopback(
            admin_http,
            "/internal/v1/snmp/destinations?node=x",
        ))
        .bearer_auth(NODE_TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(delivered["destinations"][0]["community"], "noc-node");
    let version = delivered["version"].as_str().unwrap().to_string();
    let again = http
        .get(loopback(
            admin_http,
            &format!("/internal/v1/snmp/destinations?since={version}"),
        ))
        .bearer_auth(NODE_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 304);
    let refused = http
        .get(loopback(admin_http, "/internal/v1/snmp/destinations"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 401);

    // The registrar's Redis through a link the test can cut.
    let (link, redis_through) = CutLink::for_url(&redis_url).await;
    let (db_link, db_through) = CutLink::for_url(db.url()).await;
    let (sip, reg_http) = (free_port(), free_port());
    let cache = dir.path().join("reg.settings.json");
    let conf = registrar_config(
        sip,
        reg_http,
        &db_through,
        &redis_through,
        admin_http,
        &cache,
    );
    let health = loopback(reg_http, "/health");
    let registrar = Service::start("registrar", BIN, &conf, &health).await;

    let mut registrar = Some(registrar);
    macro_rules! ensure {
        ($cond:expr, $($msg:tt)+) => {
            if !$cond {
                let logs = registrar.take().map(|r| r.stop());
                let logs = match logs { Some(f) => f.await, None => String::new() };
                panic!("{}: {:?}\n--- registrar ---\n{logs}", format!($($msg)+),
                    manager.taken().iter().map(|t| (t.trap_oid().map(<[u32]>::to_vec), t.object("fcpNodeId").map(str::to_string))).collect::<Vec<_>>());
            }
        };
    }

    ensure!(
        until(&manager, Duration::from_secs(10), |t| from_node(
            t,
            "fcpNodeStarted"
        )
        .len()
            == 1)
        .await,
        "no fcpNodeStarted"
    );
    let started = from_node(&manager.taken(), "fcpNodeStarted").remove(0);
    assert_eq!(started.object("fcpServiceKind"), Some("registrar"));

    // Redis taken away, then back.
    link.cut();
    ensure!(
        until(&manager, Duration::from_secs(20), |t| !from_node(
            t,
            "fcpDependencyLost"
        )
        .is_empty())
        .await,
        "no fcpDependencyLost"
    );
    let lost = from_node(&manager.taken(), "fcpDependencyLost").remove(0);
    assert_eq!(lost.object("fcpDependencyName"), Some("redis"));
    assert_eq!(
        lost.object("fcpAlarmId"),
        Some(format!("fcpDependencyLost/redis@{NODE}").as_str())
    );
    link.restore().await;
    ensure!(
        until(&manager, Duration::from_secs(20), |t| !from_node(
            t,
            "fcpDependencyRestored"
        )
        .is_empty())
        .await,
        "no fcpDependencyRestored"
    );
    assert_eq!(
        from_node(&manager.taken(), "fcpDependencyLost").len(),
        1,
        "lost said once"
    );

    // Its database taken away, then back: a dependency of its own.
    db_link.cut();
    ensure!(
        until(&manager, Duration::from_secs(20), |t| {
            from_node(t, "fcpDependencyLost")
                .iter()
                .any(|l| l.object("fcpDependencyName") == Some("database"))
        })
        .await,
        "the database not said lost"
    );
    db_link.restore().await;
    ensure!(
        until(&manager, Duration::from_secs(30), |t| {
            from_node(t, "fcpDependencyRestored")
                .iter()
                .any(|l| l.object("fcpDependencyName") == Some("database"))
        })
        .await,
        "the database not said back"
    );

    // A test trap from the registrar, at the admin's request.
    let tested: Value = http
        .post(loopback(
            admin_http,
            &format!("/api/v1/system/snmp/destinations/{destination_id}/test?node={NODE}"),
        ))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tested["sent"], true, "{tested}");
    assert_eq!(tested["node"], NODE, "{tested}");
    let node_hex: String = NODE.bytes().map(|b| format!("{b:02x}")).collect();
    assert!(
        tested["engine_id"].as_str().unwrap().ends_with(&node_hex),
        "{tested}"
    );
    ensure!(
        until(&manager, Duration::from_secs(5), |t| from_node(
            t,
            "fcpTestTrap"
        )
        .len()
            == 1)
        .await,
        "no fcpTestTrap from the registrar"
    );
    // A node that is not there is said so.
    let nobody = http
        .post(loopback(
            admin_http,
            &format!("/api/v1/system/snmp/destinations/{destination_id}/test?node=nobody"),
        ))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), 503);

    // Killed: it says nothing, the admin's watchdog says it is down; back,
    // that it is up.
    let watchdog = |t: &[Taken], name: &str| {
        t.iter()
            .filter(|t| t.is(name) && t.object("fcpPeerNodeId") == Some(NODE))
            .count()
    };
    registrar.take().unwrap().kill().await;
    ensure!(
        until(&manager, Duration::from_secs(40), |t| watchdog(
            t,
            "fcpServiceDown"
        ) == 1)
        .await,
        "no fcpServiceDown from the watchdog"
    );
    let down = manager
        .taken()
        .into_iter()
        .find(|t| t.is("fcpServiceDown"))
        .unwrap();
    assert_eq!(down.object("fcpNodeId"), Some("snmp-node-admin"));
    assert_eq!(down.number("fcpSeverity"), Some(3), "critical");
    registrar = Some(Service::start("registrar", BIN, &conf, &health).await);
    ensure!(
        until(&manager, Duration::from_secs(30), |t| watchdog(
            t,
            "fcpServiceUp"
        ) == 1)
        .await,
        "no fcpServiceUp from the watchdog"
    );

    // Stopped on purpose: it says so itself, and the watchdog says nothing.
    registrar.take().unwrap().stop().await;
    assert!(
        until(&manager, Duration::from_secs(5), |t| from_node(
            t,
            "fcpNodeStopping"
        )
        .len()
            == 1)
        .await,
        "no fcpNodeStopping"
    );
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(
        watchdog(&manager.taken(), "fcpServiceDown"),
        1,
        "a stop said down"
    );

    // The admin gone: the registrar starts on its last-known-good settings
    // and destinations, says it started, and that the admin is lost.
    admin.stop().await;
    registrar = Some(Service::start("registrar", BIN, &conf, &health).await);
    ensure!(
        until(&manager, Duration::from_secs(10), |t| from_node(
            t,
            "fcpNodeStarted"
        )
        .len()
            == 3)
        .await,
        "no third fcpNodeStarted"
    );
    ensure!(
        until(&manager, Duration::from_secs(20), |t| {
            from_node(t, "fcpDependencyLost")
                .iter()
                .any(|l| l.object("fcpDependencyName") == Some("settings admin"))
        })
        .await,
        "the settings admin not said lost"
    );
    registrar.take().unwrap().stop().await;
    db.drop_db().await;
}
