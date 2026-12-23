//! The admin UI as a person uses it (`docs/DEEP_TESTING.md` D7): an admin
//! is started on a throwaway database with authentication on, serving the
//! UI it embeds, and the Playwright suite in `crates/fcp-admin-ui/ui/e2e`
//! runs against it in Chromium — signing in, opening every page, and
//! making, changing and deleting the main objects through their forms.
//!
//! The suite is told where the admin is and who may sign in through
//! `FCP_UI_URL`, `FCP_UI_TOKEN` (the static token, for checking what a
//! form did through the API), `FCP_UI_ADMIN` (a super admin),
//! `FCP_UI_TENANT_ADMIN`, `FCP_UI_READ_ONLY` and `FCP_UI_USER` (each
//! `name:password`). With
//! `FCP_TEST_REDIS_URL` the admin keeps services (`docs/SERVICES.md`) and
//! a stopped one, `ui-vm-1`, is waiting for the Services page to forget,
//! and a serving registrar, `ui-reg-1`, has a restart waiting for the
//! Configuration page; the suite is told so by `FCP_UI_SERVICES`.
//!
//! Skipped without `FCP_TEST_DATABASE_URL`, and when the admin was built
//! without the UI (`npm run build` in `crates/fcp-admin-ui/ui` before
//! `cargo build`) or Playwright's Chromium is not installed — unless
//! `FCP_UI_TESTS=required`, as CI sets it.

use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const TOKEN: &str = "ui-test-static-token-0123456789abcdef";
const PASSWORD: &str = "Ui-test-pass-2026!";
/// The stand-in providers' credentials (providers.spec.ts).
const TWILIO_SID: &str = "ACui00000000000000000000000000000";
const TWILIO_TOKEN: &str = "ui-twilio-auth-token";
/// A Standard API key on that account (providers.spec.ts signs in with it).
const TWILIO_KEY_SID: &str = "SKstandinkey0000000000000000000000";
const TWILIO_KEY_SECRET: &str = "stand-in-key-secret";
const TELNYX_KEY: &str = "KEYui-telnyx-key";
const SNMP_COMMUNITY: &str = "ui-noc";

fn ui_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fcp-admin-ui/ui")
}

fn required() -> bool {
    std::env::var("FCP_UI_TESTS").is_ok_and(|v| v == "required")
}

/// Why the suite cannot run here, if it cannot.
fn cannot_run(index: &str) -> Option<String> {
    if index.contains("Admin UI not built") || !index.contains("<div id=\"root\"") {
        return Some(
            "the admin was built without the UI (npm run build in crates/fcp-admin-ui/ui, \
             then cargo build)"
                .into(),
        );
    }
    if !ui_dir().join("node_modules/@playwright/test").is_dir() {
        return Some("no node_modules (npm ci in crates/fcp-admin-ui/ui)".into());
    }
    let browsers = Command::new("npx")
        .args(["playwright", "install", "--dry-run", "chromium"])
        .current_dir(ui_dir())
        .output();
    let installed = browsers.is_ok_and(|o| {
        let text = String::from_utf8_lossy(&o.stdout);
        o.status.success()
            && text
                .lines()
                .filter_map(|l| l.trim().strip_prefix("Install location:"))
                .all(|dir| Path::new(dir.trim()).is_dir())
    });
    if !installed {
        return Some(
            "Playwright's Chromium is not installed (npx playwright install chromium)".into(),
        );
    }
    None
}

/// Write a stopping voicemail server's beacon, `ui-vm-1`, and wait for the
/// admin to keep it as stopped.
async fn stopped_service(redis_url: &str, http: u16) {
    use fcp_core::service_health::{ServiceRecord, ServiceState};
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.to_string(),
        ..Default::default()
    })
    .await
    .expect("redis");
    let record = ServiceRecord {
        id: "ui-vm-1".into(),
        kind: "voicemail".into(),
        host: "vm-host".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        started_at: 1_700_000_000,
        region: None,
        member: false,
        http_address: Some("10.0.0.5:8083".into()),
        sip_address: None,
        public_url: None,
        state: ServiceState::Stopping,
        checks: Vec::new(),
        load: Default::default(),
        disks: Vec::new(),
        process: None,
        certificates: Vec::new(),
        beat_at: 1_700_000_000,
        settings: None,
        restarting: false,
    };
    let mut conn = redis.connection();
    let _: () = redis::cmd("SET")
        .arg(redis.key("service:ui-vm-1"))
        .arg(serde_json::to_string(&record).unwrap())
        .arg("EX")
        .arg(30)
        .query_async(&mut conn)
        .await
        .expect("write the beacon");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let res = reqwest::Client::new()
            .get(loopback(http, "/api/v1/system/services/ui-vm-1"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .expect("the admin answers");
        if res.status().is_success() {
            let body: serde_json::Value = res.json().await.unwrap();
            if body["state"] == "stopped" {
                return;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "ui-vm-1 never kept as stopped"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// A registrar, `ui-reg-1`, serving and reading the store, whose beacon
/// says `sip.tcp_bind` waits for its restart, its file still sets
/// `registrar.digest_uri_check` and its environment pins `sip.udp_bind`
/// (configuration.spec.ts). Written every five seconds until the suite
/// ends; nothing takes a restart asked of it.
async fn waiting_registrar(redis_url: &str, http: u16) -> tokio::task::JoinHandle<()> {
    use fcp_core::service_health::{ServiceRecord, ServiceState, SettingsStatus};
    let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
        url: redis_url.to_string(),
        ..Default::default()
    })
    .await
    .expect("redis");
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let started_at = now();
    let beat = move |redis: fcp_storage_redis::RedisStorage| async move {
        let record = ServiceRecord {
            id: "ui-reg-1".into(),
            kind: "registrar".into(),
            host: "reg-host".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at,
            region: None,
            member: false,
            http_address: Some("10.0.0.6:8083".into()),
            sip_address: Some("10.0.0.6:5060".into()),
            public_url: None,
            state: ServiceState::Serving,
            checks: Vec::new(),
            load: Default::default(),
            disks: Vec::new(),
            process: None,
            certificates: Vec::new(),
            beat_at: now(),
            settings: Some(SettingsStatus {
                version: 0,
                source: "admin".into(),
                pending_restart: vec!["sip.tcp_bind".into()],
                drift: vec!["registrar.digest_uri_check".into()],
                pins: vec!["sip.udp_bind".into()],
                imported: true,
                error: None,
            }),
            restarting: false,
        };
        let mut conn = redis.connection();
        let _: () = redis::cmd("SET")
            .arg(redis.key("service:ui-reg-1"))
            .arg(serde_json::to_string(&record).unwrap())
            .arg("EX")
            .arg(30)
            .query_async(&mut conn)
            .await
            .expect("write the beacon");
    };
    beat(redis.clone()).await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let res = reqwest::Client::new()
            .get(loopback(http, "/api/v1/system/services/ui-reg-1"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .expect("the admin answers");
        if res.status().is_success() {
            let body: serde_json::Value = res.json().await.unwrap();
            if body["state"] == "serving" {
                break;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "ui-reg-1 never kept as serving"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            beat(redis.clone()).await;
        }
    })
}

/// Make a user through the API; `name:password` for the suite.
async fn user(url: &str, name: &str, role: &str) -> String {
    let res = reqwest::Client::new()
        .post(format!("{url}/api/v1/users"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({
            "username": name,
            "password": PASSWORD,
            "role": role,
            "email": format!("{name}@ui.test"),
        }))
        .send()
        .await
        .expect("POST /users");
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    assert_eq!(status, 201, "make {name}: {body}");
    format!("{name}:{PASSWORD}")
}

/// The UI admin's master key: base64 of 32 bytes, made for this test.
const UI_MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
/// An age public key whose identity nobody kept: the page only shows it.
const UI_RECOVERY_RECIPIENT: &str =
    "age1zw6w6vy3s0qxlvdg2nhpml0yhk82zf5445evtjf2rkk3npn0hyesl4kjcn";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_admin_ui_works_in_a_browser() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let redis = fcp_testkit::cluster::private_redis_url();
    assert!(
        redis.is_some() || !required(),
        "FCP_TEST_REDIS_URL is needed for the Services page"
    );
    let cluster = match &redis {
        Some(url) => format!("[cluster]\nredis_url = \"{url}\"\n"),
        None => String::new(),
    };
    // Twilio and Telnyx stand in for the providers (providers.spec.ts):
    // numbers for sale at a price, and one the account holds already.
    let twilio = fcp_testkit::pstn::StandInTwilio::start(TWILIO_SID, TWILIO_TOKEN)
        .await
        .unwrap();
    let telnyx = fcp_testkit::pstn::StandInTelnyx::start(TELNYX_KEY)
        .await
        .unwrap();
    twilio.offer([
        fcp_testkit::pstn::TwilioAvailable::us_local("+15125550601", "Austin", "TX"),
        fcp_testkit::pstn::TwilioAvailable::us_local("+15125550602", "Austin", "TX"),
    ]);
    twilio.price("US", "local", "1.15");
    twilio.accept_api_key(TWILIO_KEY_SID, TWILIO_KEY_SECRET);
    twilio.own("+15125550650", None);
    // A manager standing in for the NOC (snmp.spec.ts): the page's test
    // trap must reach it.
    let manager = fcp_testkit::snmp::StandInManager::start(&[SNMP_COMMUNITY], Vec::new()).await;
    let dir = smoke::temp_dir();
    let http = free_port();
    let config = format!(
        r#"prompts_dir = "{dir}/prompts"

{cluster}
[service]
node_id = "ui-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[storage]
database_url = "{db}"

# A webinar's registrants are handed join tokens (webinars.spec.ts).
[conference]
join_secret = "ui-join-s3cret"

# The webhook form's test points at loopback.
[webhooks]
allow_private_targets = true

# Cloud PSTN providers at their stand-ins (providers.spec.ts).
[pstn]
edge_uris = ["sip:edge.ui.example:5061;transport=tls"]

[pstn.providers]
twilio_api_url = "{twilio}"
twilio_trunking_url = "{twilio}"
twilio_pricing_url = "{twilio}"
telnyx_api_url = "{telnyx}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir.path()),
        twilio = twilio.url(),
        telnyx = telnyx.url(),
    );
    // Encryption at rest on a local master key, with a recovery key
    // (encryption.spec.ts): the secrets every other spec writes are
    // sealed, as a deployment's are.
    let service = Service::start_with(
        "admin",
        BIN,
        &config,
        &loopback(http, "/api/v1/health"),
        &[
            ("FCP_ENCRYPTION_PROVIDER", "local"),
            ("FCP_MASTER_KEY", UI_MASTER_KEY),
            ("FCP_RECOVERY_RECIPIENT", UI_RECOVERY_RECIPIENT),
        ],
    )
    .await;
    let url = format!("http://127.0.0.1:{http}");

    let (code, index) = smoke::http_get(&format!("{url}/admin/"))
        .await
        .expect("GET /admin/");
    assert_eq!(code, 200, "{index}");
    if let Some(why) = cannot_run(&index) {
        assert!(!required(), "the UI suite cannot run: {why}");
        eprintln!("skipping: {why}");
        service.stop().await;
        db.drop_db().await;
        return;
    }

    // A voicemail server that said it was stopping: the Services page
    // shows it stopped, and forgets it.
    let mut registrar = None;
    if let Some(redis_url) = &redis {
        stopped_service(redis_url, http).await;
        registrar = Some(waiting_registrar(redis_url, http).await);
    }

    // The default tenant's row, which a deployment has and a fresh
    // database does not: branding's tables refer to it (branding.spec.ts).
    fcp_testkit::Seed::new(db.url(), "ui.example").await;

    // Two raised alarms and a trap sent, as the events servers would have
    // left them (snmp.spec.ts acknowledges one, reads the other).
    {
        let mut conn = <sqlx::PgConnection as sqlx::Connection>::connect(db.url())
            .await
            .expect("the test database");
        sqlx::query(
            "INSERT INTO snmp_alarms (alarm_id, trap, severity, text, node_id, service_kind, host)
             VALUES ('fcpTrunkDown/ui-carrier@sbc-1', 'fcpTrunkDown', 'critical',
                     'Trunk ui-carrier is down', 'sbc-1', 'sbc', 'edge-1'),
                    ('fcpCertificateExpiring/ui@reg-1', 'fcpCertificateExpiring', 'major',
                     'The SIP certificate ends in 10 days', 'reg-1', 'registrar', 'core-1')",
        )
        .execute(&mut conn)
        .await
        .expect("seed the alarms");
        sqlx::query(
            "INSERT INTO snmp_deliveries (destination_id, at, trap, event_type, outcome, attempts, sender)
             VALUES ('snmp-ui-seeded', now(), 'fcpTrunkDown', 'trunk.health_changed', 'sent', 1, 'events-1')",
        )
        .execute(&mut conn)
        .await
        .expect("seed a delivery");
    }

    let admin = user(&url, "root", "super_admin").await;
    let tenant_admin = user(&url, "ta", "tenant_admin").await;
    let person = user(&url, "pat", "end_user").await;
    let read_only = user(&url, "rho", "read_only").await;

    // Pat logged in on a host phone, as `*88` would have left it: a
    // session starts only at a phone (crud-operations.spec.ts ends it).
    {
        let client = reqwest::Client::new();
        let desk: serde_json::Value = client
            .post(format!("{url}/api/v1/devices"))
            .bearer_auth(TOKEN)
            .json(&serde_json::json!({
                "name": "ui-hotel-desk",
                "device_type": "desk_phone",
                "hoteling_host": true,
            }))
            .send()
            .await
            .expect("POST /devices")
            .json()
            .await
            .expect("the device");
        let pat: serde_json::Value = client
            .get(format!("{url}/api/v1/users/pat"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .expect("GET /users/pat")
            .json()
            .await
            .expect("pat");
        let mut conn = <sqlx::PgConnection as sqlx::Connection>::connect(db.url())
            .await
            .expect("the test database");
        sqlx::query(
            "INSERT INTO hoteling_sessions (id, tenant_id, device_id, user_id, started_at, expires_at)
             VALUES ($1, $2, $3, $4, now(), now() + interval '8 hours')",
        )
        .bind(fcp_core::HotelingSessionId::new().to_string())
        .bind(fcp_core::TenantId::nil().to_string())
        .bind(desk["id"].as_str().expect("a device id"))
        .bind(pat["id"].as_str().expect("a user id"))
        .execute(&mut conn)
        .await
        .expect("seed a hoteling session");
    }

    let snmp_manager = format!("127.0.0.1:{}:{SNMP_COMMUNITY}", manager.addr().port());
    let out = tokio::task::spawn_blocking(move || {
        Command::new("npx")
            .args(["playwright", "test"])
            // FCP_UI_SPEC names spec files to run alone (e.g. `branding`).
            .args(
                std::env::var("FCP_UI_SPEC")
                    .map(|v| v.split_whitespace().map(String::from).collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
            .current_dir(ui_dir())
            .env("FCP_UI_URL", &url)
            .env("FCP_UI_TOKEN", TOKEN)
            .env("FCP_UI_ADMIN", admin)
            .env("FCP_UI_TENANT_ADMIN", tenant_admin)
            .env("FCP_UI_USER", person)
            .env("FCP_UI_READ_ONLY", read_only)
            .env("FCP_UI_SERVICES", if redis.is_some() { "1" } else { "" })
            .env("FCP_UI_TWILIO", format!("{TWILIO_SID}:{TWILIO_TOKEN}"))
            .env(
                "FCP_UI_TWILIO_KEY",
                format!("{TWILIO_KEY_SID}:{TWILIO_KEY_SECRET}"),
            )
            .env("FCP_UI_TELNYX", TELNYX_KEY)
            .env("FCP_UI_SNMP", &snmp_manager)
            .output()
            .expect("npx playwright test")
    })
    .await
    .unwrap();
    if let Some(beacon) = registrar {
        beacon.abort();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let logs = service.kill().await;
        db.drop_db().await;
        panic!(
            "the UI suite failed against a live admin\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}\n--- admin ---\n{logs}"
        );
    }
    println!("{stdout}");
    // The page's test trap reached the manager (snmp.spec.ts), when it ran.
    let ran_snmp = std::env::var("FCP_UI_SPEC").map_or(true, |v| v.contains("snmp"));
    if ran_snmp {
        assert!(
            manager.taken().iter().any(|t| t.is("fcpTestTrap")),
            "the page's test trap never reached the manager: {:?}",
            manager.refused()
        );
    }
    service.stop().await;
    db.drop_db().await;
}
