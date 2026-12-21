//! Subscribed message waiting (RFC 3842, `docs/SOFTPHONE.md` phase A3): a
//! phone SUBSCRIBEs to `message-summary` and is told its mailbox's counts
//! at once, told again when a message arrives (`voicemail.mwi_updated` on
//! the event bus), and told the subscription is over when it ends it. A
//! phone with no mailbox is answered 404. Skipped without
//! `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

use fcp_core::storage::{CredentialStore, LineBindingStore, PhoneNumberStore, VoicemailStore};
use fcp_events::{EventPublisher, PlatformEvent, VoicemailEvent};
use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::loopback;
use fcp_testkit::{free_port, Phone, PhoneEvent, Seed, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const REALM: &str = "e2e.local";
const SOON: Duration = Duration::from_secs(5);

/// A call manager on Redis's event bus, as the compose stack runs one.
async fn node(db: &str, redis: &str, dir: &std::path::Path) -> (Service, SocketAddr) {
    node_on(db, redis, dir, free_port(), free_port(), "").await
}

/// [`node`] on the ports given: the same node again after a restart.
async fn node_on(
    db: &str,
    redis: &str,
    dir: &std::path::Path,
    sip_port: u16,
    http: u16,
    registrar_extra: &str,
) -> (Service, SocketAddr) {
    std::fs::create_dir_all(dir.join("voicemail")).unwrap();
    let rtp_start = allocate_rtp_range(20);
    let config = format!(
        r#"
[service]
node_id = "e2e-mwi"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
realm = "{REALM}"
{registrar_extra}

[storage]
database_url = "{db}"
redis_url = "{redis}"

[events]
use_redis = true

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"
voicemail_recordings_dir = "{dir}/voicemail"
voicemail_greetings_dir = "{dir}/greetings"

[logging]
level = "info"
format = "compact"
"#,
        rtp_end = rtp_start + 20,
        dir = dir.display(),
    );
    let service = Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
    let sip = SocketAddr::from(([127, 0, 0, 1], sip_port));
    (service, sip)
}

/// The next message-summary NOTIFY's body.
async fn summary(phone: &Phone) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SOON;
    while tokio::time::Instant::now() < deadline {
        if let Some(PhoneEvent::Notify { event, body, .. }) =
            phone.next_event(Duration::from_millis(250)).await
        {
            if event.starts_with("message-summary") {
                return Some(body);
            }
        }
    }
    None
}

/// The `Subscription-State` of a message-summary NOTIFY in the
/// subscription `call_id`, when one comes soon.
async fn state_in(phone: &Phone, call_id: &str) -> Option<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if let Some(PhoneEvent::Notify {
            call_id: notified,
            event,
            state,
            ..
        }) = phone.next_event(Duration::from_millis(250)).await
        {
            if notified == call_id && event.starts_with("message-summary") {
                return state;
            }
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscribed_phone_is_told_its_messages() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;

    // Alice has a mailbox with two new messages; Bob has none.
    let alice = seed.user("alice", "Alice-pw-2026!", "2001").await;
    let bob = seed.user("bob", "Bob-pw-2026!", "2002").await;
    let storage = seed.storage();
    let row = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550301".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "2001".into(),
        "1234".into(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();
    let message = |n: u8| {
        fcp_core::VoicemailMessage::new(
            mailbox_id.clone(),
            format!("sip:+1512555090{n}@pstn"),
            10,
            dir.path().join(format!("m{n}.wav")),
        )
    };
    storage.put_message(message(1)).await.unwrap();
    storage.put_message(message(2)).await.unwrap();

    // Subscribed: the counts at once.
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip)
        .await
        .unwrap();
    let mut sub = phone
        .subscribe(&alice.username, "message-summary", 600, None)
        .await
        .unwrap();
    assert_eq!(sub.code, 200, "the subscription is accepted");
    let body = summary(&phone).await.expect("the counts at once");
    assert!(body.contains("Messages-Waiting: yes"), "{body}");
    assert!(body.contains("Voice-Message: 2/0"), "{body}");

    // A third message, announced on the bus as the voicemail flow does.
    let third = message(3);
    storage.put_message(third.clone()).await.unwrap();
    let bus = fcp_storage_redis::event_bus::RedisEventBus::new(
        fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: redis.clone(),
            ..Default::default()
        })
        .await
        .unwrap(),
        "e2e-voicemail".into(),
    );
    bus.publish(PlatformEvent::Voicemail(VoicemailEvent::MessageRecorded {
        tenant_id: Some(seed.tenant_id),
        call_id: fcp_core::CallId::new(),
        mailbox_id: mailbox_id.clone(),
        message_id: third.id.clone(),
        caller: third.caller.clone(),
        duration_secs: 10,
        timestamp: SystemTime::now(),
    }))
    .await
    .unwrap();
    let body = summary(&phone).await.expect("told of the new message");
    assert!(body.contains("Voice-Message: 3/0"), "{body}");

    // Heard through the API, which announces the counts.
    let mut heard = third.clone();
    heard.status = fcp_core::MessageStatus::Heard;
    storage.put_message(heard).await.unwrap();
    bus.publish(PlatformEvent::Voicemail(VoicemailEvent::MwiUpdated {
        tenant_id: Some(seed.tenant_id),
        mailbox_id: mailbox_id.clone(),
        new_messages: 2,
        old_messages: 1,
        timestamp: SystemTime::now(),
    }))
    .await
    .unwrap();
    let body = summary(&phone).await.expect("told it was heard");
    assert!(body.contains("Voice-Message: 2/1"), "{body}");

    // Deleted.
    storage.delete_message(&third.id).await.unwrap();
    bus.publish(PlatformEvent::Voicemail(VoicemailEvent::MessageDeleted {
        tenant_id: Some(seed.tenant_id),
        mailbox_id: mailbox_id.clone(),
        message_id: third.id.clone(),
        timestamp: SystemTime::now(),
    }))
    .await
    .unwrap();
    let body = summary(&phone).await.expect("told it was deleted");
    assert!(body.contains("Voice-Message: 2/0"), "{body}");

    // A refresh of a subscription the node does not hold — one a restart
    // took — from a phone not registered where it came from is 481, so the
    // phone subscribes afresh. Challenged instead, a
    // VVX resent its refresh on a dead nonce for ever (D8, finding 39).
    let mut forgotten = sub.clone();
    forgotten.call_id = format!("{}@127.0.0.1", uuid::Uuid::new_v4().simple());
    assert_eq!(
        phone.resubscribe(&mut forgotten, 600, None).await.unwrap(),
        481,
        "a refresh for no subscription here"
    );
    // A VVX 250 on 6.4.7 resent it after the 481 too, every four seconds, so
    // the node also ends it from its side, which asks for a new one at once.
    assert_eq!(
        state_in(&phone, &forgotten.call_id).await.as_deref(),
        Some("terminated;reason=deactivated"),
        "a forgotten subscription is ended"
    );
    // Once a minute, not on every refresh.
    assert_eq!(
        phone.resubscribe(&mut forgotten, 600, None).await.unwrap(),
        481
    );
    assert_eq!(
        state_in(&phone, &forgotten.call_id).await,
        None,
        "ended once, not on every refresh"
    );
    // A VVX 250 answered that NOTIFY and refreshed again five minutes
    // later, so a refresh from where its subscriber registered — a digest
    // REGISTER vouching for the address — is taken up in its dialog.
    assert_eq!(phone.register().await.unwrap(), 200);
    assert_eq!(
        phone.resubscribe(&mut forgotten, 600, None).await.unwrap(),
        200,
        "a refresh from where its subscriber registered is taken up"
    );
    assert!(
        state_in(&phone, &forgotten.call_id)
            .await
            .is_some_and(|s| s.starts_with("active")),
        "the counts in the subscription taken up"
    );
    assert_eq!(
        phone.resubscribe(&mut forgotten, 0, None).await.unwrap(),
        200
    );

    // Ended: one last NOTIFY.
    assert_eq!(phone.resubscribe(&mut sub, 0, None).await.unwrap(), 200);
    assert!(summary(&phone).await.is_some(), "the closing NOTIFY");

    // No mailbox, no subscription.
    let bobs = Phone::new(&bob.username, &bob.password, REALM, sip)
        .await
        .unwrap();
    let none = bobs
        .subscribe(&bob.username, "message-summary", 600, None)
        .await
        .unwrap();
    assert_eq!(none.code, 404);

    service.stop().await;
    db.drop_db().await;
}

/// Wrong PINs at `*98` lock the mailbox under the tenant's policy
/// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` V1): three in a call lock it and the
/// node hangs up; the next call is told it is locked and hung up without a
/// PIN opening it, and is not counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_pins_at_the_phone_lock_the_mailbox() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;

    let alice = seed.user("alice", "Alice-pw-2026!", "1001").await;
    let storage = seed.storage();
    let mut tenant = fcp_core::TenantStore::get_tenant(storage, &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    tenant.voicemail_pin = Some(fcp_core::voicemail_pin::VoicemailPinPolicy {
        max_failed_attempts: 3,
        attempts_per_call: 3,
        lockout_secs: 600,
        ..Default::default()
    });
    fcp_core::TenantStore::put_tenant(storage, tenant)
        .await
        .unwrap();
    let row = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550303".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "alice".into(),
        fcp_core::VoicemailMailbox::hashed_pin("4826").unwrap(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();

    let phone = Phone::new(&alice.username, &alice.password, REALM, sip)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);

    // Three wrong PINs: locked, and the node hangs up.
    let call = phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    for _ in 0..3 {
        key(&call, "9137#").await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    if !call.ended(Duration::from_secs(30)).await {
        let logs = service.kill().await;
        panic!("the node did not hang up after three wrong PINs\n{logs}");
    }
    let lock = fcp_core::storage::VoicemailStore::pin_lock(storage, &mailbox_id)
        .await
        .unwrap()
        .expect("counted");
    assert!(lock.is_locked(std::time::SystemTime::now()), "{lock:?}");
    assert_eq!(lock.failed_attempts, 3, "{lock:?}");
    assert!(
        lock.last_caller
            .as_deref()
            .is_some_and(|c| c.contains("alice")),
        "{lock:?}"
    );

    // Locked: the right PIN is not asked for, and nothing is counted.
    let call = phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    key(&call, "4826#").await;
    if !call.ended(Duration::from_secs(30)).await {
        let logs = service.kill().await;
        panic!("a locked mailbox was not hung up on\n{logs}");
    }
    let still = fcp_core::storage::VoicemailStore::pin_lock(storage, &mailbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.failed_attempts, 3, "{still:?}");
    let logs = service.stop().await;
    let _ = logs;
    db.drop_db().await;
}

/// A PIN set before the policy opens the mailbox once more and is then
/// changed before the messages (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.4): a
/// trivial new PIN is refused with the reason, a good one typed twice is
/// kept, and the old one no longer opens it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_weak_pin_is_changed_at_the_phone_before_the_messages() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;

    let alice = seed.user("alice", "Alice-pw-2026!", "1001").await;
    let storage = seed.storage();
    let row = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550304".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    // 1234: a run, refused by the default policy, kept from before it.
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "alice".into(),
        fcp_core::VoicemailMailbox::hashed_pin("1234").unwrap(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();

    let phone = Phone::new(&alice.username, &alice.password, REALM, sip)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);

    let call = phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    key(&call, "1234#").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    // Too easy: refused, and asked again.
    key(&call, "1111#").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    key(&call, "582947#").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    key(&call, "582947#").await;

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let changed = loop {
        let kept = fcp_core::storage::VoicemailStore::get_mailbox(storage, &mailbox_id)
            .await
            .unwrap()
            .unwrap();
        if kept.verify_pin("582947") {
            break kept;
        }
        if std::time::Instant::now() > deadline {
            let logs = service.kill().await;
            panic!("the new PIN was not kept\n{logs}");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert!(!changed.verify_pin("1234"), "the old PIN still opens it");
    assert!(!changed.verify_pin("1111"), "the refused PIN was kept");
    // The call goes on to the messages, not hung up.
    assert!(
        !call.ended(Duration::from_secs(2)).await,
        "the call ended after the PIN was changed"
    );
    call.hangup().await.ok();
    let _ = service.stop().await;
    db.drop_db().await;
}

/// Key `digits` into the call once the node is listening for them.
async fn key(call: &fcp_testkit::Call, digits: &str) {
    tokio::time::sleep(Duration::from_millis(800)).await;
    for digit in digits.chars() {
        call.media().send_dtmf(digit);
    }
}

/// `*98` from a phone reaches its user's own mailbox, whatever the
/// mailbox's extension (D8: alice's, made as `alice`, was looked for as
/// her extension and every PIN was refused), and a message deleted there
/// — a file the voicemail server wrote, read here from its directory —
/// puts the lamp out: leaving the menu announces the counts
/// (`voicemail.mwi_updated`), which the node tells its subscribers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_voicemail_menu_opens_the_callers_mailbox_and_puts_the_lamp_out() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;

    let alice = seed.user("alice", "Alice-pw-2026!", "1001").await;
    let storage = seed.storage();
    let row = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550302".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "alice".into(),
        "4826".into(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();
    // Recorded by the voicemail server, in its directory.
    let recording = dir.path().join("voicemail/m.wav");
    std::fs::write(&recording, b"").unwrap();
    let message = fcp_core::VoicemailMessage::new(
        mailbox_id.clone(),
        "sip:+15125550901@pstn".into(),
        10,
        recording,
    );
    storage.put_message(message).await.unwrap();

    let phone = Phone::new(&alice.username, &alice.password, REALM, sip)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    let sub = phone
        .subscribe(&alice.username, "message-summary", 600, None)
        .await
        .unwrap();
    assert_eq!(sub.code, 200);
    let body = summary(&phone).await.expect("the counts at once");
    assert!(body.contains("Voice-Message: 1/0"), "{body}");

    // The PIN, new messages, delete, back to the menu, out.
    let call = phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    key(&call, "4826#").await;
    key(&call, "1").await;
    key(&call, "3").await;
    key(&call, "*").await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !storage.list_messages(&mailbox_id).await.unwrap().is_empty() {
        if tokio::time::Instant::now() > deadline {
            let logs = service.kill().await;
            panic!("the message was not deleted: the mailbox was not opened\n{logs}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // The deletion log names the user whose PIN opened the mailbox, and
    // the phone they called from (#342), not the mailbox.
    let compliance =
        fcp_storage_postgres::compliance::PostgresComplianceStore::new(storage.pool().clone());
    let logged = fcp_core::compliance::ComplianceStore::list_deletions(
        &compliance,
        &fcp_core::compliance::DeletionQuery {
            tenant_id: Some(seed.tenant_id),
            class: Some("voicemail".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(
        (logged[0].cause.as_str(), logged[0].actor.as_str()),
        ("manual", "alice"),
        "{logged:?}"
    );
    let via = logged[0].via.as_deref().unwrap_or_default();
    assert!(
        via.starts_with("phone sip:alice@") && via.ends_with(&format!(", mailbox {mailbox_id}")),
        "{via}"
    );
    let mut out = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while out.is_none() && tokio::time::Instant::now() < deadline {
        out = summary(&phone)
            .await
            .filter(|b| b.contains("Voice-Message: 0/0"));
    }
    if out.is_none() {
        let logs = service.kill().await;
        panic!("the lamp was not put out\n{logs}");
    }
    let _ = call.hangup().await;
    service.stop().await;
    db.drop_db().await;
}

/// `*98`'s mailbox options (#343): 0 from the menu, 4 records the caller's
/// name after the tone — heard back, kept on a 1, a greeting of the
/// mailbox's in the greetings directory — and 3 then 2 chooses the
/// greeting with their name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_voicemail_menu_records_a_name_and_chooses_the_greeting() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;

    let bob = seed.user("bob", "Bob-pw-2026!", "1002").await;
    let storage = seed.storage();
    let row = storage
        .get_user_in_tenant("bob", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550303".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "bob".into(),
        "5937".into(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();

    let phone = Phone::new(&bob.username, &bob.password, REALM, sip)
        .await
        .unwrap();
    assert_eq!(phone.register().await.unwrap(), 200);
    let call = phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    key(&call, "5937#").await;
    key(&call, "0").await;
    key(&call, "4").await;
    // The tone, then the name, then pound.
    if !call.media().heard(1000, Duration::from_secs(10)).await {
        let logs = service.kill().await;
        panic!("no tone before the recording\n{logs}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    call.media().play_tone(600.0, 1500);
    tokio::time::sleep(Duration::from_millis(1700)).await;
    call.media().send_dtmf('#');
    // Heard back, then kept.
    if !call.media().heard(600, Duration::from_secs(10)).await {
        let logs = service.kill().await;
        panic!("the name was not played back\n{logs}");
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    call.media().send_dtmf('1');

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let name = loop {
        let mailbox = storage.get_mailbox(&mailbox_id).await.unwrap().unwrap();
        if let Some(name) = mailbox.greeting(fcp_core::GreetingType::Name) {
            break name.clone();
        }
        if tokio::time::Instant::now() > deadline {
            let logs = service.kill().await;
            panic!("the name was not kept\n{logs}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(name
        .audio_path
        .starts_with(dir.path().join("greetings").join(&mailbox_id)));
    assert!(name.audio_path.exists(), "{}", name.audio_path.display());

    // The greeting with their name.
    key(&call, "3").await;
    key(&call, "2").await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let mailbox = storage.get_mailbox(&mailbox_id).await.unwrap().unwrap();
        if mailbox.greeting_choice == Some(fcp_core::GreetingChoice::Personalized) {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            let logs = service.kill().await;
            panic!("the greeting was not chosen\n{logs}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = call.hangup().await;
    service.stop().await;
    db.drop_db().await;
}

/// SIPp signs every digest for `sip:<host>:<port>`, not the Request-URI.
const SIPP_DIGESTS: &str = "digest_uri_check = false";

/// A message-summary subscription from SIPp, a client that is not ours,
/// across a real restart of the node (`docs/DEEP_TESTING_2.md` D2, D8
/// finding 39): the phone refreshes in its old dialog with its old nonce,
/// as a VVX does, and is subscribed again — taken up, or challenged once —
/// with no storm of refreshes, and told its counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscription_from_another_stack_survives_a_restart() {
    let Some(sipp) = fcp_testkit::sipp::Sipp::find() else {
        return;
    };
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (sip_port, http) = (free_port(), free_port());
    let (service, sip) = node_on(db.url(), &redis, dir.path(), sip_port, http, SIPP_DIGESTS).await;

    seed.user("alice", "Alice-pw-2026!", "2001").await;
    let storage = seed.storage();
    let row = storage
        .get_user_in_tenant("alice", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let number = fcp_core::PhoneNumber::new("+15125550401".into(), seed.tenant_id).unwrap();
    let binding = fcp_core::LineBinding::new(
        number.id,
        Some(row.id),
        fcp_core::BindingType::User,
        seed.tenant_id,
    );
    let mailbox = fcp_core::VoicemailMailbox::new(
        seed.tenant_id,
        row.id,
        binding.id,
        "2001".into(),
        "1234".into(),
    );
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();

    let scenario = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/sipp/mwi_across_restart.xml"
    );
    let run = sipp.start(
        std::path::Path::new(scenario),
        Some(sip),
        &[("user", "alice"), ("domain", REALM)],
        &[
            "-au",
            "alice",
            "-ap",
            "Alice-pw-2026!",
            "-aa",
            "-timeout",
            "60s",
        ],
    );
    // Subscribed, then the node goes and comes back on the same ports
    // while SIPp waits.
    tokio::time::sleep(Duration::from_secs(3)).await;
    service.stop().await;
    let (service, _) = node_on(db.url(), &redis, dir.path(), sip_port, http, SIPP_DIGESTS).await;
    let out = run.wait(Duration::from_secs(60)).await;
    let log = service.stop().await;
    if out.code != Some(0) {
        panic!(
            "SIPp failed ({:?})\n--- errors ---\n{}\n--- messages ---\n{}\n--- node ---\n{log}",
            out.code, out.errors, out.messages
        );
    }
    // The refresh after the restart: challenged at most once.
    let after: Vec<&str> = out.messages.split("CSeq: 5 SUBSCRIBE").skip(1).collect();
    let challenges = out.messages.matches("SIP/2.0 401").count();
    assert!(
        challenges <= 3,
        "two challenges before the restart, at most one after: {challenges}\n{}",
        out.messages
    );
    assert!(!after.is_empty(), "the refresh was sent\n{}", out.messages);
    assert!(
        log.contains("taken up") || out.messages.contains("SIP/2.0 481"),
        "the refresh is taken up or ended, not left to loop\n{log}"
    );
    eprintln!(
        "after the restart: {} challenge(s), {}",
        challenges.saturating_sub(2),
        if log.contains("taken up") {
            "taken up"
        } else {
            "481"
        }
    );
    // Told its counts again once subscribed anew.
    let tail = out
        .messages
        .rsplit("CSeq: 5 SUBSCRIBE")
        .next()
        .unwrap_or("");
    assert!(
        tail.contains("NOTIFY sip:") && tail.contains("Messages-Waiting"),
        "a NOTIFY with the counts after the refresh\n{}",
        out.messages
    );
    db.drop_db().await;
}

/// A mailbox's PIN and a user's hoteling PIN are locked apart
/// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.8, `docs/DEEP_TESTING_2.md` D4):
/// Bob locks his mailbox at `*98` and still logs in at `*88`; Carol locks
/// her `*88` login and still opens her mailbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locked_mailbox_and_a_locked_hoteling_login_lock_nothing_else() {
    use fcp_core::storage::DeviceStore;
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node(db.url(), &redis, dir.path()).await;
    let storage = seed.storage();
    let mut tenant = fcp_core::TenantStore::get_tenant(storage, &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    tenant.voicemail_pin = Some(fcp_core::voicemail_pin::VoicemailPinPolicy {
        max_failed_attempts: 3,
        attempts_per_call: 3,
        lockout_secs: 600,
        ..Default::default()
    });
    fcp_core::TenantStore::put_tenant(storage, tenant)
        .await
        .unwrap();

    // Bob and Carol, each with a mailbox (PIN 4826) and a hoteling PIN
    // (582947).
    let mut people = Vec::new();
    for (name, ext, did) in [
        ("bob", "1002", "+15125550402"),
        ("carol", "1003", "+15125550403"),
    ] {
        let user = seed.user(name, &format!("{name}-Pw-2026!"), ext).await;
        let mut row = storage
            .get_user_in_tenant(name, &seed.tenant_id)
            .await
            .unwrap()
            .unwrap();
        row.pin = Some(fcp_core::storage::password::hash_pin("582947").unwrap());
        let id = row.id;
        storage.put_user(row).await.unwrap();
        let number = fcp_core::PhoneNumber::new(did.into(), seed.tenant_id).unwrap();
        let binding = fcp_core::LineBinding::new(
            number.id,
            Some(id),
            fcp_core::BindingType::User,
            seed.tenant_id,
        );
        let mailbox = fcp_core::VoicemailMailbox::new(
            seed.tenant_id,
            id,
            binding.id,
            name.into(),
            fcp_core::VoicemailMailbox::hashed_pin("4826").unwrap(),
        );
        let mailbox_id = mailbox.id.to_string();
        storage.put_phone_number(number).await.unwrap();
        storage.put_line_binding(binding).await.unwrap();
        storage.put_mailbox(mailbox).await.unwrap();
        let phone = Phone::new(&user.username, &user.password, REALM, sip)
            .await
            .unwrap();
        assert_eq!(phone.register().await.unwrap(), 200);
        people.push((id, mailbox_id, phone));
    }
    let mut host = fcp_core::Device::new(
        "lobby phone".into(),
        fcp_core::DeviceType::DeskPhone,
        seed.tenant_id,
    );
    host.sip_uri = Some(format!("sip:lobby@{REALM}"));
    host.sip_username = Some("lobby".into());
    host.sip_ha1_hash = Some(fcp_core::storage::password::compute_ha1(
        "lobby", REALM, "lobby-pw",
    ));
    host.hoteling_host = true;
    storage.put_device(host).await.unwrap();
    let lobby = Phone::new("lobby", "lobby-pw", REALM, sip).await.unwrap();
    assert_eq!(lobby.register().await.unwrap(), 200);
    let session = |id: fcp_core::UserId| async move {
        fcp_core::HotelingStore::hoteling_session_for_user(storage, &id)
            .await
            .unwrap()
    };
    let hotel = |attempts: Vec<(&'static str, &'static str)>| {
        let lobby = &lobby;
        async move {
            let call = lobby.call("*88").await.unwrap();
            call.answered(SOON).await.expect("*88 answers");
            for (i, (ext, pin)) in attempts.iter().enumerate() {
                if i > 0 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                key(&call, &format!("{ext}#")).await;
                key(&call, &format!("{pin}#")).await;
            }
            call
        }
    };
    let (bob_id, bob_mailbox, bob_phone) = &people[0];
    let (carol_id, carol_mailbox, carol_phone) = &people[1];

    // Bob locks his mailbox.
    let call = bob_phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    for _ in 0..3 {
        key(&call, "9137#").await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    if !call.ended(Duration::from_secs(30)).await {
        panic!(
            "three wrong PINs did not end the call\n{}",
            service.kill().await
        );
    }
    let lock = VoicemailStore::pin_lock(storage, bob_mailbox)
        .await
        .unwrap()
        .expect("counted");
    assert!(lock.is_locked(SystemTime::now()), "{lock:?}");
    // … and logs in at the host all the same.
    let login = hotel(vec![("1002", "582947")]).await;
    let _ = login.ended(SOON).await;
    let mut logged_in = session(*bob_id).await;
    for _ in 0..20 {
        if logged_in.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        logged_in = session(*bob_id).await;
    }
    if logged_in.is_none() {
        panic!(
            "Bob's locked mailbox stopped his hoteling login\n{}",
            service.kill().await
        );
    }
    assert!(
        VoicemailStore::user_pin_lock(storage, &bob_id.to_string())
            .await
            .unwrap()
            .is_none_or(|l| !l.is_locked(SystemTime::now())),
        "the mailbox's lock reached Bob's hoteling PIN"
    );

    // Carol locks her hoteling login …
    let login = hotel(vec![
        ("1003", "111111"),
        ("1003", "222222"),
        ("1003", "333333"),
    ])
    .await;
    if !login.ended(Duration::from_secs(30)).await {
        panic!(
            "three wrong hoteling PINs did not end the call\n{}",
            service.kill().await
        );
    }
    let lock = VoicemailStore::user_pin_lock(storage, &carol_id.to_string())
        .await
        .unwrap()
        .expect("counted");
    assert!(lock.is_locked(SystemTime::now()), "{lock:?}");
    // … and opens her mailbox all the same: the call goes on past the PIN.
    let call = carol_phone.call("*98").await.unwrap();
    call.answered(SOON).await.expect("voicemail access answers");
    key(&call, "4826#").await;
    if call.ended(Duration::from_secs(4)).await {
        panic!(
            "Carol's locked hoteling PIN closed her mailbox\n{}",
            service.kill().await
        );
    }
    assert!(
        VoicemailStore::pin_lock(storage, carol_mailbox)
            .await
            .unwrap()
            .is_none_or(|l| l.failed_attempts == 0 && !l.is_locked(SystemTime::now())),
        "the login's lock reached Carol's mailbox"
    );
    let _ = call.hangup().await;
    service.stop().await;
    db.drop_db().await;
}
