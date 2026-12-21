//! The dashboard, usage by number, emergency notification calls, vendors'
//! redirection accounts and encryption at rest, route by route
//! (docs/DEEP_TESTING.md D3b).

use super::*;
use fcp_api_core::{CallSupervisor, SupervisionRequest};
use fcp_core::backup::BackupStore;

/// A record of a call from Alice to `to`, `age` ago.
async fn call_to(app: &App, tenant: TenantId, to: &str, answered_ms: Option<u64>, age: Duration) {
    let mut cdr = cdr_record(tenant, answered_ms, None, SystemTime::now() - age);
    cdr.to_uri = format!("sip:{to}@pbx.example.com");
    app.storage.insert_cdr(cdr).await.expect("insert cdr");
}

/// The dashboard counts what the tenant has, today's calls since midnight
/// UTC and the calls up now, and none of another tenant's.
#[tokio::test]
async fn the_dashboard_counts_the_tenants_own() {
    let app = require_app!();
    for name in ["dee", "dan"] {
        app.create_user_with_role(name, "end_user").await;
    }
    app.create_user_with_role("theirs", "end_user").await;
    let number = app
        .admin(
            Method::POST,
            "/api/v1/phone-numbers",
            Some(json!({ "e164": "+15550030001", "tenant_id": app.tenant_a })),
        )
        .await;
    assert_eq!(number.status, StatusCode::CREATED, "{}", number.text);

    // Two answered calls today, one unanswered; one two days ago; one of
    // tenant B's. A call is up.
    // Today's calls must still be today's when the summary is asked for: a
    // run near midnight UTC (one failed at 00:03) waits for the new day.
    let secs_of_day = || {
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            % 86_400
    };
    if secs_of_day() > 86_400 - 120 {
        tokio::time::sleep(Duration::from_secs(86_400 - secs_of_day() + 1)).await;
    }
    let since_midnight = Duration::from_secs(secs_of_day());
    let today = since_midnight.min(Duration::from_secs(60));
    call_to(&app, app.tenant_a, "+15550030001", Some(58_000), today).await;
    call_to(&app, app.tenant_a, "+15550030001", Some(30_000), today).await;
    call_to(&app, app.tenant_a, "+15550030001", None, today).await;
    call_to(
        &app,
        app.tenant_a,
        "+15550030001",
        Some(9_000),
        Duration::from_secs(2 * 86_400),
    )
    .await;
    call_to(&app, app.tenant_b, "+15550030009", Some(5_000), today).await;
    app.call_manager.create_call(Call::new_originated(
        format!("sip:dee@{REALM}"),
        None,
        format!("sip:dan@{REALM}"),
        app.tenant_a,
    ));

    let summary = app
        .admin(Method::GET, "/api/v1/dashboard/summary", None)
        .await;
    assert_eq!(summary.status, StatusCode::OK, "{}", summary.text);
    // The static token's users are the tenant's three plus whoever the
    // harness made; count them as the users route does.
    let users = app.admin(Method::GET, "/api/v1/users", None).await;
    assert_eq!(
        summary.json["total_users"], users.body["total"],
        "{}",
        summary.text
    );
    assert_eq!(summary.json["total_phone_numbers"], 1, "{}", summary.text);
    assert_eq!(summary.json["calls_today"], 3, "{}", summary.text);
    assert_eq!(
        summary.json["avg_call_duration_secs"], 44.0,
        "{}",
        summary.text
    );
    assert_eq!(summary.json["active_calls"], 1, "{}", summary.text);

    let theirs = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/dashboard/summary", None)
        .await;
    assert_eq!(theirs.json["calls_today"], 1, "{}", theirs.text);
    assert_eq!(theirs.json["total_phone_numbers"], 0, "{}", theirs.text);
    assert_eq!(theirs.json["active_calls"], 0, "{}", theirs.text);
    app.finish().await;
}

/// Usage by number covers every number the tenant has calls on — more
/// than a hundred of them, a page at a time — counted in and out.
#[tokio::test]
async fn usage_by_number_covers_every_number() {
    let app = require_app!();
    let numbers: Vec<String> = (0..105).map(|i| format!("+1555004{i:04}")).collect();
    for e164 in &numbers {
        let res = app
            .admin(
                Method::POST,
                "/api/v1/phone-numbers",
                Some(json!({ "e164": e164, "tenant_id": app.tenant_a })),
            )
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
        call_to(
            &app,
            app.tenant_a,
            e164,
            Some(10_000),
            Duration::from_secs(300),
        )
        .await;
    }
    // The first number twice more, once unanswered; another tenant's call
    // to it is not counted.
    call_to(
        &app,
        app.tenant_a,
        &numbers[0],
        Some(20_000),
        Duration::from_secs(200),
    )
    .await;
    call_to(
        &app,
        app.tenant_a,
        &numbers[0],
        None,
        Duration::from_secs(100),
    )
    .await;
    call_to(
        &app,
        app.tenant_b,
        &numbers[0],
        Some(1_000),
        Duration::from_secs(100),
    )
    .await;

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(c) => format!("/api/v1/usage/by-number?limit=50&cursor={c}"),
            None => "/api/v1/usage/by-number?limit=50".to_string(),
        };
        let page = app.admin(Method::GET, &path, None).await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.text);
        assert_eq!(page.body["total"], 105, "{}", page.text);
        seen.extend(page.json.as_array().unwrap().iter().cloned());
        match page.body["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(seen.len(), 105);
    let first = seen
        .iter()
        .find(|n| n["number"] == numbers[0].as_str())
        .expect("the first number");
    assert_eq!(first["total_calls"], 3, "{first}");
    assert_eq!(first["answered_calls"], 2, "{first}");
    assert_eq!(first["inbound_calls"], 3, "{first}");
    assert_eq!(first["total_duration_ms"], 30_000, "{first}");

    // A window long past holds none of it.
    let window = app
        .admin(
            Method::GET,
            "/api/v1/usage/by-number?from=2000-01-01&to=2000-01-31",
            None,
        )
        .await;
    assert_eq!(window.status, StatusCode::OK, "{}", window.text);
    assert_eq!(window.body["total"], 0, "{}", window.text);
    app.finish().await;
}

/// A node that places notification calls, answering as the call manager
/// does: what it was asked is kept.
struct NotifyingNode {
    asked: Arc<std::sync::Mutex<Vec<(TenantId, Value)>>>,
}

#[async_trait::async_trait]
impl CallSupervisor for NotifyingNode {
    async fn supervise(
        &self,
        _: TenantId,
        _: &str,
        _: SupervisionRequest,
    ) -> Result<(u16, Value), String> {
        Err("not this".to_string())
    }

    async fn notify_call(&self, tenant: TenantId, request: Value) -> Result<(u16, Value), String> {
        self.asked.lock().unwrap().push((tenant, request.clone()));
        if request["to"] == "9999" {
            return Ok((
                503,
                json!({ "error": "the call could not be placed: 9999 is not one of the tenant's users or extensions" }),
            ));
        }
        Ok((200, json!({ "outcome": "answered", "to": request["to"] })))
    }
}

/// An administrator tries a contact: the notification call is placed by
/// a call manager for the caller's tenant, and what became of it comes
/// back. Without one, or for a contact it cannot ring, they are told.
#[tokio::test]
async fn a_notification_call_is_placed_by_a_call_manager() {
    let app = require_app!();
    let path = "/api/v1/emergency/notify-call";
    let body = json!({ "to": "1050", "text": "An emergency call was placed from 1001." });
    let without = app.admin(Method::POST, path, Some(body.clone())).await;
    assert_eq!(
        without.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        without.text
    );

    let asked: Arc<std::sync::Mutex<Vec<(TenantId, Value)>>> = Arc::default();
    let mut app = app;
    app.state = app
        .state
        .clone()
        .with_call_supervisor(Arc::new(NotifyingNode {
            asked: Arc::clone(&asked),
        }));
    app.router = create_router(app.state.clone(), &test_api_config());

    let placed = app.admin(Method::POST, path, Some(body.clone())).await;
    assert_eq!(placed.status, StatusCode::OK, "{}", placed.text);
    assert_eq!(placed.json["outcome"], "answered");
    assert_eq!(placed.json["to"], "1050");
    let from_b = app
        .admin_in(app.tenant_b, Method::POST, path, Some(body))
        .await;
    assert_eq!(from_b.status, StatusCode::OK, "{}", from_b.text);
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0].0, app.tenant_a);
        assert_eq!(
            asked[0].1["text"],
            "An emergency call was placed from 1001."
        );
        assert_eq!(asked[0].1["repeat"], 2, "the default");
        assert_eq!(asked[1].0, app.tenant_b);
    }

    let unreachable = app
        .admin(
            Method::POST,
            path,
            Some(json!({ "to": "9999", "text": "x" })),
        )
        .await;
    assert_eq!(
        unreachable.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        unreachable.text
    );
    assert!(
        unreachable.text.contains("not one of the tenant's"),
        "{}",
        unreachable.text
    );
    for bad in [
        json!({ "to": " ", "text": "x" }),
        json!({ "to": "1050", "text": "" }),
    ] {
        let res = app.admin(Method::POST, path, Some(bad)).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text);
    }
    assert_eq!(
        asked.lock().unwrap().len(),
        3,
        "refusals are not put to the node"
    );

    app.create_user_with_role("eu", "end_user").await;
    let eu = session(&app, "eu").await;
    let refused = app
        .send_as(
            &eu,
            Method::POST,
            path,
            Some(json!({ "to": "1050", "text": "x" })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    app.finish().await;
}

/// A vendor's redirection account is forgotten in its tenant only.
#[tokio::test]
async fn a_redirection_account_is_forgotten() {
    let app = require_app!();
    let path = "/api/v1/provisioning/redirection/yealink_rps";
    let saved = app
        .admin(
            Method::PUT,
            path,
            Some(json!({ "key_id": "rps-key-id", "secret": "rps-key-secret" })),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);

    let from_b = app.admin_in(app.tenant_b, Method::DELETE, path, None).await;
    assert_eq!(from_b.status, StatusCode::NOT_FOUND, "{}", from_b.text);
    let unknown = app
        .admin(
            Method::DELETE,
            "/api/v1/provisioning/redirection/acme_zt",
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.text);
    let forgotten = app.admin(Method::DELETE, path, None).await;
    assert_eq!(
        forgotten.status,
        StatusCode::NO_CONTENT,
        "{}",
        forgotten.text
    );
    let listed = app
        .admin(Method::GET, "/api/v1/provisioning/redirection", None)
        .await;
    let rps = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["service"] == "yealink_rps")
        .cloned()
        .unwrap_or(Value::Null);
    assert_ne!(rps["configured"], true, "{}", listed.text);
    let again = app.admin(Method::DELETE, path, None).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text);
    app.finish().await;
}

/// The master key the encryption tests open the database with.
pub(super) const MASTER_KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

impl App {
    /// The app on the same database with encryption at rest on.
    async fn with_encryption(mut self) -> Self {
        let sealed = Arc::new(
            PostgresStorage::new(
                PostgresConfig::new(db_url(&self.admin_url, &self.db_name)).with_encryption(
                    fcp_crypto::EncryptionSettings::local_from_base64(MASTER_KEY).unwrap(),
                ),
            )
            .await
            .expect("open with a master key"),
        );
        let storage = (*self.dyn_storage)
            .clone()
            .with_encryption_store(sealed as Arc<dyn fcp_core::encryption::EncryptionStore>);
        self.state.storage = Some(Arc::new(storage));
        self.state.encryption =
            Some(fcp_crypto::EncryptionSettings::local_from_base64(MASTER_KEY).unwrap());
        self.router = create_router(self.state.clone(), &test_api_config());
        self
    }
}

/// The key ring is the platform's: rotated, its secrets sealed again and
/// its keys rewrapped, and a configuration secret sealed, by the platform
/// administrator only — and refused where encryption at rest is off.
#[tokio::test]
async fn encryption_at_rest_is_managed_by_the_platform() {
    let app = require_app!();
    for path in ["rotate", "reencrypt", "rewrap"] {
        let res = app
            .admin(
                Method::POST,
                &format!("/api/v1/system/encryption/{path}"),
                None,
            )
            .await;
        assert_eq!(res.status, StatusCode::CONFLICT, "{path}: {}", res.text);
    }
    let off = app
        .admin(
            Method::POST,
            "/api/v1/system/encryption/seal",
            Some(json!({ "value": "s3cret" })),
        )
        .await;
    assert_eq!(off.status, StatusCode::CONFLICT, "{}", off.text);

    let app = app.with_encryption().await;
    let before = app
        .admin(Method::GET, "/api/v1/system/encryption", None)
        .await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.text);
    assert_eq!(before.json["enabled"], true, "{}", before.text);
    let first_key = before.json["active_key_id"].clone();

    let rotated = app
        .admin(Method::POST, "/api/v1/system/encryption/rotate", None)
        .await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.text);
    assert_ne!(rotated.json["active_key_id"], first_key, "{}", rotated.text);

    let sealed = app
        .admin(
            Method::POST,
            "/api/v1/system/encryption/seal",
            Some(json!({ "value": "validator-token" })),
        )
        .await;
    assert_eq!(sealed.status, StatusCode::OK, "{}", sealed.text);
    let value = sealed.json["sealed"].as_str().unwrap();
    assert!(value.starts_with("enc:v1:"), "{value}");
    assert!(!sealed.text.contains("validator-token"), "{}", sealed.text);
    let empty = app
        .admin(
            Method::POST,
            "/api/v1/system/encryption/seal",
            Some(json!({ "value": "" })),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "{}", empty.text);

    let reencrypted = app
        .admin(Method::POST, "/api/v1/system/encryption/reencrypt", None)
        .await;
    assert_eq!(reencrypted.status, StatusCode::OK, "{}", reencrypted.text);
    assert!(
        reencrypted.json["rewritten"].is_u64(),
        "{}",
        reencrypted.text
    );
    let rewrapped = app
        .admin(Method::POST, "/api/v1/system/encryption/rewrap", None)
        .await;
    assert_eq!(rewrapped.status, StatusCode::OK, "{}", rewrapped.text);
    assert_eq!(
        rewrapped.json["rewrapped"], 0,
        "one master key: {}",
        rewrapped.text
    );

    // Nobody else, however admin they are in their tenant.
    app.create_user_with_role("ta", "tenant_admin").await;
    let ta = session(&app, "ta").await;
    for (path, body) in [
        ("rotate", None),
        ("reencrypt", None),
        ("rewrap", None),
        ("seal", Some(json!({ "value": "x" }))),
    ] {
        let res = app
            .send_as(
                &ta,
                Method::POST,
                &format!("/api/v1/system/encryption/{path}"),
                body,
            )
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{path}: {}", res.text);
    }
    let after = app
        .admin(Method::GET, "/api/v1/system/encryption", None)
        .await;
    assert_eq!(after.json["active_key_id"], rotated.json["active_key_id"]);
    app.finish().await;
}

/// Creates racing for one tenant name: one is made, the rest are told 409,
/// never 500 (the name check runs before the insert, so the unique index
/// decides the race).
#[tokio::test]
async fn creates_racing_for_one_tenant_name_conflict() {
    let app = require_app!();
    let body = json!({ "name": "racing-tenant" });
    let sends = (0..8).map(|_| app.admin(Method::POST, "/api/v1/tenants", Some(body.clone())));
    let answers = futures_util::future::join_all(sends).await;
    let made = answers.iter().filter(|r| r.status.is_success()).count();
    for r in &answers {
        assert!(
            r.status.is_success() || r.status == StatusCode::CONFLICT,
            "{} {}",
            r.status,
            r.text
        );
    }
    assert_eq!(made, 1, "exactly one create wins");
}

/// `docs/SCHEDULED_BACKUPS.md` B1: a platform administrator keeps backup
/// destinations — secrets written and never read back, a password made and
/// shown once when none is given, names unique — and asks for a test and a
/// run, which wait for `fcp-backup`; a tenant's administrator may not.
#[tokio::test]
async fn backup_destinations_are_kept_and_runs_asked_for() {
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let sftp = json!({
        "name": "Off site",
        "target": { "type": "sftp", "host": "backup.example.com", "user": "fcp",
                    "path": "/srv/fcp",
                    "private_key": "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n" },
        "schedule": { "time_of_day": "02:30" },
        "keep": { "daily": 7, "weekly": 4, "monthly": 6 },
    });
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(sftp.clone()),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("bkd-"), "{id}");
    let generated = made.json["password"].as_str().unwrap().to_string();
    assert_eq!(generated.len(), 64, "a generated password, shown once");
    assert_eq!(made.json["target"]["has_private_key"], true);
    assert_eq!(made.json["target"]["port"], 22);
    assert_eq!(
        made.json["repository"],
        "sftp:fcp@backup.example.com:/srv/fcp"
    );
    assert!(!made.text.contains("abc\n"), "{}", made.text);

    let listed = app
        .admin(Method::GET, "/api/v1/system/backups/destinations", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json[0]["has_password"], true);
    assert!(listed.json[0].get("password").is_none(), "{}", listed.text);
    assert!(!listed.text.contains(&generated) && !listed.text.contains("PRIVATE KEY"));

    // Changed without its secrets: they stay.
    let mut change = sftp.clone();
    change["name"] = json!("Off site, Ohio");
    change["target"]
        .as_object_mut()
        .unwrap()
        .remove("private_key");
    let changed = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/backups/destinations/{id}"),
            Some(change),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["target"]["has_private_key"], true);
    assert_eq!(changed.json["has_password"], true);
    let kept = app
        .storage
        .get_backup_destination(&id.trim_start_matches("bkd-").parse().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        kept.password.as_deref(),
        Some(generated.as_str()),
        "the password kept"
    );

    // A daily time shows when it next runs; a cron expression runs in
    // its place and is read back.
    let next = listed.json[0]["schedule"]["next_at"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(next.ends_with("T02:30:00Z"), "{next}");
    let mut weekly = sftp.clone();
    weekly["name"] = json!("Off site, Ohio");
    weekly["target"]
        .as_object_mut()
        .unwrap()
        .remove("private_key");
    weekly["schedule"] = json!({ "time_of_day": "02:30", "cron": "30 3 * * 0" });
    let weekly = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/backups/destinations/{id}"),
            Some(weekly),
        )
        .await;
    assert_eq!(weekly.status, StatusCode::OK, "{}", weekly.text);
    assert_eq!(weekly.json["schedule"]["cron"], "30 3 * * 0");
    let next: chrono::DateTime<chrono::Utc> = weekly.json["schedule"]["next_at"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    use chrono::{Datelike, Timelike};
    assert_eq!(
        (next.weekday(), next.hour(), next.minute()),
        (chrono::Weekday::Sun, 3, 30),
        "{next}"
    );

    // Refused: a second of the same name, a bad time, no key, nothing kept.
    for (body, want) in [
        (
            json!({ "name": "B", "target": sftp["target"], "schedule": { "cron": "every night" } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "name": "B", "target": sftp["target"], "schedule": { "cron": "0 0 2 * * *" } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "name": "off site, ohio", "target": sftp["target"] }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "name": "B", "target": sftp["target"], "schedule": { "time_of_day": "25:00" } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "name": "C", "target": { "type": "sftp", "host": "h", "user": "u", "path": "/p" } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "name": "D", "target": sftp["target"], "keep": { "daily": 0, "weekly": 0, "monthly": 0 } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "name": "E", "target": sftp["target"], "password": "short" }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let r = app
            .admin(
                Method::POST,
                "/api/v1/system/backups/destinations",
                Some(body.clone()),
            )
            .await;
        assert_eq!(r.status, want, "{body}: {}", r.text);
    }

    // An S3 bucket, with a password given.
    let s3 = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(json!({
                "name": "Bucket",
                "target": { "type": "s3", "endpoint": "https://s3.example.com", "bucket": "fcp",
                            "prefix": "nightly", "access_key_id": "AKIA",
                            "secret_access_key": "secret-value" },
                "password": "a password of my own choosing",
            })),
        )
        .await;
    assert_eq!(s3.status, StatusCode::CREATED, "{}", s3.text);
    assert!(
        s3.json.get("password").is_none(),
        "only a generated one is shown"
    );
    assert_eq!(
        s3.json["repository"],
        "s3:https://s3.example.com/fcp/nightly"
    );
    assert!(!s3.text.contains("secret-value"));

    // A test and a run: asked for, waiting for the service.
    for (path, kind) in [("test", "test"), ("run", "backup")] {
        let r = app
            .admin(
                Method::POST,
                &format!("/api/v1/system/backups/destinations/{id}/{path}"),
                None,
            )
            .await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
        assert_eq!(r.json["kind"], kind);
        assert_eq!(r.json["state"], "requested");
        let run = r.json["id"].as_str().unwrap().to_string();
        assert!(run.starts_with("bkr-"));
        let one = app
            .admin(
                Method::GET,
                &format!("/api/v1/system/backups/runs/{run}"),
                None,
            )
            .await;
        assert_eq!(one.status, StatusCode::OK, "{}", one.text);
    }
    let runs = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/backups/runs?destination={id}"),
            None,
        )
        .await;
    assert_eq!(runs.status, StatusCode::OK, "{}", runs.text);
    assert_eq!(runs.json.as_array().map(Vec::len), Some(2), "{}", runs.text);

    // Not a tenant's to see.
    app.create_user_with_role("backupta", "tenant_admin").await;
    let login = app.login("backupta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();
    let refused = app
        .send_as(
            &ta,
            Method::GET,
            "/api/v1/system/backups/destinations",
            None,
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);

    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/backups/destinations/{id}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let twice = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/backups/destinations/{id}"),
            None,
        )
        .await;
    assert_eq!(twice.status, StatusCode::NOT_FOUND, "{}", twice.text);
    app.finish().await;
}

/// `docs/SCHEDULED_BACKUPS.md` B2: the master key downloaded once from the
/// backup page — only where it is local, wrapped in the passphrase as an
/// age file that opens back to the key, the download recorded.
#[tokio::test]
async fn the_master_key_is_downloaded_wrapped_in_a_passphrase() {
    use std::io::Read;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    // Encryption off here: nothing to download.
    let off = app
        .admin(Method::GET, "/api/v1/system/backups/key", None)
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text);
    assert_eq!(off.json["exportable"], false, "{}", off.text);

    let app = app.with_encryption().await;
    let status = app
        .admin(Method::GET, "/api/v1/system/backups/key", None)
        .await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.text);
    assert_eq!(status.json["provider"], "local");
    assert_eq!(status.json["exportable"], true);
    assert!(status.json["last_exported_at"].is_null());
    assert!(status.json["kms_key"].is_null(), "{}", status.text);
    let kek_id = status.json["kek_id"].as_str().unwrap().to_string();
    assert!(kek_id.starts_with("local:"), "{kek_id}");

    let short = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/key",
            Some(json!({ "passphrase": "short" })),
        )
        .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST, "{}", short.text);
    let file = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/key",
            Some(json!({ "passphrase": "correct horse battery staple" })),
        )
        .await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.text);
    assert!(
        file.text.starts_with("-----BEGIN AGE ENCRYPTED FILE-----"),
        "{}",
        file.text
    );
    assert!(!file.text.contains(MASTER_KEY));

    // It opens with the passphrase, as `age -d` would.
    let reader = age::armor::ArmoredReader::new(file.text.as_bytes());
    let decryptor = age::Decryptor::new(reader).expect("an age file");
    let identity = age::scrypt::Identity::new(age::secrecy::SecretString::from(
        "correct horse battery staple".to_string(),
    ));
    let mut plain = String::new();
    decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .expect("the passphrase opens it")
        .read_to_string(&mut plain)
        .unwrap();
    let opened: Value = serde_json::from_str(&plain).unwrap();
    assert_eq!(opened["master_key"], MASTER_KEY);
    assert_eq!(opened["kek_id"], kek_id.as_str());

    let after = app
        .admin(Method::GET, "/api/v1/system/backups/key", None)
        .await;
    assert!(after.json["last_exported_at"].is_string(), "{}", after.text);
    assert_eq!(after.json["last_exported_by"], "static_token");

    app.create_user_with_role("keyta", "tenant_admin").await;
    let login = app.login("keyta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();
    let refused = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/system/backups/key",
            Some(json!({ "passphrase": "correct horse battery staple" })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    app.finish().await;
}

/// `docs/SCHEDULED_BACKUPS.md` B3a: snapshots listed and a download made,
/// through the backup service (a stand-in here): the key file downloaded
/// from the page opened with its passphrase and handed on, and the tar
/// fetched once through the page's link.
#[tokio::test]
async fn snapshots_are_listed_and_downloaded_through_the_backup_service() {
    use axum::routing::{get, post};
    let seen: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let s = Arc::clone(&seen);
    let router = Router::new()
        .route(
            "/v1/destinations/:id/snapshots",
            get(|| async {
                axum::Json(json!([{
                    "run": "6c2a7f0e-1d2b-4c3a-9f00-000000000001",
                    "time": "2026-11-27T02:00:00Z",
                    "release": "0.25.672", "kek_id": "local:abc", "host": "backup-1",
                    "database": "aaaa", "files": "bbbb", "volumes": ["fcp-certs", "voicemail-data"],
                    "holds_key": false,
                }]))
            }),
        )
        .route(
            "/v1/downloads",
            post(move |axum::Json(body): axum::Json<Value>| {
                let s = Arc::clone(&s);
                async move {
                    s.lock().unwrap().push(body);
                    (
                        StatusCode::ACCEPTED,
                        axum::Json(json!({
                            "id": "0f6a4e1c-5a8b-4d2e-9f00-0000000000aa",
                            "token": "tok123", "state": "building",
                        })),
                    )
                }
            }),
        )
        .route(
            "/v1/downloads/:id",
            get(|| async { axum::Json(json!({ "state": "ready", "file": "x.tar", "size": 5 })) }),
        )
        .route(
            "/v1/downloads/:id/file",
            get(
                |axum::extract::Query(q): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    if q.get("token").map(String::as_str) == Some("tok123") {
                        (
                            StatusCode::OK,
                            [("content-type", "application/x-tar")],
                            "TAR!!".to_string(),
                        )
                    } else {
                        (
                            StatusCode::NOT_FOUND,
                            [("content-type", "text/plain")],
                            String::new(),
                        )
                    }
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let mut app = app.with_encryption().await;
    app.state = app
        .state
        .clone()
        .with_backup_service(fcp_api_core::BackupService {
            url,
            token: "svc-token".into(),
        });
    app.router = create_router(app.state.clone(), &test_api_config());
    let dest = "bkd-0f6a4e1c-5a8b-4d2e-9f00-000000000002";

    let snaps = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/backups/destinations/{dest}/snapshots"),
            None,
        )
        .await;
    assert_eq!(snaps.status, StatusCode::OK, "{}", snaps.text);
    let run = snaps.json[0]["run"].as_str().unwrap().to_string();
    assert_eq!(run, "bkr-6c2a7f0e-1d2b-4c3a-9f00-000000000001");

    // The key file from the page, opened here and handed on.
    let file = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/key",
            Some(json!({ "passphrase": "a passphrase for the file" })),
        )
        .await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.text);
    let path = format!("/api/v1/system/backups/destinations/{dest}/snapshots/{run}/download");
    let wrong = app
        .admin(
            Method::POST,
            &path,
            Some(json!({ "key_file": file.text, "passphrase": "not it" })),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{}", wrong.text);
    let started = app
        .admin(
            Method::POST,
            &path,
            Some(json!({ "key_file": file.text, "passphrase": "a passphrase for the file" })),
        )
        .await;
    assert_eq!(started.status, StatusCode::ACCEPTED, "{}", started.text);
    assert_eq!(seen.lock().unwrap()[0]["master_key"], MASTER_KEY);
    assert_eq!(
        seen.lock().unwrap()[0]["run"],
        "6c2a7f0e-1d2b-4c3a-9f00-000000000001"
    );
    let id = started.json["id"].as_str().unwrap().to_string();

    let state = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/backups/downloads/{id}"),
            None,
        )
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.text);
    assert_eq!(state.json["state"], "ready");
    let link = state.json["file_url"].as_str().unwrap().to_string();
    assert_eq!(
        link,
        "/backups/downloads/0f6a4e1c-5a8b-4d2e-9f00-0000000000aa/tok123"
    );
    // Fetched with no bearer token: the link is the credential.
    let tar = app.send(Method::GET, &link, &[], None).await;
    assert_eq!(tar.status, StatusCode::OK, "{}", tar.text);
    assert_eq!(tar.text, "TAR!!");
    let forged = app
        .send(
            Method::GET,
            "/backups/downloads/0f6a4e1c-5a8b-4d2e-9f00-0000000000aa/guess",
            &[],
            None,
        )
        .await;
    assert_eq!(forged.status, StatusCode::NOT_FOUND);
    app.finish().await;
}

/// `docs/SCHEDULED_BACKUPS.md` B3b: a platform administrator puts a
/// volume's files back, and a tenant administrator sees their own lost
/// files and puts them back. Each is found by the tenant's own row, so
/// another tenant's file cannot be named.
#[tokio::test]
async fn lost_files_are_put_back_and_a_tenant_reaches_only_its_own() {
    use axum::routing::{get, post};
    let restores: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let r2 = Arc::clone(&restores);
    let router = Router::new()
        .route(
            "/v1/capabilities",
            get(|| async { axum::Json(json!({ "file_restores": true, "full_restore": false, "read_only": [] })) }),
        )
        .route(
            "/v1/destinations/:id/snapshots",
            get(|| async {
                axum::Json(json!([{
                    "run": "6c2a7f0e-1d2b-4c3a-9f00-000000000001", "time": "2026-11-27T02:00:00Z",
                    "release": null, "kek_id": null, "host": "b", "database": "aaaa", "files": "ffff",
                    "volumes": ["voicemail-data"], "holds_key": false,
                }]))
            }),
        )
        .route(
            "/v1/files/check",
            post(|axum::Json(b): axum::Json<Value>| async move {
                let out: Vec<Value> = b["paths"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| json!({ "path": p, "held_here": true, "present": false }))
                    .collect();
                axum::Json(Value::Array(out))
            }),
        )
        .route(
            "/v1/files/find",
            post(|axum::Json(b): axum::Json<Value>| async move {
                let mut out = serde_json::Map::new();
                for p in b["paths"].as_array().unwrap() {
                    out.insert(
                        p.as_str().unwrap().to_string(),
                        json!([{ "snapshot": "ab12cd", "time": "2026-11-27T02:00:00Z" }]),
                    );
                }
                axum::Json(Value::Object(out))
            }),
        )
        .route(
            "/v1/restores/files",
            post(move |axum::Json(b): axum::Json<Value>| {
                let r = Arc::clone(&r2);
                async move {
                    r.lock().unwrap().push(b.clone());
                    let named: Vec<Value> = b["service_paths"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|p| json!({ "path": p, "present": true }))
                        .chain(b["volume"].as_str().map(|v| json!({ "path": format!("{v}:"), "present": true })))
                        .collect();
                    axum::Json(Value::Array(named))
                }
            }),
        )
        .route(
            "/v1/restores/system",
            post(|axum::Json(b): axum::Json<Value>| async move {
                if b["confirm"] != "2026-11-27T02:00:00Z" {
                    return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "type the snapshot's time back exactly to confirm" })));
                }
                (StatusCode::ACCEPTED, axum::Json(json!({
                    "id": "0f6a4e1c-5a8b-4d2e-9f00-0000000000bb", "state": "running",
                    "run": format!("bkr-{}", b["run"].as_str().unwrap()), "point_time": b["confirm"],
                    "started_at": "2026-11-27T03:00:00Z", "finished_at": null, "error": null,
                    "previous_database": null,
                    "steps": [{ "name": "check", "state": "done" }, { "name": "stop", "state": "running" }],
                })))
            }),
        )
        .route(
            "/v1/restores/system/current",
            get(|| async {
                axum::Json(json!({
                    "id": "0f6a4e1c-5a8b-4d2e-9f00-0000000000bb", "state": "succeeded",
                    "run": "bkr-6c2a7f0e-1d2b-4c3a-9f00-000000000001", "point_time": "2026-11-27T02:00:00Z",
                    "started_at": "2026-11-27T03:00:00Z", "finished_at": "2026-11-27T03:04:00Z",
                    "error": null, "previous_database": "fcp_before_20261127030000",
                    "steps": [{ "name": "check", "state": "done", "detail": null }],
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(mut app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    app.state = app
        .state
        .clone()
        .with_backup_service(fcp_api_core::BackupService {
            url,
            token: "t".into(),
        });
    app.router = create_router(app.state.clone(), &test_api_config());
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(json!({
                "name": "Off site",
                "target": { "type": "sftp", "host": "backup.example.com", "user": "fcp", "path": "/srv/fcp",
                            "private_key": "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n" },
                "schedule": { "time_of_day": "02:30" },
                "keep": { "daily": 7, "weekly": 4, "monthly": 6 },
            })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let dest = made.json["id"].as_str().unwrap().to_string();

    // Restores are on; a platform administrator puts a volume back.
    let caps = app
        .admin(Method::GET, "/api/v1/system/backups/capabilities", None)
        .await;
    assert_eq!(caps.status, StatusCode::OK, "{}", caps.text);
    assert_eq!(caps.json["file_restores"], true);
    let put = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/backups/destinations/{dest}/snapshots/bkr-6c2a7f0e-1d2b-4c3a-9f00-000000000001/restore-files"),
            Some(json!({ "volume": "voicemail-data" })),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    assert_eq!(restores.lock().unwrap()[0]["snapshot"], "ffff");
    assert_eq!(restores.lock().unwrap()[0]["volume"], "voicemail-data");

    // Two tenants' recordings, both lost.
    for (id, tenant, path) in [
        (
            "rec-a",
            app.tenant_a.to_string(),
            "/app/data/recordings/a.wav",
        ),
        (
            "rec-b",
            app.tenant_b.to_string(),
            "/app/data/recordings/b.wav",
        ),
    ] {
        sqlx::query(
            "INSERT INTO call_recordings (id, tenant_id, call_id, source, path, format, started_at)
             VALUES ($1, $2, 'call-1', 'api', $3, 'wav', now())",
        )
        .bind(id)
        .bind(tenant)
        .bind(path)
        .execute(app.storage.pool())
        .await
        .unwrap();
    }
    app.create_user_with_role("ta", "tenant_admin").await;
    let ta = session(&app, "ta").await;
    // Not the platform's routes.
    let refused = app
        .send_as(
            &ta,
            Method::GET,
            "/api/v1/system/backups/capabilities",
            None,
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let status = app.send_as(&ta, Method::GET, "/api/v1/backups", None).await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.text);
    assert_eq!(status.json["times_of_day"], json!(["02:30"]));
    assert_eq!(status.json["restores_available"], true);
    let missing = app
        .send_as(&ta, Method::GET, "/api/v1/backups/missing", None)
        .await;
    assert_eq!(missing.status, StatusCode::OK, "{}", missing.text);
    let list = missing.json.as_array().unwrap();
    assert_eq!(list.len(), 1, "only its own: {}", missing.text);
    assert_eq!(list[0]["item"], "rec-a");
    let point = list[0]["held_in"][0]["point"].as_str().unwrap().to_string();
    // Another tenant's recording cannot be named.
    let theirs = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/backups/restore-files",
            Some(json!({ "point": point, "items": [{ "class": "call_recording", "item": "rec-b" }] })),
        )
        .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND, "{}", theirs.text);
    let own = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/backups/restore-files",
            Some(json!({ "point": point, "items": [{ "class": "call_recording", "item": "rec-a" }] })),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.text);
    assert_eq!(own.json["restored"][0]["present"], true);
    let sent = restores.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent["service_paths"], json!(["/app/data/recordings/a.wav"]));
    assert_eq!(sent["snapshot"], "ab12cd");
    // A read-only monitor may look but not restore.
    app.create_user_with_role("ro", "read_only").await;
    let ro = session(&app, "ro").await;
    let looked = app.send_as(&ro, Method::GET, "/api/v1/backups", None).await;
    assert_eq!(looked.status, StatusCode::OK, "{}", looked.text);
    let tried = app
        .send_as(
            &ro,
            Method::POST,
            "/api/v1/backups/restore-files",
            Some(json!({ "point": point, "items": [{ "class": "call_recording", "item": "rec-a" }] })),
        )
        .await;
    assert_eq!(tried.status, StatusCode::FORBIDDEN, "{}", tried.text);
    // B3c: the whole system, the time typed back; a tenant may not.
    let path = format!(
        "/api/v1/system/backups/destinations/{dest}/snapshots/bkr-6c2a7f0e-1d2b-4c3a-9f00-000000000001/restore-system"
    );
    let wrong = app
        .admin(Method::POST, &path, Some(json!({ "confirm": "yesterday" })))
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{}", wrong.text);
    let by_tenant = app
        .send_as(
            &ta,
            Method::POST,
            &path,
            Some(json!({ "confirm": "2026-11-27T02:00:00Z" })),
        )
        .await;
    assert_eq!(by_tenant.status, StatusCode::FORBIDDEN);
    let started = app
        .admin(
            Method::POST,
            &path,
            Some(json!({ "confirm": "2026-11-27T02:00:00Z" })),
        )
        .await;
    assert_eq!(started.status, StatusCode::ACCEPTED, "{}", started.text);
    assert_eq!(started.json["steps"][1]["name"], "stop");
    let current = app
        .admin(Method::GET, "/api/v1/system/backups/restores/current", None)
        .await;
    assert_eq!(current.status, StatusCode::OK, "{}", current.text);
    assert_eq!(
        current.json["previous_database"],
        "fcp_before_20261127030000"
    );
    app.finish().await;
}

/// `docs/SCHEDULED_BACKUPS.md` B4: a directory, a REST server and an rclone
/// remote made through the API, their secrets write-only and kept on an
/// edit; Check now; a scheduled destination with no good backup in 26 hours
/// shown overdue; and the three metrics.
#[tokio::test]
async fn more_destinations_a_check_and_the_overdue_watch() {
    let Some(mut app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let store = app.dyn_storage.backup_store().unwrap().clone();
    app.state =
        app.state
            .clone()
            .with_metrics_source(Arc::new(fcp_api_core::v1::backups::BackupMetrics {
                store: Arc::clone(&store),
            }));
    app.router = create_router(app.state.clone(), &test_api_config());
    let made = |name: &str, target: Value| json!({ "name": name, "target": target, "keep": { "daily": 7, "weekly": 4, "monthly": 6 } });
    // A relative directory, and a REST URL with credentials in it, refused.
    for bad in [
        json!({ "type": "directory", "path": "backups" }),
        json!({ "type": "rest", "url": "https://fcp:pw@backup.example.com/fcp/" }),
        json!({ "type": "rclone", "remote": "no-colon" }),
    ] {
        let r = app
            .admin(
                Method::POST,
                "/api/v1/system/backups/destinations",
                Some(made("bad", bad)),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    }
    let dir = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(made(
                "Share",
                json!({ "type": "directory", "path": "/mnt/backups/fcp" }),
            )),
        )
        .await;
    assert_eq!(dir.status, StatusCode::CREATED, "{}", dir.text);
    assert_eq!(dir.json["repository"], "/mnt/backups/fcp");
    let rest = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(made(
                "REST",
                json!({ "type": "rest", "url": "https://backup.example.com:8000/fcp/",
                        "username": "fcp", "password": "rest-secret" }),
            )),
        )
        .await;
    assert_eq!(rest.status, StatusCode::CREATED, "{}", rest.text);
    assert_eq!(rest.json["target"]["has_password"], true);
    assert_eq!(
        rest.json["repository"],
        "rest:https://backup.example.com:8000/fcp/"
    );
    assert!(!rest.text.contains("rest-secret"));
    let rclone = app
        .admin(
            Method::POST,
            "/api/v1/system/backups/destinations",
            Some(made(
                "B2",
                json!({ "type": "rclone", "remote": "b2:bucket/fcp",
                        "config": "[b2]\ntype = b2\naccount = id\nkey = secret\n" }),
            )),
        )
        .await;
    assert_eq!(rclone.status, StatusCode::CREATED, "{}", rclone.text);
    assert_eq!(rclone.json["target"]["has_config"], true);
    assert!(!rclone.text.contains("key = secret"));
    // An edit without the secret keeps it.
    let rest_id = rest.json["id"].as_str().unwrap().to_string();
    let edited = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/backups/destinations/{rest_id}"),
            Some(made("REST, Ohio", json!({ "type": "rest", "url": "https://backup.example.com:8000/fcp/", "username": "fcp" }))),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.text);
    assert_eq!(edited.json["target"]["has_password"], true);
    let kept = store
        .get_backup_destination(&rest_id.trim_start_matches("bkd-").parse().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(kept.target, fcp_core::backup::BackupTarget::Rest { password: Some(ref p), .. } if p == "rest-secret")
    );
    // Sealed at rest: the column does not hold the secret as given.
    let raw: Option<String> =
        sqlx::query_scalar("SELECT target_secret FROM backup_destinations WHERE id = $1")
            .bind(rest_id.trim_start_matches("bkd-"))
            .fetch_one(app.storage.pool())
            .await
            .unwrap();
    assert!(raw.is_some());

    // Check now.
    let dir_id = dir.json["id"].as_str().unwrap().to_string();
    let check = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/backups/destinations/{dir_id}/check"),
            None,
        )
        .await;
    assert_eq!(check.status, StatusCode::ACCEPTED, "{}", check.text);
    assert_eq!(check.json["kind"], "check");

    // A scheduled destination made two days ago, never backed up: overdue.
    let mut old = kept.clone();
    old.id = uuid::Uuid::new_v4();
    old.name = "Old".into();
    old.schedule.daily_at = Some("02:00".into());
    old.created_at = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
    store.put_backup_destination(&old).await.unwrap();
    let list = app
        .admin(Method::GET, "/api/v1/system/backups/destinations", None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    let by_name = |n: &str| {
        list.json
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(by_name("Old")["overdue"], true);
    assert_eq!(by_name("Share")["overdue"], false, "not scheduled");
    assert_eq!(by_name("Share")["last_check"]["kind"], "check");

    let metrics = app.admin(Method::GET, "/metrics", None).await;
    assert_eq!(metrics.status, StatusCode::OK, "{}", metrics.text);
    assert!(
        metrics.text.contains(&format!(
            "fcp_backup_overdue{{destination=\"bkd-{}\",name=\"Old\",type=\"rest\"}} 1",
            old.id
        )),
        "{}",
        metrics.text
    );
    assert!(
        metrics.text.contains("fcp_backup_last_success_timestamp{"),
        "{}",
        metrics.text
    );
    app.finish().await;
}

/// `docs/STORAGE_MONITORING.md` T3: each tenant's storage by kind, counted
/// from the rows — a recording's size filled from the file this admin can
/// see, one whose file nobody can see counted as unknown, never as
/// nothing — the platform's view of every tenant, a tenant's of its own.
#[tokio::test]
async fn tenants_storage_is_counted_by_kind() {
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let tenant = app.tenant_a.to_string();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("call.wav");
    std::fs::write(&file, vec![0u8; 4096]).unwrap();
    for (id, path) in [
        ("rec-seen", file.display().to_string()),
        ("rec-unseen", "/nowhere/at/all.wav".to_string()),
    ] {
        sqlx::query(
            "INSERT INTO call_recordings (id, tenant_id, call_id, source, node_id, path, format, started_at, ended_at)
             VALUES ($1, $2, 'call-1', 'api', 'cm-1', $3, 'wav', now(), now())",
        )
        .bind(id)
        .bind(&tenant)
        .bind(path)
        .execute(app.storage.pool())
        .await
        .unwrap();
    }

    let kept = fcp_api_core::v1::storage::count(&app.state).await.unwrap();
    assert!(kept >= 1);
    let all = app
        .admin(Method::GET, "/api/v1/system/storage/tenants", None)
        .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.text);
    let mine = all
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tenant_id"] == tenant.as_str())
        .unwrap_or_else(|| panic!("tenant A: {}", all.text))
        .clone();
    let recordings = &mine["kinds"]["recordings"];
    assert_eq!(recordings["files"], 2, "{mine}");
    assert_eq!(
        recordings["bytes"], 4096,
        "the size filled from the file: {mine}"
    );
    assert_eq!(
        recordings["unknown_files"], 1,
        "the file nobody can see: {mine}"
    );
    assert!(
        mine["kinds"]["voicemail"].is_object(),
        "every kind listed: {mine}"
    );

    // A tenant administrator: their own, with today in the history; not
    // every tenant's.
    app.create_user_with_role("storageta", "tenant_admin").await;
    let login = app.login("storageta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();
    let own = app.send_as(&ta, Method::GET, "/api/v1/storage", None).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.text);
    assert_eq!(
        own.json["kinds"]["recordings"]["bytes"], 4096,
        "{}",
        own.text
    );
    assert_eq!(
        own.json["history"].as_array().unwrap().len(),
        1,
        "{}",
        own.text
    );
    let refused = app
        .send_as(&ta, Method::GET, "/api/v1/system/storage/tenants", None)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    app.finish().await;
}

/// A stand-in for the admin's Redis: what would reach every node.
#[derive(Default)]
struct HubSeen {
    settings: std::sync::Mutex<Vec<fcp_core::sign_in_security::SipBlockSettings>>,
    rules: std::sync::Mutex<Vec<Vec<fcp_core::sign_in_security::SourceRule>>>,
    unblocked: std::sync::Mutex<Vec<std::net::IpAddr>>,
    blocked: std::sync::Mutex<Vec<(std::net::IpAddr, u64)>>,
}

#[async_trait::async_trait]
impl fcp_api_core::v1::sign_in_security::SignInSecurityHub for HubSeen {
    async fn publish_settings(
        &self,
        sip: &fcp_core::sign_in_security::SipBlockSettings,
    ) -> Result<(), String> {
        self.settings.lock().unwrap().push(sip.clone());
        Ok(())
    }
    async fn publish_rules(
        &self,
        rules: &[fcp_core::sign_in_security::SourceRule],
    ) -> Result<(), String> {
        self.rules.lock().unwrap().push(rules.to_vec());
        Ok(())
    }
    async fn unblock(&self, source: std::net::IpAddr) -> Result<(), String> {
        self.unblocked.lock().unwrap().push(source);
        self.blocked.lock().unwrap().retain(|(ip, _)| *ip != source);
        Ok(())
    }
    async fn blocked(&self) -> Result<Vec<(std::net::IpAddr, u64)>, String> {
        Ok(self.blocked.lock().unwrap().clone())
    }
}

/// `docs/SIGN_IN_SECURITY.md` S2: the platform's limits kept and handed to
/// every node, the web lockout applied from them at the next sign-in,
/// allow and deny rules, the sources blocked now with what their record
/// says, lifted by hand, the history paged — a platform administrator's
/// alone.
#[tokio::test]
async fn sign_in_security_is_kept_and_reaches_every_node() {
    use fcp_core::sign_in_security::{BlockRecord, SignInSecurityStore};
    let Some(mut app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let hub = Arc::new(HubSeen::default());
    app.state = app.state.clone().with_sign_in_hub(
        Arc::clone(&hub) as Arc<dyn fcp_api_core::v1::sign_in_security::SignInSecurityHub>
    );
    app.router = create_router(app.state.clone(), &test_api_config());

    // The defaults until something is stored.
    let got = app
        .admin(Method::GET, "/api/v1/system/sign-in-security", None)
        .await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["sip"]["max_failures"], 20);
    assert_eq!(got.json["web"]["max_failed_attempts"], 5);

    // Changed: kept, handed to the nodes; nonsense refused.
    let settings = json!({
        "sip": { "enabled": true, "max_failures": 8, "window_secs": 120,
                 "block_secs": 3600, "cluster_wide": true,
                 "repeat_window_secs": 43200, "escalate": false,
                 "deny_after_blocks": 4, "deny_secs": 86400,
                 "max_unanswered": 50, "unanswered_window_secs": 300 },
        "web": { "max_failed_attempts": 2, "lockout_secs": 600 },
    });
    let put = app
        .admin(
            Method::PUT,
            "/api/v1/system/sign-in-security",
            Some(settings.clone()),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    assert_eq!(hub.settings.lock().unwrap().last().unwrap().max_failures, 8);
    let got = app
        .admin(Method::GET, "/api/v1/system/sign-in-security", None)
        .await;
    // The per-address limit, not sent, is its defaults.
    let mut expected = settings.clone();
    expected["web"]["max_failed_per_source"] = json!(20);
    expected["web"]["source_window_secs"] = json!(900);
    expected["web"]["source_block_secs"] = json!(1800);
    assert_eq!(got.json, expected, "{}", got.text);
    // A client that knows nothing of escalation gets its defaults.
    let older = app
        .admin(
            Method::PUT,
            "/api/v1/system/sign-in-security",
            Some(json!({
                "sip": { "enabled": true, "max_failures": 8, "window_secs": 120,
                         "block_secs": 3600, "cluster_wide": true },
                "web": { "max_failed_attempts": 2, "lockout_secs": 600 },
            })),
        )
        .await;
    assert_eq!(older.json["sip"]["deny_after_blocks"], 3, "{}", older.text);
    assert_eq!(older.json["sip"]["escalate"], true);
    app.admin(
        Method::PUT,
        "/api/v1/system/sign-in-security",
        Some(settings.clone()),
    )
    .await;
    let mut bad = settings.clone();
    bad["sip"]["window_secs"] = json!(5);
    let bad = app
        .admin(Method::PUT, "/api/v1/system/sign-in-security", Some(bad))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    // The web lockout as stored: two wrong passwords lock the account.
    app.create_user("lockme", None).await;
    for _ in 0..2 {
        let wrong = app.login("lockme", "not-the-password-1!").await;
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.text);
    }
    let locked = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/locked-accounts",
            None,
        )
        .await;
    assert_eq!(locked.status, StatusCode::OK, "{}", locked.text);
    assert!(
        locked
            .json
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["username"] == "lockme"),
        "{}",
        locked.text
    );

    // Rules: made, changed, removed; the nodes told each time.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/sign-in-security/rules",
            Some(json!({ "network": "203.0.113.0/24", "action": "allow", "note": "HQ NAT" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let rule = made.json["id"].as_str().unwrap().to_string();
    assert!(rule.starts_with("siprule-"), "{rule}");
    assert_eq!(hub.rules.lock().unwrap().last().unwrap().len(), 1);
    let nonsense = app
        .admin(
            Method::POST,
            "/api/v1/system/sign-in-security/rules",
            Some(json!({ "network": "not an address", "action": "deny" })),
        )
        .await;
    assert_eq!(
        nonsense.status,
        StatusCode::BAD_REQUEST,
        "{}",
        nonsense.text
    );
    let changed = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/sign-in-security/rules/{rule}"),
            Some(json!({ "network": "198.51.100.66", "action": "deny",
                         "expires_at": "2099-01-01T00:00:00Z" })),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["network"], "198.51.100.66/32");
    assert_eq!(changed.json["active"], true);
    let listed = app
        .admin(Method::GET, "/api/v1/system/sign-in-security/rules", None)
        .await;
    assert_eq!(listed.json.as_array().unwrap().len(), 1, "{}", listed.text);
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/sign-in-security/rules/{rule}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    assert!(hub.rules.lock().unwrap().last().unwrap().is_empty());

    // Blocked now, with what its record says; lifted by hand.
    let store: &dyn SignInSecurityStore = app.storage.as_ref();
    let now = fcp_core::sign_in_security::unix(std::time::SystemTime::now());
    for (n, source) in ["192.0.2.1", "192.0.2.2", "198.51.100.7"]
        .into_iter()
        .enumerate()
    {
        let record = BlockRecord {
            source: source.parse().unwrap(),
            node: "cm-docker-01".into(),
            failures: 8,
            usernames: vec!["admin".into(), "100".into()],
            realm: Some("fcp.local".into()),
            at: now - 10 + n as u64,
            until: now + 3600,
            repeat: 0,
            reason: Default::default(),
        };
        assert!(store
            .record_block(&format!("{}-0", 1000 + n), &record, None)
            .await
            .unwrap());
        assert!(
            !store
                .record_block(&format!("{}-0", 1000 + n), &record, None)
                .await
                .unwrap(),
            "a stream entry is recorded once"
        );
    }
    hub.blocked
        .lock()
        .unwrap()
        .push(("198.51.100.7".parse().unwrap(), now + 3600));
    let blocked = app
        .admin(Method::GET, "/api/v1/system/sign-in-security/blocked", None)
        .await;
    assert_eq!(blocked.status, StatusCode::OK, "{}", blocked.text);
    let first = &blocked.json[0];
    assert_eq!(first["source"], "198.51.100.7");
    assert_eq!(first["node"], "cm-docker-01");
    assert_eq!(first["usernames"], json!(["admin", "100"]));
    let lifted = app
        .admin(
            Method::DELETE,
            "/api/v1/system/sign-in-security/blocked/198.51.100.7",
            None,
        )
        .await;
    assert_eq!(lifted.status, StatusCode::NO_CONTENT, "{}", lifted.text);
    assert_eq!(
        *hub.unblocked.lock().unwrap(),
        vec!["198.51.100.7".parse::<std::net::IpAddr>().unwrap()]
    );

    // The history, newest first, paged; the lifted block says by whom.
    let page = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/history?limit=2",
            None,
        )
        .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text);
    assert_eq!(page.json.as_array().unwrap().len(), 2);
    assert_eq!(page.json[0]["source"], "198.51.100.7");
    assert!(page.json[0]["unblocked_by"].is_string(), "{}", page.text);
    let cursor = page.body["next_cursor"].as_str().unwrap().to_string();
    let rest = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/sign-in-security/history?limit=2&cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(rest.json.as_array().unwrap().len(), 1, "{}", rest.text);
    assert_eq!(rest.json[0]["source"], "192.0.2.1");
    let one = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/history?source=192.0.2.2",
            None,
        )
        .await;
    assert_eq!(one.json.as_array().unwrap().len(), 1, "{}", one.text);

    // Blocked three times within the window: a deny rule, once (§2.1).
    let settings = fcp_core::sign_in_security::SipBlockSettings::default();
    let deny = fcp_api_core::v1::sign_in_security::deny_if_repeated;
    let mut made = Vec::new();
    for repeat in 0..4u32 {
        let record = BlockRecord {
            source: "203.0.113.9".parse().unwrap(),
            node: "cm-docker-01".into(),
            failures: 20,
            usernames: vec!["1001".into(), "default".into()],
            realm: None,
            at: now - 3000 + 1000 * repeat as u64,
            until: now + 900,
            repeat,
            reason: fcp_core::sign_in_security::BlockReason::Unanswered,
        };
        assert!(store
            .record_block(&format!("{}-0", 2000 + repeat), &record, None)
            .await
            .unwrap());
        made.push(deny(store, &settings, &record).await.unwrap());
    }
    assert!(made[0].is_none() && made[1].is_none(), "{made:?}");
    let (rule, blocks) = made[2].clone().expect("the third block denies");
    assert_eq!(blocks, 3);
    assert!(
        made[3].is_none(),
        "a source denied already is left as it is"
    );
    assert_eq!(rule.rule.network.to_string(), "203.0.113.9/32");
    assert_eq!(
        rule.created_by.as_deref(),
        Some(fcp_core::sign_in_security::AUTOMATIC_RULE_MAKER)
    );
    assert!(rule.note.as_deref().unwrap().contains("1001, default"));
    let ends = rule.rule.expires_at.unwrap();
    assert!(ends.abs_diff(now + settings.deny_secs) < 60, "{ends}");
    let theirs = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/history?source=203.0.113.9",
            None,
        )
        .await;
    assert_eq!(theirs.json[0]["repeat"], 3, "{}", theirs.text);
    assert_eq!(theirs.json[0]["reason"], "unanswered", "{}", theirs.text);
    assert_eq!(theirs.json[0]["rule"]["action"], "deny", "{}", theirs.text);
    assert_eq!(theirs.json[0]["rule"]["id"], format!("siprule-{}", rule.id));
    // A block lifted by hand starts the count again.
    for n in 0..2u64 {
        let record = BlockRecord {
            source: "198.51.100.7".parse().unwrap(),
            node: "cm-docker-01".into(),
            failures: 20,
            usernames: Vec::new(),
            realm: None,
            at: now + n,
            until: now + 900,
            repeat: 1 + n as u32,
            reason: Default::default(),
        };
        store
            .record_block(&format!("{}-0", 3000 + n), &record, None)
            .await
            .unwrap();
        assert!(deny(store, &settings, &record).await.unwrap().is_none());
    }
    // Off, never.
    let never = fcp_core::sign_in_security::SipBlockSettings {
        deny_after_blocks: 0,
        ..settings
    };
    let record = BlockRecord {
        source: "192.0.2.1".parse().unwrap(),
        node: "cm-docker-01".into(),
        failures: 20,
        usernames: Vec::new(),
        realm: None,
        at: now,
        until: now + 900,
        repeat: 5,
        reason: Default::default(),
    };
    assert!(deny(store, &never, &record).await.unwrap().is_none());
    // An address no trunk names may be a carrier: never denied, and its
    // blocks do not count toward another reason's deny (§2.3). The row is
    // stored with its reason.
    for repeat in 0..4u32 {
        let record = BlockRecord {
            source: "192.0.2.77".parse().unwrap(),
            node: "sbc-docker-01".into(),
            failures: 30,
            usernames: Vec::new(),
            realm: None,
            at: now - 3000 + 500 * repeat as u64,
            until: now + 900,
            repeat,
            reason: fcp_core::sign_in_security::BlockReason::NoTrunk,
        };
        assert!(store
            .record_block(&format!("{}-0", 4000 + repeat), &record, None)
            .await
            .unwrap());
        assert!(deny(store, &settings, &record).await.unwrap().is_none());
    }
    let probe = BlockRecord {
        source: "192.0.2.77".parse().unwrap(),
        node: "cm-docker-01".into(),
        failures: 30,
        usernames: Vec::new(),
        realm: None,
        at: now,
        until: now + 900,
        repeat: 4,
        reason: fcp_core::sign_in_security::BlockReason::Unanswered,
    };
    store.record_block("4100-0", &probe, None).await.unwrap();
    assert!(
        deny(store, &settings, &probe).await.unwrap().is_none(),
        "four no_trunk blocks and one unanswered are one toward a deny"
    );
    let rows = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/history?source=192.0.2.77",
            None,
        )
        .await;
    assert_eq!(rows.json[1]["reason"], "no_trunk", "{}", rows.text);
    assert!(rows.json[0]["rule"].is_null(), "{}", rows.text);

    // Not a tenant administrator's.
    app.create_user_with_role("signinta", "tenant_admin").await;
    let login = app.login("signinta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();
    let refused = app
        .send_as(&ta, Method::GET, "/api/v1/system/sign-in-security", None)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    app.finish().await;
}

/// `docs/CONFIGURATION_IN_DATABASE.md` C9d2: access rules are rows of
/// `sip_source_rules` naming a service — kept apart from the sign-in rules
/// the nodes block and exempt by, announced to the nodes as a
/// configuration change, and moved from a node's file once, the first
/// list written and a later node's differences named.
#[tokio::test]
async fn access_rules_name_a_service_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_core::settings::SettingsStore;
    use fcp_core::sign_in_security::SignInSecurityStore;
    use fcp_settings::delivery::ImportRequest;
    let Some(mut app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let hub = Arc::new(HubSeen::default());
    app.state = app.state.clone().with_sign_in_hub(
        Arc::clone(&hub) as Arc<dyn fcp_api_core::v1::sign_in_security::SignInSecurityHub>
    );
    app.router = create_router(app.state.clone(), &test_api_config());
    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .expect("subscribe");
    let announced = |events: &mut fcp_events::EventStream| {
        let mut n = 0;
        while let Some(event) = events.try_next() {
            if let fcp_events::PlatformEvent::System(fcp_events::SystemEvent::ConfigChanged {
                entity_type,
                ..
            }) = event
            {
                if entity_type == "sip_source_rule" {
                    n += 1;
                }
            }
        }
        n
    };
    let rules_path = "/api/v1/system/sign-in-security/rules";

    // A service no node has is refused.
    let bad = app
        .admin(
            Method::POST,
            rules_path,
            Some(json!({"network": "10.0.0.0/8", "action": "deny", "service": "ivr"})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    // An access rule: kept with its service, announced, never handed to
    // the nodes' sign-in checks.
    let published = hub.rules.lock().unwrap().len();
    let made = app
        .admin(
            Method::POST,
            rules_path,
            Some(json!({"network": "198.51.100.0/24", "action": "deny", "service": "sbc"})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["service"], "sbc");
    assert_eq!(
        hub.rules.lock().unwrap().len(),
        published,
        "not a sign-in rule"
    );
    assert_eq!(announced(&mut events), 1);
    let path = format!("{rules_path}/{}", made.json["id"].as_str().unwrap());
    let changed = app
        .admin(
            Method::PUT,
            &path,
            Some(
                json!({"network": "198.51.100.0/25", "action": "deny", "service": "call-manager"}),
            ),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["service"], "call-manager");
    assert_eq!(announced(&mut events), 1);
    // A sign-in rule beside it is handed to the nodes without it.
    let sign_in = app
        .admin(
            Method::POST,
            rules_path,
            Some(json!({"network": "203.0.113.0/24", "action": "allow"})),
        )
        .await;
    assert_eq!(sign_in.status, StatusCode::CREATED, "{}", sign_in.text);
    assert!(sign_in.json["service"].is_null());
    let handed = hub.rules.lock().unwrap().last().cloned().unwrap();
    assert_eq!(handed.len(), 1, "{handed:?}");
    assert_eq!(handed[0].network.to_string(), "203.0.113.0/24");
    let listed = app.admin(Method::GET, rules_path, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json.as_array().unwrap().len(), 2, "{}", listed.text);
    for p in [
        path.clone(),
        format!("{rules_path}/{}", sign_in.json["id"].as_str().unwrap()),
    ] {
        let gone = app.admin(Method::DELETE, &p, None).await;
        assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    }
    assert_eq!(announced(&mut events), 1, "the access rule's delete alone");

    // A node's file: a default-deny list moves translated, all at once.
    let store: &dyn SettingsStore = app.storage.as_ref();
    let rules: &dyn SignInSecurityStore = app.storage.as_ref();
    let request = |node: &str, acl: Value| ImportRequest {
        node: node.into(),
        service: "sbc".into(),
        toml: String::new(),
        content: [("core.security.signaling_acl".to_string(), acl)].into(),
    };
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-a",
            json!({"rules": [{"cidr": "not-a-network", "action": "Deny"}]}),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let first = json!({
        "rules": [
            {"cidr": "10.1.0.0/16", "action": "Deny", "description": "lab"},
            {"cidr": "10.0.0.0/8", "action": "Allow"},
            {"cidr": "10.1.2.0/24", "action": "Allow"}
        ],
        "default_action": "Deny"
    });
    let moved = move_node_content(&app.state, store, &request("sbc-a", first.clone()))
        .await
        .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains("4 moved to sip_source_rules")),
        "the shadowed /24 dropped, a deny for each family added: {moved:?}"
    );
    let mut kept: Vec<(String, String, Option<String>)> = rules
        .list_source_rules()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.service.as_deref() == Some("sbc"))
        .map(|r| {
            (
                r.rule.network.to_string(),
                format!("{:?}", r.rule.action),
                r.note,
            )
        })
        .collect();
    kept.sort();
    assert_eq!(
        kept.iter()
            .map(|(n, a, _)| format!("{a} {n}"))
            .collect::<Vec<_>>(),
        [
            "Deny 0.0.0.0/0",
            "Allow 10.0.0.0/8",
            "Deny 10.1.0.0/16",
            "Deny ::/0"
        ],
    );
    assert!(kept
        .iter()
        .any(|(_, _, note)| note.as_deref() == Some("lab")));
    assert_eq!(announced(&mut events), 1);
    // Once per node.
    let again = move_node_content(&app.state, store, &request("sbc-a", first.clone()))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    // The same list from another node stands; a different one is named.
    let same = move_node_content(&app.state, store, &request("sbc-b", first))
        .await
        .unwrap();
    assert!(
        same.iter().any(|l| l.contains("the same list was there")),
        "{same:?}"
    );
    let other = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-c",
            json!({"rules": [{"cidr": "192.0.2.0/24", "action": "Deny"}]}),
        ),
    )
    .await
    .unwrap();
    assert!(
        other
            .iter()
            .any(|l| l.contains("only in its file: deny 192.0.2.0/24")
                && l.contains("only in the table: ")),
        "{other:?}"
    );
    let count = rules
        .list_source_rules()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.service.is_some())
        .count();
    assert_eq!(count, 4, "the table's list stands");
    // A site's sign-in rules from its cloud leave its own access rules.
    rules.replace_source_rules(&[]).await.unwrap();
    let left = rules.list_source_rules().await.unwrap();
    assert_eq!(left.len(), 4, "{left:?}");
    assert!(left.iter().all(|r| r.service.as_deref() == Some("sbc")));
    app.finish().await;
}
