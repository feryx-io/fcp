//! Email at a site (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7, E3): the
//! platform's relay reaches the site's database with the heartbeat's
//! answer and the tenant's own with its slice, each password opened by the
//! cloud and sealed again at the site; a message left at the site is
//! emailed by the site's link, through the tenant's relay, its audio read
//! where the link mounts the call manager's volume; the tenant's relay
//! removed in the cloud is removed at the site. Gated on
//! `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_core::email_delivery::{DeliveryFilter, DeliveryScope, DeliveryStatus, EmailDeliveryStore};
use fcp_core::email_relay::EmailRelayStore;
use fcp_core::storage::{CredentialStore, VoicemailStore};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::{SmtpSink, TestDatabase};
use serde_json::json;
use std::time::{Duration, SystemTime};

const SOON: Duration = Duration::from_secs(30);

#[tokio::test]
async fn relays_go_down_and_a_sites_voicemail_is_emailed_there() {
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let Some(site_redis) = fcp_testkit::cluster::private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    // The call manager's /app/data, as the link mounts it.
    let files = tempfile::tempdir().unwrap();
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        site_redis_url: Some(site_redis.clone()),
        site_voicemail_email: Some(format!(
            "files_from = \"/app/data\"\nfiles_at = \"{}\"\ninterval_secs = 1\ntranscription_wait_secs = 1",
            files.path().display()
        )),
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
    let tenant: fcp_core::TenantId = cloud.tenant_id.parse().unwrap();
    let platform_sink = SmtpSink::start().await;
    let tenant_sink = SmtpSink::start().await;

    // Down: the platform's relay and the tenant's own, passwords included.
    let relay = |sink: &SmtpSink, password: &str, from: &str| {
        json!({ "host": sink.host(), "port": sink.port(), "security": "none",
                "username": "mailer", "password": password, "from_address": from })
        .to_string()
    };
    let (code, body) = cloud
        .admin_call(
            "PUT",
            "/api/v1/system/email/relay",
            false,
            Some(&relay(&platform_sink, "pw-platform", "pbx@cloud.example")),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = cloud
        .admin_call(
            "PUT",
            "/api/v1/email/relay",
            true,
            Some(&relay(&tenant_sink, "pw-tenant", "phones@acme.example")),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    eventually("both relays at the site", SOON, || async {
        let platform = site.get_email_relay(None).await.unwrap();
        let own = site.get_email_relay(Some(&tenant)).await.unwrap();
        platform.is_some_and(|p| {
            p.relay.port == platform_sink.port()
                && p.relay.password.as_deref() == Some("pw-platform")
        }) && own.is_some_and(|o| {
            o.relay.port == tenant_sink.port() && o.relay.password.as_deref() == Some("pw-tenant")
        })
    })
    .await;

    // The test's sink takes mail without signing in: the tenant's relay
    // changed to none, and the change reaches the site too.
    let (code, body) = cloud
        .admin_call(
            "PUT",
            "/api/v1/email/relay",
            true,
            Some(
                &json!({ "host": tenant_sink.host(), "port": tenant_sink.port(),
                         "security": "none", "username": "", "password": "",
                         "from_address": "phones@acme.example" })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    eventually(
        "the tenant's relay without sign-in at the site",
        SOON,
        || async {
            site.get_email_relay(Some(&tenant))
                .await
                .unwrap()
                .is_some_and(|o| o.relay.username.is_none() && o.relay.password.is_none())
        },
    )
    .await;

    // A message left at the site, for a mailbox that asks for email.
    let user: fcp_core::storage::User = serde_json::from_value(json!({
        "username": "sitealice", "password": "x", "tenant_id": tenant,
        "display_name": "Site Alice", "extension": "2001", "enabled": true,
        "created_at": 1_789_000_000u64, "updated_at": 1_789_000_000u64,
    }))
    .unwrap();
    site.put_user(user.clone()).await.unwrap();
    let mut mailbox =
        fcp_core::VoicemailMailbox::new(tenant, user.id, None, "2001".into(), "1234".into());
    mailbox.email_notification = true;
    mailbox.email_address = Some("alice@acme.example".into());
    mailbox.attach_audio = true;
    site.put_mailbox(mailbox.clone()).await.unwrap();
    std::fs::create_dir_all(files.path().join("recordings")).unwrap();
    std::fs::write(
        files.path().join("recordings/vm-site.wav"),
        b"RIFF-site-audio",
    )
    .unwrap();
    let message = fcp_core::VoicemailMessage::new(
        mailbox.id.clone(),
        "sip:+15125550111@site.example".into(),
        12,
        "/app/data/recordings/vm-site.wav".into(),
    );
    site.put_message(message.clone()).await.unwrap();
    let site_bus = fcp_storage_redis::event_bus::RedisEventBus::new(
        fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: site_redis.clone(),
            key_prefix: "fcp:".to_string(),
        })
        .await
        .unwrap(),
        "acme-hq-cm".to_string(),
    );
    site_bus
        .publish_many_from(
            "acme-hq-cm",
            vec![fcp_events::PlatformEvent::Voicemail(
                fcp_events::VoicemailEvent::MessageRecorded {
                    tenant_id: Some(tenant),
                    call_id: fcp_core::CallId::new(),
                    mailbox_id: mailbox.id.clone(),
                    message_id: message.id.clone(),
                    caller: message.caller.clone(),
                    duration_secs: 12,
                    timestamp: SystemTime::now(),
                },
            )],
        )
        .await
        .unwrap();

    // Sent at the site, through the tenant's own relay, with its audio.
    for _ in 0..30 {
        if !tenant_sink.received().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if tenant_sink.received().is_empty() {
        let status = reqwest::get(format!("http://127.0.0.1:{}/status", cloud.link_health))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let rows = site
            .list_email_deliveries(
                &DeliveryFilter {
                    scope: DeliveryScope::All,
                    status: None,
                    kind: None,
                },
                None,
                10,
            )
            .await
            .unwrap();
        panic!("not emailed\nlink status: {status}\ndeliveries: {rows:?}");
    }
    let got = tenant_sink.received();
    assert_eq!(got.len(), 1, "the site's voicemail was not emailed");
    let email = &got[0];
    assert!(
        email.subject().contains("New voicemail"),
        "{}",
        email.subject()
    );
    assert!(
        email
            .header("To")
            .is_some_and(|t| t.contains("alice@acme.example")),
        "{:?}",
        email.header("To")
    );
    assert!(
        email
            .header("Content-Type")
            .is_some_and(|t| t.contains("multipart/mixed")),
        "no attachment: {:?}",
        email.header("Content-Type")
    );
    assert!(
        platform_sink.received().is_empty(),
        "sent through the platform's relay"
    );
    let sent = site
        .list_email_deliveries(
            &DeliveryFilter {
                scope: DeliveryScope::Tenant(tenant),
                status: None,
                kind: None,
            },
            None,
            10,
        )
        .await
        .unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].status, DeliveryStatus::Sent, "{sent:?}");

    // The tenant's relay removed in the cloud is removed at the site.
    let (code, body) = cloud
        .admin_call("DELETE", "/api/v1/email/relay", true, None)
        .await;
    assert!(code == 200 || code == 204, "{code} {body}");
    eventually("the tenant's relay gone at the site", SOON, || async {
        site.get_email_relay(Some(&tenant)).await.unwrap().is_none()
    })
    .await;
    // Once only: the cloud left the event the site sent up alone.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(tenant_sink.received().len(), 1);
    cloud.finish().await;
}
