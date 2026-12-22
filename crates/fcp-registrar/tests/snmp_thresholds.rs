//! Thresholds the admin judges (`docs/SNMP.md` §2.4, N4) from a real
//! registrar's beacon, through the admin and the events server to a
//! stand-in manager:
//! - its SIP TLS certificate, ending in ten days: `fcpCertificateExpiring`
//!   at warning; renewed in place: `fcpCertificateRenewed`;
//! - its threads over a threshold of one: `fcpProcessResourceHigh`; the
//!   threshold turned off live: `fcpProcessResourceNormal`;
//! - its read replica unreachable: `fcpLoadHigh` for `replica_unreachable`
//!   (a gauge the storage library keeps, on the beacon with no code of the
//!   registrar's own);
//! - the process and the certificate on the Services list, and the events
//!   server's stream gauges in its load.
//!
//! Skipped without `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::snmp::{StandInManager, Taken};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-registrar");
const ADMIN_TOKEN: &str = "thresholds-admin-token";
const NODE_TOKEN: &str = "thresholds-node-token";
const EVENTS_TOKEN: &str = "thresholds-events-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];
const NODE: &str = "reg-thresholds-1";

/// A self-signed certificate and key ending `days` from now.
fn certificate(days: i64) -> (String, String) {
    let mut params = rcgen::CertificateParams::new(vec!["reg.example".to_string()]).unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "reg.example");
    params.not_before = time::OffsetDateTime::now_utc() - time::Duration::days(1);
    params.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(days);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    (cert.pem(), key.serialize_pem())
}

/// Write the key owner-only, as the listener requires.
fn write_key(path: &Path, key: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, key).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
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
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    check(&manager.taken())
}

/// The traps named `name` about the registrar.
fn about_node(taken: &[Taken], name: &str) -> Vec<Taken> {
    taken
        .iter()
        .filter(|t| t.is(name) && t.object("fcpNodeId") == Some(NODE))
        .cloned()
        .collect()
}

fn admin_config(http: u16, events: u16, dir: &Path, db: &str, redis: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "thresholds-admin"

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

[[alarms.load]]
key = "replica_unreachable"
above = 0
for_secs = 0

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
    )
}

fn events_config(http: u16, db: &str, redis: &str) -> String {
    format!(
        r#"[service]
node_id = "thresholds-events"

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

fn registrar_config(
    sip: u16,
    sips: u16,
    http: u16,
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
sips_bind = "127.0.0.1:{sips}"
tls_cert_path = "{dir}/sip.pem"
tls_key_path = "{dir}/sip.key"

[registrar]
auth_enabled = true
realm = "thresholds.example"

[storage]
database_url = "{db}"
redis_url = "{redis}"
read_replica_url = "postgresql://postgres@127.0.0.1:{replica}/nowhere"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "reg-token"

[settings]
admin_url = "http://127.0.0.1:{admin}"
token = "{NODE_TOKEN}"
cache_file = "{dir}/settings.json"

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
        replica = free_port(),
    )
}

#[tokio::test]
async fn a_registrars_process_and_certificate_are_judged_and_trapped() {
    let (Some(redis_url), Some(db)) = (private_redis_url(), TestDatabase::create().await) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let dir = smoke::temp_dir();
    let manager = StandInManager::start(&["noc-thresholds"], vec![]).await;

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
    let _admin = Service::start_with(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &admin_config(admin_http, events_http, dir.path(), db.url(), &redis_url),
        &loopback(admin_http, "/api/v1/health"),
        ENV,
    )
    .await;
    let http = reqwest::Client::new();
    let made = http
        .post(loopback(admin_http, "/api/v1/system/snmp/destinations"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&json!({ "name": "NOC", "host": "127.0.0.1",
                       "port": manager.addr().port(), "version": "v2c",
                       "community": "noc-thresholds" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        made.status(),
        201,
        "{}",
        made.text().await.unwrap_or_default()
    );

    let (pem, key) = certificate(10);
    let cert_path = dir.path().join("sip.pem");
    std::fs::write(&cert_path, &pem).unwrap();
    write_key(&dir.path().join("sip.key"), &key);
    let reg_http = free_port();
    let _registrar = Service::start(
        "registrar",
        BIN,
        &registrar_config(
            free_port(),
            free_port(),
            reg_http,
            db.url(),
            &redis_url,
            admin_http,
            dir.path(),
        ),
        &loopback(reg_http, "/health"),
    )
    .await;

    // The certificate, ten days from its end: a warning.
    assert!(
        until(&manager, Duration::from_secs(60), |t| !about_node(
            t,
            "fcpCertificateExpiring"
        )
        .is_empty())
        .await,
        "no fcpCertificateExpiring: {:?}",
        manager
            .taken()
            .iter()
            .map(|t| t.object("fcpAlarmId").unwrap_or("-").to_string())
            .collect::<Vec<_>>()
    );
    let expiring = &about_node(&manager.taken(), "fcpCertificateExpiring")[0];
    assert_eq!(expiring.object("fcpCertificateName"), Some("sip"));
    assert!(expiring
        .object("fcpCertificateSubject")
        .is_some_and(|s| s.contains("CN=reg.example")));
    assert_eq!(expiring.number("fcpSeverity"), Some(6), "warning");
    assert_eq!(expiring.object("fcpServiceKind"), Some("registrar"));

    // Its threads, over a threshold of one.
    assert!(
        until(&manager, Duration::from_secs(30), |t| {
            about_node(t, "fcpProcessResourceHigh")
                .iter()
                .any(|h| h.object("fcpResourceName") == Some("threads"))
        })
        .await,
        "no fcpProcessResourceHigh for threads"
    );

    // Its replica, on a port nobody listens on.
    assert!(
        until(&manager, Duration::from_secs(30), |t| {
            about_node(t, "fcpLoadHigh")
                .iter()
                .any(|h| h.object("fcpResourceName") == Some("replica_unreachable"))
        })
        .await,
        "no fcpLoadHigh for replica_unreachable"
    );

    // The Services list shows what was judged.
    let services: Value = http
        .get(loopback(admin_http, "/api/v1/system/services?limit=100"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mine = services["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == NODE)
        .expect("the registrar is listed")
        .clone();
    assert!(mine["process"]["threads"].as_u64().unwrap() > 1, "{mine}");
    assert!(mine["process"]["rss_bytes"].as_u64().unwrap() > 0, "{mine}");
    assert_eq!(mine["certificates"][0]["name"], "sip", "{mine}");
    assert_eq!(mine["load"]["replica_unreachable"], 1, "{mine}");
    // Each of the events server's streams is gauged from its first read,
    // every five seconds, so one may be listed a beacon before the other.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let services: Value = http
            .get(loopback(admin_http, "/api/v1/system/services?limit=100"))
            .bearer_auth(ADMIN_TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let events = services["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "thresholds-events")
            .expect("the events server is listed")
            .clone();
        if events["load"]["event_pending"].is_u64() && events["load"]["snmp_event_pending"].is_u64()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "both of the events server's streams gauged: {events}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    // The threshold turned off, live: normal again.
    let saved = http
        .put(loopback(admin_http, "/api/v1/system/settings"))
        .bearer_auth(ADMIN_TOKEN)
        .json(
            &json!({ "changes": [{ "layer": "platform", "key": "alarms.process",
            "value": { "cpu_percent": 0, "memory_percent": 0, "fds_percent": 0,
                       "queue_depth": 0, "threads": 0, "for_secs": 0 } }] }),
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
    assert!(
        until(&manager, Duration::from_secs(30), |t| {
            about_node(t, "fcpProcessResourceNormal")
                .iter()
                .any(|h| h.object("fcpResourceName") == Some("threads"))
        })
        .await,
        "no fcpProcessResourceNormal for threads"
    );

    // Renewed in place for a year: said once.
    let (pem, key) = certificate(365);
    write_key(&dir.path().join("sip.key"), &key);
    std::fs::write(&cert_path, &pem).unwrap();
    assert!(
        until(&manager, Duration::from_secs(40), |t| about_node(
            t,
            "fcpCertificateRenewed"
        )
        .len()
            == 1)
        .await,
        "no fcpCertificateRenewed"
    );
    tokio::time::sleep(Duration::from_secs(8)).await;
    let taken = manager.taken();
    assert_eq!(about_node(&taken, "fcpCertificateExpiring").len(), 1);
    assert_eq!(about_node(&taken, "fcpCertificateRenewed").len(), 1);
}
