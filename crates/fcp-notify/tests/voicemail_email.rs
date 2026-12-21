//! Voicemail by email end to end (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6,
//! E2): a message left in a mailbox that asks for email is queued when it
//! is recorded, waits for its transcription, is sent with its audio through
//! the platform's relay to the testkit's SMTP sink, is tried again when the
//! relay fails and announced as `email.failed` after the last attempt, and
//! is deleted once emailed when the mailbox says so.
//!
//! Gated on `FCP_TEST_DATABASE_URL` like the other database-backed suites.

use fcp_core::email_delivery::{DeliveryStatus, EmailDeliveryStore};
use fcp_core::email_relay::{EmailRelay, EmailRelayStore, RelaySecurity};
use fcp_core::storage::{CredentialStore, TenantStore, VoicemailStore};
use fcp_core::{TenantId, VoicemailMailbox, VoicemailMessage};
use fcp_events::{EventSubscriber, InMemoryEventBus, PlatformEvent, SystemEvent, VoicemailEvent};
use fcp_notify::relay::Relays;
use fcp_notify::voicemail::{AudioSource, MailerSettings, MailerStores, VoicemailMailer};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::{SmtpSink, TestDatabase};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const SOON: Duration = Duration::from_secs(10);

macro_rules! require_db {
    () => {
        match TestDatabase::create().await {
            Some(db) => db,
            None => {
                eprintln!("skipping: FCP_TEST_DATABASE_URL is not set");
                return;
            }
        }
    };
}

struct Fixture {
    storage: Arc<PostgresStorage>,
    tenant: TenantId,
    mailbox: VoicemailMailbox,
    events: Arc<InMemoryEventBus>,
    mailer: VoicemailMailer,
    dir: PathBuf,
}

fn relay_to(host: String, port: u16) -> EmailRelay {
    EmailRelay {
        host,
        port,
        security: RelaySecurity::None,
        username: None,
        password: None,
        from_address: "voicemail@example.com".into(),
        from_name: Some("Example Phones".into()),
        reply_to: None,
    }
}

async fn fixture(url: &str, sink: &SmtpSink) -> Fixture {
    let storage = Arc::new(
        PostgresStorage::new(PostgresConfig::new(url))
            .await
            .expect("connect + migrate test database"),
    );
    let mut tenant = fcp_core::Tenant::new("mailed".to_string());
    tenant.calling.timezone = Some("America/New_York".into());
    let tenant_id = tenant.id;
    storage.put_tenant(tenant).await.expect("tenant");
    let user: fcp_core::storage::User = serde_json::from_value(serde_json::json!({
        "username": "alice", "password": "x", "tenant_id": tenant_id,
        "display_name": "Alice", "extension": "1001", "enabled": true,
        "created_at": 1_789_000_000u64, "updated_at": 1_789_000_000u64,
        "email": "alice@mail.example",
    }))
    .unwrap();
    storage.put_user(user.clone()).await.expect("user");
    let mut mailbox = VoicemailMailbox::new(tenant_id, user.id, None, "1001".into(), "1234".into());
    mailbox.email_notification = true;
    mailbox.attach_audio = true;
    storage.put_mailbox(mailbox.clone()).await.expect("mailbox");
    storage
        .put_email_relay(None, &relay_to(sink.host(), sink.port()), None)
        .await
        .expect("relay");

    let events = Arc::new(InMemoryEventBus::new());
    let pg = &storage;
    let mailer = VoicemailMailer::new(
        Relays::new(Some(Arc::clone(pg) as Arc<dyn EmailRelayStore>), None, SOON),
        MailerStores {
            deliveries: Arc::clone(pg) as Arc<dyn EmailDeliveryStore>,
            voicemail: Arc::clone(pg) as Arc<dyn VoicemailStore>,
            users: Arc::clone(pg) as Arc<dyn CredentialStore>,
            tenants: Arc::clone(pg) as Arc<dyn TenantStore>,
            brands: Some(Arc::clone(pg) as Arc<dyn fcp_core::branding::BrandStore>),
        },
        AudioSource::Local,
        MailerSettings {
            public_url: Some("https://pbx.example.com/".into()),
            ..Default::default()
        },
    )
    .with_events(Arc::clone(&events) as Arc<dyn fcp_events::EventPublisher>);
    let dir = std::env::temp_dir().join(format!("fcp-vm-email-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    Fixture {
        storage,
        tenant: tenant_id,
        mailbox,
        events,
        mailer,
        dir,
    }
}

impl Fixture {
    /// A message left in the mailbox, its audio a file of `bytes`.
    async fn leave(&self, bytes: &[u8]) -> VoicemailMessage {
        let path = self.dir.join(format!("{}.wav", uuid::Uuid::new_v4()));
        std::fs::write(&path, bytes).unwrap();
        let mut message = VoicemailMessage::new(
            self.mailbox.id.clone(),
            "sip:+15185550100@pbx.example.com".into(),
            75,
            path,
        );
        message.caller_name = Some("Bob Jones".into());
        self.storage.put_message(message.clone()).await.unwrap();
        message
    }

    fn recorded(&self, message: &VoicemailMessage) -> PlatformEvent {
        PlatformEvent::Voicemail(VoicemailEvent::MessageRecorded {
            tenant_id: Some(self.tenant),
            call_id: fcp_core::CallId::new(),
            mailbox_id: self.mailbox.id.clone(),
            message_id: message.id.clone(),
            caller: message.caller.clone(),
            duration_secs: message.duration,
            timestamp: SystemTime::now(),
        })
    }

    async fn deliveries(&self) -> Vec<fcp_core::email_delivery::EmailDelivery> {
        self.storage
            .list_email_deliveries(
                &fcp_core::email_delivery::DeliveryFilter {
                    scope: fcp_core::email_delivery::DeliveryScope::Tenant(self.tenant),
                    status: None,
                    kind: None,
                },
                None,
                100,
            )
            .await
            .unwrap()
    }

    /// Make every open email due now, as the clock would.
    async fn due_now(&self) {
        sqlx::query(
            "UPDATE email_deliveries SET next_attempt_at = now() - interval '1 second'
              WHERE status IN ('pending', 'retrying')",
        )
        .execute(self.storage.pool())
        .await
        .unwrap();
    }
}

/// The body with quoted-printable undone: soft line breaks joined and
/// `=XX` read back, so a test can look for what the parts say.
fn decoded(body: &str) -> String {
    let joined = body.replace("=\n", "");
    let bytes = joined.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&joined[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn a_message_is_emailed_with_its_audio_once() {
    let db = require_db!();
    let mail = SmtpSink::start().await;
    let f = fixture(db.url(), &mail).await;
    let message = f.leave(b"RIFF\x24\x00\x00\x00WAVEfmt the audio").await;

    // Heard twice (a stream entry handed over again): one email.
    f.mailer.on_event(&f.recorded(&message)).await.unwrap();
    f.mailer.on_event(&f.recorded(&message)).await.unwrap();
    let queued = f.deliveries().await;
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert_eq!(queued[0].status, DeliveryStatus::Pending);
    assert_eq!(
        queued[0].to_address, "alice@mail.example",
        "the owner's address"
    );
    assert!(!queued[0].awaiting_transcription);

    assert_eq!(f.mailer.run_due(10).await, 1);
    let got = mail.wait_for(1, SOON).await;
    let email = &got[0];
    assert_eq!(email.to, vec!["alice@mail.example".to_string()]);
    assert_eq!(email.subject(), "New voicemail from Bob Jones +15185550100");
    let body = decoded(&email.body());
    assert!(email.data.contains("multipart/mixed"), "{body}");
    assert!(body.contains("Bob Jones (+15185550100)"), "{body}");
    assert!(body.contains("1 min 15 s"), "{body}");
    assert!(
        body.contains("https://pbx.example.com/user/voicemail"),
        "{body}"
    );
    assert!(body.contains("The recording is attached."), "{body}");
    assert!(
        body.contains(&format!("filename=\"voicemail-{}.wav\"", &message.id[..8])),
        "{body}"
    );
    // The time in the tenant's timezone.
    assert!(body.contains("EST") || body.contains("EDT"), "{body}");

    let sent = f.deliveries().await;
    assert_eq!(sent[0].status, DeliveryStatus::Sent);
    assert_eq!(sent[0].attempts, 1);
    assert!(sent[0].sent_at.is_some());
    // Nothing is due any more.
    assert_eq!(f.mailer.run_due(10).await, 0);
    assert!(
        f.storage.get_message(&message.id).await.unwrap().is_some(),
        "kept: the mailbox does not delete what it emails"
    );
}

#[tokio::test]
async fn an_email_waits_for_the_transcription() {
    let db = require_db!();
    let mail = SmtpSink::start().await;
    let mut f = fixture(db.url(), &mail).await;
    f.mailbox.include_transcription = true;
    f.mailbox.transcription_enabled = true;
    f.mailbox.attach_audio = false;
    f.mailbox.email_address = Some("voicemail-alice@mail.example".into());
    f.storage.put_mailbox(f.mailbox.clone()).await.unwrap();
    let message = f.leave(b"RIFF").await;

    f.mailer.on_event(&f.recorded(&message)).await.unwrap();
    let queued = f.deliveries().await;
    assert!(queued[0].awaiting_transcription, "{queued:?}");
    assert_eq!(
        queued[0].to_address, "voicemail-alice@mail.example",
        "the mailbox's own address"
    );
    assert_eq!(f.mailer.run_due(10).await, 0, "not due while it waits");

    // The transcription lands on the message, then its event is heard.
    let mut stored = f.storage.get_message(&message.id).await.unwrap().unwrap();
    stored.transcription = Some("Call me back about <the> invoice.".into());
    f.storage.put_message(stored).await.unwrap();
    f.mailer
        .on_event(&PlatformEvent::Voicemail(
            VoicemailEvent::MessageTranscribed {
                tenant_id: f.tenant,
                mailbox_id: f.mailbox.id.clone(),
                message_id: message.id.clone(),
                transcription: "Call me back about <the> invoice.".into(),
                confidence: Some(0.9),
                timestamp: SystemTime::now(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(f.mailer.run_due(10).await, 1);
    let got = mail.wait_for(1, SOON).await;
    let body = decoded(&got[0].body());
    assert!(
        body.contains("Call me back about <the> invoice."),
        "the text part: {body}"
    );
    assert!(
        body.contains("Call me back about &lt;the&gt; invoice."),
        "the HTML part: {body}"
    );
    assert!(
        !got[0].data.contains("multipart/mixed"),
        "no audio asked for: {body}"
    );

    // Waited the minute out with no transcription: sent saying so.
    let late = f.leave(b"RIFF").await;
    f.mailer.on_event(&f.recorded(&late)).await.unwrap();
    f.due_now().await;
    assert_eq!(f.mailer.run_due(10).await, 1);
    let got = mail.wait_for(2, SOON).await;
    assert!(
        decoded(&got[1].body()).contains("The transcription was not ready"),
        "{}",
        got[1].body()
    );
}

#[tokio::test]
async fn a_failing_relay_is_retried_then_announced() {
    let db = require_db!();
    let mail = SmtpSink::start().await;
    let f = fixture(db.url(), &mail).await;
    let mut events = f
        .events
        .subscribe(fcp_events::EventFilter::new())
        .await
        .expect("subscribe");
    // Nothing listens on port 1.
    f.storage
        .put_email_relay(None, &relay_to("127.0.0.1".into(), 1), None)
        .await
        .unwrap();
    let message = f.leave(b"RIFF").await;
    f.mailer.on_event(&f.recorded(&message)).await.unwrap();

    assert_eq!(f.mailer.run_due(10).await, 1);
    let rows = f.deliveries().await;
    assert_eq!(rows[0].status, DeliveryStatus::Retrying, "{rows:?}");
    assert_eq!(rows[0].attempts, 1);
    let next = rows[0].next_attempt_at.expect("a retry is due");
    let wait = next.duration_since(SystemTime::now()).unwrap_or_default();
    assert!(
        wait > Duration::from_secs(50) && wait <= Duration::from_secs(60),
        "the first retry a minute on: {wait:?}"
    );
    assert_eq!(f.mailer.run_due(10).await, 0, "not before then");

    for attempt in 2..=4 {
        f.due_now().await;
        assert_eq!(f.mailer.run_due(10).await, 1, "attempt {attempt}");
    }
    let rows = f.deliveries().await;
    assert_eq!(rows[0].status, DeliveryStatus::Failed, "{rows:?}");
    assert_eq!(rows[0].attempts, 4);
    assert!(rows[0].error.is_some());
    f.due_now().await;
    assert_eq!(f.mailer.run_due(10).await, 0, "no fifth attempt");

    let failure = tokio::time::timeout(SOON, async {
        loop {
            match events.next().await {
                Some(PlatformEvent::System(SystemEvent::EmailFailed {
                    to,
                    attempts,
                    reference,
                    tenant_id,
                    ..
                })) => return (to, attempts, reference, tenant_id),
                Some(_) => continue,
                None => panic!("the event stream ended"),
            }
        }
    })
    .await
    .expect("email.failed");
    assert_eq!(failure.0, "alice@mail.example");
    assert_eq!(failure.1, 4);
    assert_eq!(failure.2.as_deref(), Some(message.id.as_str()));
    assert_eq!(failure.3, Some(f.tenant));
    assert!(mail.received().is_empty());
}

#[tokio::test]
async fn a_mailbox_can_delete_what_it_emails() {
    let db = require_db!();
    let mail = SmtpSink::start().await;
    let mut f = fixture(db.url(), &mail).await;
    f.mailbox.delete_after_email = true;
    f.storage.put_mailbox(f.mailbox.clone()).await.unwrap();
    assert!(
        f.storage
            .get_mailbox(&f.mailbox.id)
            .await
            .unwrap()
            .unwrap()
            .delete_after_email,
        "kept"
    );
    let mut events = f
        .events
        .subscribe(fcp_events::EventFilter::new())
        .await
        .expect("subscribe");
    let message = f.leave(b"RIFF").await;
    f.mailer.on_event(&f.recorded(&message)).await.unwrap();
    assert_eq!(f.mailer.run_due(10).await, 1);
    mail.wait_for(1, SOON).await;
    assert!(
        f.storage.get_message(&message.id).await.unwrap().is_none(),
        "deleted once emailed"
    );
    let deleted = tokio::time::timeout(SOON, async {
        loop {
            match events.next().await {
                Some(PlatformEvent::Voicemail(VoicemailEvent::MessageDeleted {
                    message_id,
                    ..
                })) => return message_id,
                Some(_) => continue,
                None => panic!("the event stream ended"),
            }
        }
    })
    .await
    .expect("voicemail.message_deleted, so the lamp goes out");
    assert_eq!(deleted, message.id);

    // A message deleted before its email went: nothing to send, said once.
    let gone = f.leave(b"RIFF").await;
    f.mailer.on_event(&f.recorded(&gone)).await.unwrap();
    f.storage.delete_message(&gone.id).await.unwrap();
    assert_eq!(f.mailer.run_due(10).await, 1);
    let rows = f.deliveries().await;
    assert_eq!(rows[0].status, DeliveryStatus::Failed);
    assert_eq!(
        rows[0].error.as_deref(),
        Some("the message was deleted first")
    );
    assert_eq!(mail.received().len(), 1);
}

/// The relay down while voicemail is left (`docs/DEEP_TESTING_2.md` D5),
/// for a mailbox that deletes what it emails: the message is kept while
/// the email waits, and when the relay is back the next try delivers it,
/// and only then is it deleted.
#[tokio::test]
async fn a_relay_back_between_tries_delivers_and_only_then_deletes() {
    let db = require_db!();
    let mail = SmtpSink::start().await;
    let mut f = fixture(db.url(), &mail).await;
    f.mailbox.delete_after_email = true;
    f.storage.put_mailbox(f.mailbox.clone()).await.unwrap();
    // Nothing listens on port 1.
    f.storage
        .put_email_relay(None, &relay_to("127.0.0.1".into(), 1), None)
        .await
        .unwrap();
    let message = f.leave(b"RIFF").await;
    f.mailer.on_event(&f.recorded(&message)).await.unwrap();
    assert_eq!(f.mailer.run_due(10).await, 1);
    let rows = f.deliveries().await;
    assert_eq!(rows[0].status, DeliveryStatus::Retrying, "{rows:?}");
    assert!(
        f.storage.get_message(&message.id).await.unwrap().is_some(),
        "deleted though its email never went"
    );

    // The relay is back.
    f.storage
        .put_email_relay(None, &relay_to(mail.host(), mail.port()), None)
        .await
        .unwrap();
    f.due_now().await;
    assert_eq!(f.mailer.run_due(10).await, 1);
    mail.wait_for(1, SOON).await;
    let rows = f.deliveries().await;
    assert_eq!(rows[0].status, DeliveryStatus::Sent, "{rows:?}");
    assert_eq!(rows[0].attempts, 2);
    assert!(
        f.storage.get_message(&message.id).await.unwrap().is_none(),
        "deleted once emailed"
    );
}
