//! The SNMP agent (`docs/SNMP.md` §2.7, N5) in real binaries, walked by
//! net-snmp:
//! - the admin's agent over v2c: `system`, the cluster's `fcpNodeTable`
//!   with the registrar's row and the admin's, and `fcpCounters`;
//! - the registrar's agent over SNMPv3 (SHA-256, AES): its own row,
//!   `sysObjectID` `fcpAgentRegistrar`;
//! - the admin's `fcpAlarmTable` with the alarm the registrar's threads
//!   raised (a threshold of one), kept by the events server with no
//!   destination to send it to;
//! - the registrar's agent moved to another port by a node setting, live,
//!   then turned off.
//!
//! Skipped without `FCP_TEST_DATABASE_URL`, `FCP_TEST_REDIS_URL` and
//! net-snmp (required under `FCP_SNMP_TESTS=required`).

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::snmp::NetSnmp;
use fcp_testkit::{Service, TestDatabase};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-registrar");
const ADMIN_TOKEN: &str = "agent-admin-token";
const NODE_TOKEN: &str = "agent-node-token";
const EVENTS_TOKEN: &str = "agent-events-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "reg-agent-1";
const ADMIN_NODE: &str = "agent-admin";
const COMMUNITY: &str = "agent-ro";

/// `fcpNodeTable`, numerically.
fn node_table() -> String {
    format!(".1.3.6.1.4.1.{}.1.1.2", fcp_snmp::PEN)
}

fn events_config(http: u16, db: &str, redis: &str) -> String {
    format!(
        r#"[service]
node_id = "agent-events"

[auth]
token = "{EVENTS_TOKEN}"

[websocket]
bind_address = "127.0.0.1:{http}"

[event_bus]
bus_type = "redis"
redis_url = "{redis}"

[webhook]
enabled = true
database_url = "{db}"

[snmp]
refresh_secs = 1

[logging]
level = "info"
format = "compact"
"#
    )
}

fn admin_config(http: u16, agent: u16, events: u16, dir: &Path, db: &str, redis: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "{ADMIN_NODE}"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{ADMIN_TOKEN}"

[storage]
database_url = "{db}"

[cluster]
redis_url = "{redis}"

[events]
server_url = "http://127.0.0.1:{events}/ingest"
auth_token = "{EVENTS_TOKEN}"

[settings]
node_token = "{NODE_TOKEN}"

[alarms.process]
cpu_percent = 0
memory_percent = 0
fds_percent = 0
queue_depth = 0
threads = 1
for_secs = 0

[snmp_agent]
enabled = true
bind = "127.0.0.1:{agent}"
community = "{COMMUNITY}"
contact = "noc@example.com"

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
    agent: u16,
    db: &str,
    redis: &str,
    admin: u16,
    dir: &Path,
) -> String {
    format!(
        r#"[service]
node_id = "{NODE}"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"

[registrar]
auth_enabled = true
realm = "agent.example"

[storage]
database_url = "{db}"
redis_url = "{redis}"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "reg-token"

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{dir}/settings.json"

[snmp_agent]
enabled = true
bind = "127.0.0.1:{agent}"
user = "noc"
auth_protocol = "SHA-256"
auth_password = "noc-auth-pass"
priv_protocol = "AES"
priv_password = "noc-priv-pass"
location = "rack 7"

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
    )
}

fn v2c(port: u16) -> Vec<String> {
    ["-v2c", "-c", COMMUNITY, "-On", "-t", "1", "-r", "1"]
        .iter()
        .map(|s| s.to_string())
        .chain([format!("udp:127.0.0.1:{port}")])
        .collect()
}

fn v3(port: u16) -> Vec<String> {
    [
        "-v3",
        "-l",
        "authPriv",
        "-u",
        "noc",
        "-a",
        "SHA-256",
        "-A",
        "noc-auth-pass",
        "-x",
        "AES",
        "-X",
        "noc-priv-pass",
        "-On",
        "-t",
        "1",
        "-r",
        "1",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([format!("udp:127.0.0.1:{port}")])
    .collect()
}

/// Run `tool` with `args` and `oid` until `check` holds, or `within`.
async fn until(
    net: &NetSnmp,
    tool: &str,
    args: &[String],
    oid: &str,
    within: Duration,
    check: impl Fn(bool, &str) -> bool,
) -> (bool, String) {
    let deadline = Instant::now() + within;
    loop {
        let mut all: Vec<&str> = args.iter().map(String::as_str).collect();
        all.push(oid);
        let (ok, out) = net.run(tool, &all).await;
        if check(ok, &out) || Instant::now() > deadline {
            return (check(ok, &out), out);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[tokio::test]
async fn the_admin_and_a_registrar_answer_snmp_walks() {
    let Some(net) = NetSnmp::find() else {
        assert!(
            std::env::var("FCP_SNMP_TESTS").as_deref() != Ok("required"),
            "net-snmp is required"
        );
        eprintln!("skipped: no net-snmp");
        return;
    };
    let (Some(redis_url), Some(db)) = (private_redis_url(), TestDatabase::create().await) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let dir = smoke::temp_dir();

    let events_http = free_port();
    let _events = Service::start_with(
        "events-server",
        fcp_testkit::bins::path("fcp-events-server", "fcp-events-server"),
        &events_config(events_http, db.url(), &redis_url),
        &loopback(events_http, "/health"),
        ENV,
    )
    .await;
    let admin_http = free_port();
    let admin_agent = free_port();
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_config(
            admin_http,
            admin_agent,
            events_http,
            dir.path(),
            db.url(),
            &redis_url,
        ),
        &loopback(admin_http, "/api/v1/health"),
        ENV,
    )
    .await;
    let reg_agent = free_port();
    let reg_http = free_port();
    let _registrar = Service::start(
        "registrar",
        BIN,
        &registrar_config(
            free_port(),
            reg_http,
            reg_agent,
            db.url(),
            &redis_url,
            admin_http,
            dir.path(),
        ),
        &loopback(reg_http, "/health"),
    )
    .await;

    // The admin's agent: the cluster, both rows, once the registry has seen
    // the registrar's beacon.
    let (ok, out) = until(
        &net,
        "snmpbulkwalk",
        &v2c(admin_agent),
        &node_table(),
        Duration::from_secs(60),
        |ok, out| ok && out.contains("\"registrar\"") && out.contains("\"admin\""),
    )
    .await;
    assert!(ok, "the admin's fcpNodeTable:\n{out}");
    let (ok, out) = until(
        &net,
        "snmpwalk",
        &v2c(admin_agent),
        ".1.3.6.1.2.1.1",
        Duration::from_secs(5),
        |ok, _| ok,
    )
    .await;
    assert!(ok && out.contains("noc@example.com"), "system:\n{out}");
    assert!(out.contains(&format!("STRING: \"{ADMIN_NODE}\"")), "{out}");
    let counters = format!(".1.3.6.1.4.1.{}.1.1.4", fcp_snmp::PEN);
    let (ok, out) = until(
        &net,
        "snmpwalk",
        &v2c(admin_agent),
        &counters,
        Duration::from_secs(5),
        |ok, _| ok,
    )
    .await;
    assert!(
        ok && (out.contains("Gauge32") || out.contains("Counter32")),
        "fcpCounters:\n{out}"
    );

    // The registrar's threads over the threshold: an alarm in the table,
    // with no destination to send it to.
    let alarms = format!(".1.3.6.1.4.1.{}.1.1.3", fcp_snmp::PEN);
    let (ok, out) = until(
        &net,
        "snmpbulkwalk",
        &v2c(admin_agent),
        &alarms,
        Duration::from_secs(60),
        |ok, out| ok && out.contains(&format!("\"{NODE}\"")) && out.contains("threads"),
    )
    .await;
    assert!(ok, "the admin's fcpAlarmTable:\n{out}");

    // A wrong community is not answered.
    let mut wrong = v2c(admin_agent);
    wrong[2] = "nope".into();
    let (ok, _) = until(
        &net,
        "snmpget",
        &wrong,
        ".1.3.6.1.2.1.1.5.0",
        Duration::ZERO,
        |ok, _| ok,
    )
    .await;
    assert!(!ok, "a wrong community was answered");

    // The registrar's own agent, over v3.
    let (ok, out) = until(
        &net,
        "snmpbulkwalk",
        &v3(reg_agent),
        &node_table(),
        Duration::from_secs(30),
        |ok, out| ok && out.contains("\"registrar\""),
    )
    .await;
    assert!(ok, "the registrar's fcpNodeTable:\n{out}");
    assert!(
        !out.contains("\"admin\""),
        "a node serves its own row only:\n{out}"
    );
    let (ok, out) = until(
        &net,
        "snmpget",
        &v3(reg_agent),
        ".1.3.6.1.2.1.1.2.0",
        Duration::from_secs(5),
        |ok, _| ok,
    )
    .await;
    let registrar_oid = fcp_snmp::tables::agent_oid("registrar")
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".");
    assert!(ok && out.contains(&registrar_oid), "sysObjectID:\n{out}");

    // Moved live by a node setting.
    let moved = free_port();
    let http = reqwest::Client::new();
    let saved = http
        .put(loopback(admin_http, "/api/v1/system/settings"))
        .bearer_auth(ADMIN_TOKEN)
        .json(
            &json!({ "changes": [{ "layer": "node", "service": "registrar", "target": NODE,
                       "key": "snmp_agent.bind", "value": format!("127.0.0.1:{moved}") }] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(
        saved.status(),
        200,
        "{}",
        saved.text().await.unwrap_or_default()
    );
    let (ok, out) = until(
        &net,
        "snmpget",
        &v3(moved),
        ".1.3.6.1.2.1.1.6.0",
        Duration::from_secs(30),
        |ok, out| ok && out.contains("rack 7"),
    )
    .await;
    assert!(ok, "the agent did not move:\n{out}");

    // Turned off.
    let saved = http
        .put(loopback(admin_http, "/api/v1/system/settings"))
        .bearer_auth(ADMIN_TOKEN)
        .json(
            &json!({ "changes": [{ "layer": "node", "service": "registrar", "target": NODE,
                       "key": "snmp_agent.enabled", "value": false }] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(
        saved.status(),
        200,
        "{}",
        saved.text().await.unwrap_or_default()
    );
    let (stopped, out) = until(
        &net,
        "snmpget",
        &v3(moved),
        ".1.3.6.1.2.1.1.6.0",
        Duration::from_secs(30),
        |ok, _| !ok,
    )
    .await;
    assert!(stopped, "the agent still answers:\n{out}");
}
