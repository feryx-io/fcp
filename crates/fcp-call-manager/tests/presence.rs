//! Presence and busy lamps over SIP in any tenant (RFC 3856, RFC 4235;
//! `docs/SOFTPHONE.md` phase A3): a phone in a tenant other than the
//! node's default subscribes to a colleague's `dialog` and is told the
//! lamp at once and when the colleague is called — the handler used to
//! keep every subscription in the default tenant, where the calls'
//! presence never lands. An event nothing here takes is answered 489, not
//! the 500 of the in-dialog path. Skipped without `FCP_TEST_DATABASE_URL`.
//!
//! A person's presence on the phones (`docs/PRESENCE.md` phase 2): what
//! the admin announces as `presence.user_changed` is what a watcher's
//! NOTIFY says — the status they chose with its label, on the phone over
//! it, a new note, signed out — and the first NOTIFY reads it from the
//! database; a queue offers calls to an agent who chose Busy, and not to
//! one in do not disturb. Those also need `FCP_TEST_REDIS_URL`.

use fcp_core::presence_status::{ChosenStatus, OwnStatus, PresenceStatusStore, StatusState};
use fcp_core::storage::CredentialStore;
use fcp_events::{EventPublisher, PlatformEvent, PresenceEvent};
use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::loopback;
use fcp_testkit::{free_port, Phone, PhoneEvent, Seed, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const REALM: &str = "e2e.local";
const SOON: Duration = Duration::from_secs(5);
const GLOBEX: &str = "globex.e2e.local";

/// The next dialog NOTIFY's body.
async fn lamp(phone: &Phone) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SOON;
    while tokio::time::Instant::now() < deadline {
        if let Some(PhoneEvent::Notify { event, body, .. }) =
            phone.next_event(Duration::from_millis(250)).await
        {
            if event.starts_with("dialog") {
                return Some(body);
            }
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_in_another_tenant_watches_a_colleagues_lamp() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let (sip_port, http) = (free_port(), free_port());
    let rtp_start = allocate_rtp_range(200);
    let dir = tempfile::tempdir().unwrap();
    let config = format!(
        r#"
[service]
node_id = "e2e-presence"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
realm = "{REALM}"

[presence]
enabled = true

[storage]
database_url = "{db}"

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"

[calls]

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        rtp_end = rtp_start + 20,
        dir = dir.path().display(),
    );
    let service = Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
    let sip = SocketAddr::from(([127, 0, 0, 1], sip_port));

    // Three people in a tenant that is not the node's default.
    let globex = seed.tenant("globex", GLOBEX).await;
    let carol = seed
        .user_in(globex, "carol-globex", "carol-pw", "2101")
        .await;
    let bob = seed.user_in(globex, "bob-globex", "bob-pw", "2102").await;
    let alice = seed
        .user_in(globex, "alice-globex", "alice-pw", "2103")
        .await;
    let phone = |u: &fcp_testkit::seed::SeededUser| {
        let (name, pw) = (u.username.clone(), u.password.clone());
        async move {
            let p = Phone::new(&name, &pw, GLOBEX, sip).await.unwrap();
            assert_eq!(p.register().await.unwrap(), 200, "{name} registers");
            p
        }
    };
    let (carol_phone, bob_phone, alice_phone) =
        (phone(&carol).await, phone(&bob).await, phone(&alice).await);

    // Carol watches Bob's lamp: subscribed, and told at once.
    let bob_aor = format!("sip:{}@{GLOBEX}", bob.username);
    let sub = carol_phone
        .subscribe(&bob_aor, "dialog", 600, None)
        .await
        .unwrap();
    if sub.code != 200 {
        let logs = service.kill().await;
        panic!("the dialog subscription was answered {}\n{logs}", sub.code);
    }
    let first = lamp(&carol_phone).await.expect("the lamp at once");
    assert!(first.contains(&bob.username), "{first}");
    assert!(!first.contains("<state>confirmed"), "idle: {first}");

    // Carol's own device, signing in with credentials of its own (an app
    // install, a hot desk), may watch as her.
    {
        use fcp_core::storage::{CredentialStore, DeviceStore};
        let owner = seed
            .storage()
            .get_user_in_tenant(&carol.username, &globex)
            .await
            .unwrap()
            .unwrap();
        let mut device = fcp_core::Device::new(
            "Carol's app".into(),
            fcp_core::DeviceType::Softphone,
            globex,
        );
        device.sip_username = Some("carol-app".into());
        device.sip_uri = Some(format!("sip:carol-app@{GLOBEX}"));
        device.sip_ha1_hash = Some(fcp_core::storage::password::compute_ha1(
            "carol-app",
            REALM,
            "carol-app-pw",
        ));
        device.owner_user_id = Some(owner.id);
        seed.storage().put_device(device).await.unwrap();
        let app =
            Phone::with_credentials(&carol.username, "carol-app", "carol-app-pw", GLOBEX, sip)
                .await
                .unwrap();
        let sub = app.subscribe(&bob_aor, "dialog", 600, None).await.unwrap();
        assert_eq!(sub.code, 200, "a device of Carol's watches as her");
        assert!(lamp(&app).await.is_some(), "and is told the lamp");
    }

    // A watcher whose phone has gone off the network: its NOTIFYs go
    // unanswered for half a minute, and nobody else's lamp waits on them.
    let gone = phone(&alice).await;
    assert_eq!(
        gone.subscribe(&bob_aor, "dialog", 600, None)
            .await
            .unwrap()
            .code,
        200
    );
    assert!(lamp(&gone).await.is_some());
    gone.fall_silent();

    // Alice calls Bob: Carol sees it.
    let call = alice_phone.call(&bob.extension).await.unwrap();
    let incoming = bob_phone.incoming(SOON).await.expect("Bob rings");
    let mut lit = false;
    let deadline = tokio::time::Instant::now() + SOON;
    while tokio::time::Instant::now() < deadline && !lit {
        if let Some(body) = lamp(&carol_phone).await {
            lit = body.contains("<dialog ");
        }
    }
    assert!(lit, "Carol is told Bob has a call");
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.unwrap();
    assert_eq!(call.hangup().await.unwrap(), 200);
    assert!(bob_call.ended(SOON).await);
    // And told when it ends: no live dialog left.
    let mut out = false;
    let deadline = tokio::time::Instant::now() + SOON;
    while tokio::time::Instant::now() < deadline && !out {
        if let Some(body) = lamp(&carol_phone).await {
            out = !body.contains("<state>early") && !body.contains("<state>confirmed");
        }
    }
    assert!(out, "Carol is told Bob's call is over");

    // An event nothing here takes: 489, with what is.
    let odd = carol_phone
        .subscribe(&bob_aor, "x-no-such-package", 600, None)
        .await
        .unwrap();
    assert_eq!(odd.code, 489);

    service.stop().await;
    db.drop_db().await;
}

/// A call manager on Redis's event bus with presence and `extra`, as the
/// compose stack runs one: the admin's announcements reach it there.
async fn node_on_redis(
    db: &str,
    redis: &str,
    dir: &std::path::Path,
    extra: &str,
) -> (Service, SocketAddr) {
    let (sip_port, http) = (free_port(), free_port());
    let rtp_start = allocate_rtp_range(200);
    let config = format!(
        r#"
[service]
node_id = "e2e-people"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
realm = "{REALM}"

[presence]
enabled = true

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

[logging]
level = "info"
format = "compact"
{extra}
"#,
        rtp_end = rtp_start + 200,
        dir = dir.display(),
    );
    let service = Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
    (service, SocketAddr::from(([127, 0, 0, 1], sip_port)))
}

/// The admin, as far as the node can tell: announcements on Redis's bus
/// under a node of its own.
async fn admin_bus(redis: &str) -> fcp_storage_redis::event_bus::RedisEventBus {
    fcp_storage_redis::event_bus::RedisEventBus::new(
        fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: redis.to_string(),
            ..Default::default()
        })
        .await
        .unwrap(),
        "e2e-admin".into(),
    )
}

/// `presence.user_changed` for a user, as the admin announces it.
fn user_changed(
    seed: &Seed,
    user: &fcp_core::storage::User,
    state: &str,
    label: Option<&str>,
    note: Option<&str>,
) -> PlatformEvent {
    PlatformEvent::Presence(PresenceEvent::UserChanged {
        user_id: user.id.to_string(),
        username: user.username.clone(),
        extension: user.extension.clone(),
        state: state.into(),
        label: label.map(String::from),
        note: note.map(String::from),
        idle: false,
        tenant_id: seed.tenant_id,
        timestamp: SystemTime::now(),
    })
}

/// The first presence NOTIFY whose body has every one of `wanted`, or
/// the last one seen.
async fn pidf(phone: &Phone, wanted: &[&str]) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SOON;
    let mut last = None;
    while tokio::time::Instant::now() < deadline {
        if let Some(PhoneEvent::Notify { event, body, .. }) =
            phone.next_event(Duration::from_millis(250)).await
        {
            if event.starts_with("presence") {
                if wanted.iter().all(|w| body.contains(w)) {
                    return Some(body);
                }
                last = Some(body);
            }
        }
    }
    last
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_watcher_sees_the_persons_presence_over_their_calls() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node_on_redis(db.url(), &redis, dir.path(), "").await;

    // Bob chose a status of his own, "At lunch" (away), before the node
    // started hearing of him.
    let carol = seed.user("carol", "Carol-pw-2026!", "2001").await;
    let bob = seed.user("bob", "Bob-pw-2026!", "2002").await;
    let storage = seed.storage();
    let bob_row = storage
        .get_user_in_tenant("bob", &seed.tenant_id)
        .await
        .unwrap()
        .unwrap();
    let lunch = OwnStatus {
        id: fcp_core::presence_status::new_status_id(),
        tenant_id: seed.tenant_id,
        user_id: bob_row.id,
        label: "At lunch".into(),
        state: StatusState::Away,
        position: 0,
        updated_at: SystemTime::now(),
        deleted_at: None,
    };
    storage.put_own_status(&lunch).await.unwrap();
    storage
        .put_chosen_status(&ChosenStatus {
            tenant_id: seed.tenant_id,
            user_id: bob_row.id,
            status: lunch.id.clone(),
            note: None,
            until: None,
            updated_at: SystemTime::now(),
        })
        .await
        .unwrap();
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, sip)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);

    // Carol watches him: told at once, from the database.
    let carol_phone = Phone::new(&carol.username, &carol.password, REALM, sip)
        .await
        .unwrap();
    let sub = carol_phone
        .subscribe(&format!("sip:bob@{REALM}"), "presence", 600, None)
        .await
        .unwrap();
    assert_eq!(sub.code, 200, "the subscription is accepted");
    let first = pidf(&carol_phone, &["<rpid:away/>"])
        .await
        .expect("his presence at once");
    assert!(first.contains("<basic>open</basic>"), "{first}");
    assert!(first.contains("<rpid:away/>"), "away: {first}");
    assert!(first.contains("At lunch"), "with his label: {first}");

    // On a call: on the phone, his label kept.
    let bus = admin_bus(&redis).await;
    let say = |state, note| user_changed(&seed, &bob_row, state, Some("At lunch"), note);
    bus.publish(say("on_call", None)).await.unwrap();
    let body = pidf(&carol_phone, &["on-the-phone"])
        .await
        .expect("told he is on a call");
    assert!(body.contains("<rpid:on-the-phone/>"), "{body}");
    assert!(body.contains("On the phone · At lunch"), "{body}");

    // The call over, a note: away again, with it.
    bus.publish(say("away", Some("back at 2"))).await.unwrap();
    let body = pidf(&carol_phone, &["<rpid:away/>"])
        .await
        .expect("told he is away again");
    assert!(body.contains("<rpid:away/>"), "{body}");
    assert!(body.contains("At lunch — back at 2"), "{body}");

    // A new note alone is told too.
    bus.publish(say("away", Some("back at 3"))).await.unwrap();
    let body = pidf(&carol_phone, &["back at 3"])
        .await
        .expect("told the new note");
    assert!(body.contains("At lunch — back at 3"), "{body}");

    // Signed out everywhere: closed.
    bus.publish(user_changed(&seed, &bob_row, "offline", None, None))
        .await
        .unwrap();
    let body = pidf(&carol_phone, &["closed"])
        .await
        .expect("told he signed out");
    assert!(body.contains("<basic>closed</basic>"), "{body}");

    service.stop().await;
    db.drop_db().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_offers_calls_to_an_agent_who_chose_busy_and_not_to_one_in_dnd() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    // Eve is first in line, then Dana.
    let (service, sip) = node_on_redis(
        db.url(),
        &redis,
        dir.path(),
        r#"
[queue]
enabled = true

[queue.queues.support]
name = "support"
extension = "7000"
strategy = "linear"
agents = ["eve", "dana"]
"#,
    )
    .await;

    let alice = seed.user("alice", "Alice-pw-2026!", "2001").await;
    let dana = seed.user("dana", "Dana-pw-2026!", "2004").await;
    let eve = seed.user("eve", "Eve-pw-2026!", "2005").await;
    let phone = |u: &fcp_testkit::seed::SeededUser| {
        let (name, pw) = (u.username.clone(), u.password.clone());
        async move {
            let p = Phone::new(&name, &pw, REALM, sip).await.unwrap();
            assert_eq!(p.register().await.unwrap(), 200, "{name} registers");
            p
        }
    };
    let (alice_phone, dana_phone, eve_phone) =
        (phone(&alice).await, phone(&dana).await, phone(&eve).await);
    let _dana_in = dana_phone.call("*50").await.unwrap();
    let _eve_in = eve_phone.call("*50").await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Dana chose Busy; Eve is in do not disturb.
    let storage = seed.storage();
    let row = |name: &'static str| async move {
        storage
            .get_user_in_tenant(name, &seed.tenant_id)
            .await
            .unwrap()
            .unwrap()
    };
    let bus = admin_bus(&redis).await;
    bus.publish(user_changed(&seed, &row("dana").await, "busy", None, None))
        .await
        .unwrap();
    bus.publish(user_changed(&seed, &row("eve").await, "dnd", None, None))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Alice calls the queue: Dana is offered it, Eve is passed over.
    let call = alice_phone.call("7000").await.unwrap();
    let offered = dana_phone.incoming(Duration::from_secs(15)).await;
    let eve_rang = eve_phone
        .incoming(Duration::from_millis(200))
        .await
        .is_some();
    if offered.is_none() || eve_rang {
        let logs = service.kill().await;
        panic!(
            "Dana offered: {}, Eve rang: {eve_rang}\n{logs}",
            offered.is_some()
        );
    }
    let _ = call.hangup().await;

    service.stop().await;
    db.drop_db().await;
}

/// A parking slot's busy lamp (`docs/PARKING.md` §3): a phone watching
/// `4320` sees it confirmed while a call waits there, and idle once the
/// call is taken back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_parking_slots_lamp_lights_while_a_call_waits_in_it() {
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node_on_redis(
        db.url(),
        &redis,
        dir.path(),
        "\n[pbx.parking]\nenabled = true\n",
    )
    .await;
    let globex = seed.tenant("globex", GLOBEX).await;
    let lot = fcp_core::parking::ParkingLot::new(globex, "Lobby", "4320", "4321");
    fcp_core::parking::ParkingLotStore::put_parking_lot(seed.storage(), &lot)
        .await
        .unwrap();
    let carol = seed
        .user_in(globex, "carol-globex", "carol-pw", "2101")
        .await;
    let bob = seed.user_in(globex, "bob-globex", "bob-pw", "2102").await;
    let alice = seed
        .user_in(globex, "alice-globex", "alice-pw", "2103")
        .await;
    let phone = |u: &fcp_testkit::seed::SeededUser| {
        let (name, pw) = (u.username.clone(), u.password.clone());
        async move {
            let p = Phone::new(&name, &pw, GLOBEX, sip).await.unwrap();
            assert_eq!(p.register().await.unwrap(), 200, "{name} registers");
            p
        }
    };
    let (carol_phone, bob_phone, alice_phone) =
        (phone(&carol).await, phone(&bob).await, phone(&alice).await);
    // Another tenant with the same number and no lot: its phone watching
    // 4320 in its own domain must never see globex's slot.
    const ACME: &str = "acme.e2e.local";
    let acme = seed.tenant("acme", ACME).await;
    let mallory = seed
        .user_in(acme, "mallory-acme", "mallory-pw", "3101")
        .await;
    let mallory_phone = Phone::new(&mallory.username, &mallory.password, ACME, sip)
        .await
        .unwrap();
    assert_eq!(mallory_phone.register().await.unwrap(), 200);
    let acme_sub = mallory_phone
        .subscribe(&format!("sip:4320@{ACME}"), "dialog", 600, None)
        .await
        .unwrap();

    let slot = format!("sip:4320@{GLOBEX}");
    let sub = carol_phone
        .subscribe(&slot, "dialog", 600, None)
        .await
        .unwrap();
    if sub.code != 200 {
        let logs = service.kill().await;
        panic!("the slot's subscription was answered {}\n{logs}", sub.code);
    }
    let first = lamp(&carol_phone).await.expect("the lamp at once");
    assert!(!first.contains("<state>confirmed"), "empty: {first}");

    // Bob parks Alice in 4320: the lamp lights.
    let call = alice_phone.call(&bob.extension).await.unwrap();
    let Some(incoming) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("answered");
    assert_eq!(
        bob_call.refer(&format!("sip:4320@{sip}")).await.unwrap(),
        202
    );
    let mut lit = None;
    for _ in 0..8 {
        match lamp(&carol_phone).await {
            Some(body) if body.contains("<state>confirmed") => {
                lit = Some(body);
                break;
            }
            Some(_) => continue,
            None => break,
        }
    }
    let Some(lit) = lit else {
        let logs = service.kill().await;
        panic!("the slot's lamp did not light\n{logs}");
    };
    assert!(lit.contains("4320"), "{lit}");
    // Acme's own 4320 is watched (an extension no lot holds there), and
    // stays dark while globex's call waits in globex's slot.
    assert_eq!(acme_sub.code, 200, "acme's 4320 was not watched");
    while let Some(body) = lamp(&mallory_phone).await {
        assert!(
            !body.contains("<state>confirmed"),
            "acme's 4320 lit for globex's parked call: {body}"
        );
    }

    // Bob dials 4320 and takes her back: the lamp goes out.
    let retrieve = bob_phone.call("4320").await.unwrap();
    retrieve
        .answered(SOON)
        .await
        .expect("the retrieve is answered");
    let mut out = false;
    for _ in 0..8 {
        match lamp(&carol_phone).await {
            Some(body) if !body.contains("<state>confirmed") => {
                out = true;
                break;
            }
            Some(_) => continue,
            None => break,
        }
    }
    assert!(out, "the slot's lamp did not go out");
    retrieve.hangup().await.unwrap();
    service.stop().await;
    db.drop_db().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_source_guessing_a_password_by_subscribe_is_blocked() {
    // `docs/EDGE_SECURITY.md` §2.8: wrong credentials on a presence
    // SUBSCRIBE count toward a block as a REGISTER's do — the presence
    // handler was never told where a request came from, so a scanner
    // turned away from REGISTER could go on guessing here.
    let Some(db) = TestDatabase::create().await else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let seed = Seed::new(db.url(), REALM).await;
    let (sip_port, http) = (free_port(), free_port());
    let rtp_start = allocate_rtp_range(20);
    let dir = tempfile::tempdir().unwrap();
    let config = format!(
        r#"
[service]
node_id = "e2e-presence-block"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"
max_auth_failures_per_source = 6
auth_block_secs = 600

[registrar]
auth_enabled = true
realm = "{REALM}"

[presence]
enabled = true

[storage]
database_url = "{db}"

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

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        rtp_end = rtp_start + 20,
        dir = dir.path().display(),
    );
    let service = Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
    let sip = SocketAddr::from(([127, 0, 0, 1], sip_port));
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    let bob_aor = format!("sip:{}@{REALM}", bob.username);

    // Each guess is two failures: the phone tries again on a fresh nonce.
    let scanner = Phone::bound_to("127.0.0.3:0", &alice.username, "guess", REALM, sip)
        .await
        .unwrap();
    for attempt in 1..=3 {
        let sub = scanner
            .subscribe(&bob_aor, "presence", 600, None)
            .await
            .unwrap_or_else(|e| panic!("guess {attempt}: {e}"));
        assert!(
            matches!(sub.code, 401 | 403),
            "guess {attempt} answered {}",
            sub.code
        );
    }
    // Blocked: nothing it sends is read, so nothing is answered.
    assert!(
        scanner
            .subscribe(&bob_aor, "presence", 600, None)
            .await
            .is_err(),
        "a blocked source was answered"
    );
    let (_, status) = fcp_testkit::smoke::http_get(&loopback(http, "/status"))
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_str(&status).unwrap();
    assert_eq!(
        status["auth_block"]["blocked"][0]["source"], "127.0.0.3",
        "{status}"
    );

    // Alice herself, from her own address, is not.
    let phone = Phone::new(&alice.username, &alice.password, REALM, sip)
        .await
        .unwrap();
    let sub = phone
        .subscribe(&bob_aor, "presence", 600, None)
        .await
        .unwrap();
    assert_eq!(sub.code, 200, "alice watches bob");

    service.stop().await;
    db.drop_db().await;
}

/// One SUBSCRIBE from SIPp, a client that is not ours, to `user@domain` as
/// `auth`: its first final answer (`tests/sipp/subscribe_once.xml`).
async fn sipp_subscribe(
    sipp: &fcp_testkit::sipp::Sipp,
    sip: SocketAddr,
    user: &str,
    domain: &str,
    auth: (&str, &str),
    event: &str,
) -> u16 {
    let scenario = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sipp/subscribe_once.xml");
    let out = sipp
        .start(
            std::path::Path::new(scenario),
            Some(sip),
            &[
                ("user", user),
                ("from", auth.0),
                ("domain", domain),
                ("event", event),
                ("extra", "Accept: application/dialog-info+xml"),
                ("expires", "600"),
            ],
            &[
                "-au",
                auth.0,
                "-ap",
                auth.1,
                "-auth_uri",
                &format!("{user}@{domain}"),
                "-aa",
            ],
        )
        .wait(Duration::from_secs(40))
        .await;
    assert_eq!(
        out.code,
        Some(0),
        "SIPp failed\n{}\n{}",
        out.errors,
        out.messages
    );
    // The answer after the first challenge, or the first if none.
    let codes: Vec<u16> = out
        .messages
        .lines()
        .filter_map(|l| l.strip_prefix("SIP/2.0 "))
        .filter_map(|l| l.get(..3)?.parse::<u16>().ok())
        .filter(|c| *c >= 200)
        .collect();
    match codes.as_slice() {
        [401, then, ..] => *then,
        [first, ..] => *first,
        [] => panic!("no final answer\n{}", out.messages),
    }
}

/// A parking slot asked for by a client that is not ours
/// (`docs/DEEP_TESTING_2.md` D2, `docs/PARKING.md` §3): its own tenant's
/// phone may watch it; another tenant's credentials are not known in the
/// slot's tenant and are challenged again, as a wrong password is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_parking_slot_is_watched_only_from_its_own_tenant() {
    let Some(sipp) = fcp_testkit::sipp::Sipp::find() else {
        return;
    };
    let (Some(db), Some(redis)) = (TestDatabase::create().await, private_redis_url()) else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL or FCP_TEST_REDIS_URL is not set");
        return;
    };
    const ACME: &str = "acme.e2e.local";
    let seed = Seed::new(db.url(), REALM).await;
    let dir = tempfile::tempdir().unwrap();
    let (service, sip) = node_on_redis(
        db.url(),
        &redis,
        dir.path(),
        "\n[pbx.parking]\nenabled = true\n",
    )
    .await;
    let globex = seed.tenant("globex", GLOBEX).await;
    let acme = seed.tenant("acme", ACME).await;
    let lot = fcp_core::parking::ParkingLot::new(globex, "Lobby", "4320", "4321");
    fcp_core::parking::ParkingLotStore::put_parking_lot(seed.storage(), &lot)
        .await
        .unwrap();
    let carol = seed
        .user_in(globex, "carol-globex", "carol-pw", "2101")
        .await;
    let mallory = seed
        .user_in(acme, "mallory-acme", "mallory-pw", "3101")
        .await;
    let carol_auth = (carol.username.as_str(), carol.password.as_str());
    let mallory_auth = (mallory.username.as_str(), mallory.password.as_str());

    let answers = [
        (
            "globex's own phone",
            sipp_subscribe(&sipp, sip, "4320", GLOBEX, carol_auth, "dialog").await,
            200,
        ),
        (
            "acme's phone at globex's slot",
            sipp_subscribe(&sipp, sip, "4320", GLOBEX, mallory_auth, "dialog").await,
            401,
        ),
        (
            "wrong credentials",
            sipp_subscribe(&sipp, sip, "4320", GLOBEX, (carol_auth.0, "nope"), "dialog").await,
            401,
        ),
    ];
    // Acme has no lot: by its own domain, 4320 is nothing of globex's.
    let own_domain = sipp_subscribe(&sipp, sip, "4320", ACME, mallory_auth, "dialog").await;
    let logs = service.stop().await;
    for (what, got, want) in answers {
        assert_eq!(got, want, "{what}\n{logs}");
    }
    eprintln!("acme's phone at 4320@{ACME}: {own_domain}");
    db.drop_db().await;
}
