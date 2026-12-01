//! Sign-in security at a site (`docs/SIGN_IN_SECURITY.md` S4): the
//! platform's limits and rules, set in the cloud, reach the site's database
//! with the answer to its link's heartbeat; a block the site's admin
//! recorded ships up and is the site's in the cloud's history. Gated on
//! `FCP_TEST_DATABASE_URL`.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_core::sign_in_security::{BlockRecord, SignInSecurityStore};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::TestDatabase;
use serde_json::json;
use std::time::Duration;

const SOON: Duration = Duration::from_secs(30);

#[tokio::test]
async fn limits_and_rules_go_down_and_blocks_come_up() {
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");
    let site = PostgresStorage::new(PostgresConfig {
        connection_string: site_db.url().to_string(),
        read_replica_url: None,
        max_replica_lag: Duration::from_secs(5),
        max_connections: 4,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    })
    .await
    .unwrap();

    // Set in the cloud.
    let settings = json!({
        "sip": { "enabled": true, "max_failures": 7, "window_secs": 60,
                 "block_secs": 1800, "cluster_wide": true },
        "web": { "max_failed_attempts": 4, "lockout_secs": 900 },
    });
    let (code, body) = cloud
        .admin_call(
            "PUT",
            "/api/v1/system/sign-in-security",
            true,
            Some(&settings.to_string()),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = cloud
        .admin_call(
            "POST",
            "/api/v1/system/sign-in-security/rules",
            true,
            Some(
                &json!({ "network": "203.0.113.0/24", "action": "allow", "note": "HQ" })
                    .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 201, "{body}");

    // Down: the site's database holds them.
    eventually("the cloud's limits and rules at the site", SOON, || async {
        let settings = site.get_sign_in_security().await.unwrap();
        let rules = site.list_source_rules().await.unwrap();
        settings.is_some_and(|s| s.sip.max_failures == 7 && s.web.max_failed_attempts == 4)
            && rules.len() == 1
    })
    .await;

    // Up: a block the site's admin recorded is the site's in the cloud.
    let now = fcp_core::sign_in_security::unix(std::time::SystemTime::now());
    let block = BlockRecord {
        source: "198.51.100.44".parse().unwrap(),
        node: "site-call-manager".into(),
        failures: 7,
        usernames: vec!["admin".into()],
        realm: Some("site.example".into()),
        at: now,
        until: now + 1800,
        repeat: 0,
        reason: Default::default(),
    };
    assert!(site
        .record_block("1700000000000-0", &block, None)
        .await
        .unwrap());
    let history = "/api/v1/system/sign-in-security/history?source=198.51.100.44";
    eventually("the site's block in the cloud's history", SOON, || async {
        let (code, body) = cloud.admin_call("GET", history, true, None).await;
        assert_eq!(code, 200, "{body}");
        body["data"].as_array().is_some_and(|l| {
            l.iter()
                .any(|b| b["site_id"] == cloud.site_id && b["usernames"] == json!(["admin"]))
        })
    })
    .await;
    cloud.finish().await;
}

/// PINs at a site (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7): the platform's
/// default PIN policy, set in the cloud, reaches the site's database with
/// the heartbeat's answer; a PIN lockout counted at the site ships up as
/// the site's, and again when it is lifted there.
#[tokio::test]
async fn the_pin_policy_goes_down_and_pin_lockouts_come_up() {
    use fcp_core::sign_in_security::{LockoutKind, LockoutRecord};
    use fcp_core::storage::VoicemailStore;
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");
    let site = PostgresStorage::new(PostgresConfig {
        connection_string: site_db.url().to_string(),
        read_replica_url: None,
        max_replica_lag: Duration::from_secs(5),
        max_connections: 4,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    })
    .await
    .unwrap();

    // Down: the platform's default.
    let policy = json!({ "max_failed_attempts": 5, "lockout_secs": 0, "min_length": 6,
                         "max_length": 10, "reject_trivial": true,
                         "reject_extension": true, "attempts_per_call": 2 });
    let (code, body) = cloud
        .admin_call(
            "PUT",
            "/api/v1/system/voicemail/pin-policy",
            true,
            Some(&policy.to_string()),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    eventually("the cloud's PIN policy at the site", SOON, || async {
        site.platform_voicemail_pin_policy()
            .await
            .unwrap()
            .is_some_and(|p| p.max_failed_attempts == 5 && p.attempts_per_call == 2)
    })
    .await;

    // Up: a mailbox locked at the site, until someone unlocks it.
    let tenant: fcp_core::TenantId = cloud.tenant_id.parse().unwrap();
    let now = fcp_core::sign_in_security::unix(std::time::SystemTime::now());
    site.record_lockout(&LockoutRecord {
        kind: LockoutKind::VoicemailPin,
        tenant_id: Some(tenant),
        user_id: None,
        username: Some("2001".into()),
        source_ips: vec!["+15125550199".into()],
        usernames: Vec::new(),
        attempts: 5,
        locked_at: now,
        locked_until: None,
    })
    .await
    .unwrap();
    let history = "/api/v1/system/sign-in-security/lockouts?kind=voicemail_pin";
    eventually(
        "the site's lockout in the cloud's history",
        SOON,
        || async {
            let (code, body) = cloud.admin_call("GET", history, true, None).await;
            assert_eq!(code, 200, "{body}");
            body["data"].as_array().is_some_and(|l| {
                l.iter().any(|r| {
                    r["site_id"] == cloud.site_id
                        && r["username"] == "2001"
                        && r["running"] == true
                        && r["locked_until"].is_null()
                })
            })
        },
    )
    .await;

    // Lifted at the site: lifted in the cloud, still one row.
    site.mark_lockout_lifted(
        LockoutKind::VoicemailPin,
        Some(&tenant),
        "2001",
        Some("site admin"),
    )
    .await
    .unwrap();
    eventually("the lifting in the cloud's history", SOON, || async {
        let (_, body) = cloud.admin_call("GET", history, true, None).await;
        let rows: Vec<_> = body["data"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter(|r| r["site_id"] == cloud.site_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        rows.len() == 1 && rows[0]["unlocked_by"] == "site admin"
    })
    .await;
    cloud.finish().await;
}
