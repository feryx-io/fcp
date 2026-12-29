//! SDES-SRTP toward a softphone (`docs/SOFTPHONE.md` phase A5): a device
//! registered over TLS is offered `RTP/SAVP` with the node's key for the
//! call, a device of the same user registered over UDP is offered plain RTP,
//! and the encrypting device's answer is taken. A TLS phone behind NAT is
//! heard and hears whichever end of the call it is. Skipped without
//! `FCP_TEST_DATABASE_URL`.

use fcp_core::storage::{CredentialStore, LineBindingStore, PhoneNumberStore, VoicemailStore};
use fcp_testkit::certs::ClusterCa;
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::{loopback, toml_path};
use fcp_testkit::{free_port, Phone, PhoneEvent, Seed, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const REALM: &str = "e2e.local";
const SOON: Duration = Duration::from_secs(5);

/// A call manager with a TLS listener, and the way in to it.
struct Stack {
    service: Service,
    seed: Seed,
    db: TestDatabase,
    udp: SocketAddr,
    tls: SocketAddr,
    ca: ClusterCa,
    _dir: tempfile::TempDir,
}

async fn stack() -> Option<Stack> {
    let db = TestDatabase::create().await?;
    let seed = Seed::new(db.url(), REALM).await;
    let (sip, sips, http) = (free_port(), free_port(), free_port());
    let rtp_start = allocate_rtp_range(20);
    let dir = tempfile::tempdir().unwrap();
    let ca = ClusterCa::new(dir.path());
    let cert = ca.node("e2e-srtp");
    let config = format!(
        r#"
[service]
node_id = "e2e-srtp"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
sips_bind = "127.0.0.1:{sips}"
tls_cert_path = "{cert}"
tls_key_path = "{key}"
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
        cert = toml_path(&cert.cert_path),
        key = toml_path(&cert.key_path),
        db = db.url(),
        dir = toml_path(dir.path()),
        rtp_end = rtp_start + 20,
    );
    let service = Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
    let (udp, tls) = (
        SocketAddr::from(([127, 0, 0, 1], sip)),
        SocketAddr::from(([127, 0, 0, 1], sips)),
    );

    Some(Stack {
        service,
        seed,
        db,
        udp,
        tls,
        ca,
        _dir: dir,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_softphone_registered_over_tls_is_offered_srtp() {
    let Some(Stack {
        service,
        seed,
        db,
        udp,
        tls,
        ca,
        _dir,
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    // Bob's softphone over TLS, his desk phone over UDP.
    let softphone = Phone::new_tls(&bob.username, &bob.password, REALM, tls, &ca.ca_path)
        .await
        .unwrap();
    assert_eq!(softphone.register().await.unwrap(), 200);
    let desk = Phone::new(&bob.username, &bob.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(desk.register().await.unwrap(), 200);
    let alice_phone = Phone::new(&alice.username, &alice.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);

    let call = alice_phone.call(&bob.extension).await.unwrap();
    let (Some(at_soft), Some(at_desk)) =
        (softphone.incoming(SOON).await, desk.incoming(SOON).await)
    else {
        let logs = service.kill().await;
        panic!("both of Bob's phones should ring\n{logs}");
    };
    let soft_offer = String::from_utf8_lossy(at_soft.body()).to_string();
    let desk_offer = String::from_utf8_lossy(at_desk.body()).to_string();
    assert!(soft_offer.contains(" RTP/SAVP "), "TLS: {soft_offer}");
    assert!(
        soft_offer.contains("a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:"),
        "TLS: {soft_offer}"
    );
    assert!(desk_offer.contains(" RTP/AVP "), "UDP: {desk_offer}");
    assert!(!desk_offer.contains("a=crypto"), "UDP: {desk_offer}");

    // The softphone answers; the call is up.
    let bob_call = at_soft.answer().await.unwrap();
    call.answered(SOON).await.expect("answered");
    call.hangup().await.unwrap();
    assert!(bob_call.ended(SOON).await);

    service.stop().await;
    db.drop_db().await;
}

/// An encrypted caller over TLS who holds and resumes is answered by the
/// node with its own key each time — not in the clear, which would tell a
/// phone to drop its encryption while the node still expects it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_encrypted_caller_on_hold_keeps_its_key() {
    let Some(Stack {
        service,
        seed,
        db,
        udp,
        tls,
        ca,
        _dir,
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    let alice_phone = Phone::new_tls(&alice.username, &alice.password, REALM, tls, &ca.ca_path)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);

    let call = alice_phone
        .call_offering_srtp(&bob.extension, CRYPTO)
        .await
        .unwrap();
    let Some(incoming) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("answered");
    let key_of = |sdp: &str| {
        sdp.lines()
            .find_map(|l| l.strip_prefix("a=crypto:"))
            .map(str::to_string)
    };
    let first = call.answer_sdp().expect("the answer");
    let node_key = key_of(&first).unwrap_or_else(|| panic!("answered in the clear: {first}"));

    for (direction, answered) in [("sendonly", "recvonly"), ("sendrecv", "sendrecv")] {
        let (code, answer) = call
            .reinvite_offering_srtp(direction, CRYPTO)
            .await
            .unwrap();
        assert_eq!(code, 200, "{direction}: {answer}");
        assert!(
            answer.contains(" RTP/SAVP "),
            "{direction} answered in the clear: {answer}"
        );
        assert_eq!(
            key_of(&answer).as_deref(),
            Some(node_key.as_str()),
            "{direction}: the node's key changed: {answer}"
        );
        assert!(
            answer.contains(&format!("a={answered}")),
            "{direction}: {answer}"
        );
    }

    call.hangup().await.unwrap();
    assert!(bob_call.ended(SOON).await);
    service.stop().await;
    db.drop_db().await;
}

/// A key a test phone offers.
const CRYPTO: &str = "1 AES_CM_128_HMAC_SHA1_80 inline:WVNfX19zZW1jdGwgKCkgewkyMjA7fQp9CnVubGVz";

/// A phone offering SDES over UDP named its key to anyone on the path
/// (`docs/NAT_AND_TLS.md` §3.2, T2b): the node does not take it, and
/// answers with plain RTP — at the start and when the phone holds,
/// resumes or names a key again — rather than refusing the call. The
/// callee is offered plain RTP and the call goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_offering_a_key_over_udp_is_answered_in_the_clear() {
    let Some(Stack {
        service,
        seed,
        db,
        udp,
        _dir,
        ..
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    let alice_phone = Phone::new(&alice.username, &alice.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);

    let call = alice_phone
        .call_offering_srtp(&bob.extension, CRYPTO)
        .await
        .unwrap();
    let Some(incoming) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let bob_offer = String::from_utf8_lossy(incoming.body()).to_string();
    assert!(bob_offer.contains(" RTP/AVP "), "Bob: {bob_offer}");
    assert!(!bob_offer.contains("a=crypto"), "Bob: {bob_offer}");
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("answered, not refused");
    let first = call.answer_sdp().expect("the answer");
    assert!(first.contains(" RTP/AVP "), "keyed over UDP: {first}");
    assert!(!first.contains("a=crypto"), "keyed over UDP: {first}");

    for direction in ["sendonly", "sendrecv"] {
        let (code, answer) = call
            .reinvite_offering_srtp(direction, CRYPTO)
            .await
            .unwrap();
        assert_eq!(code, 200, "{direction}: {answer}");
        assert!(answer.contains(" RTP/AVP "), "{direction}: {answer}");
        assert!(!answer.contains("a=crypto"), "{direction}: {answer}");
    }

    call.hangup().await.unwrap();
    assert!(bob_call.ended(SOON).await);
    let logs = service.stop().await;
    assert!(
        logs.contains("A phone offered SDES keys in the clear"),
        "the node says why: {logs}"
    );
    db.drop_db().await;
}

/// A client that is not ours, over TLS (`docs/DEEP_TESTING_2.md` D2,
/// `docs/NAT_AND_TLS.md` §3.2): each of its RFC 5626 keepalives, a CRLF
/// ping, is answered with the single-CRLF pong RFC 5626 §4.4.1 asks for
/// (#627), and the connection carries SIP after them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keepalives_over_tls_are_answered_and_leave_the_connection_carrying_sip() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(stack) = stack().await else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let (mut tls, _) = fcp_testkit::tls::handshake(stack.tls, &stack.ca.ca_path, "e2e-srtp")
        .await
        .expect("TLS to the node");
    let mut buf = [0u8; 4096];

    // Three pings, as a phone's timer would send them, each answered.
    for _ in 0..3 {
        tls.write_all(b"\r\n\r\n").await.unwrap();
        let n = tokio::time::timeout(Duration::from_secs(2), tls.read(&mut buf))
            .await
            .expect("a pong within 2 s")
            .expect("read");
        assert_eq!(&buf[..n], b"\r\n", "the pong is a single CRLF");
    }

    let local = tls.get_ref().0.local_addr().unwrap();
    let options = format!(
        "OPTIONS sip:{REALM} SIP/2.0\r\n\
         Via: SIP/2.0/TLS {local};branch=z9hG4bK-d2-keepalive\r\n\
         Max-Forwards: 70\r\n\
         From: <sip:probe@{REALM}>;tag=d2\r\n\
         To: <sip:{REALM}>\r\n\
         Call-ID: d2-keepalive@{local}\r\n\
         CSeq: 1 OPTIONS\r\n\
         Content-Length: 0\r\n\r\n"
    );
    tls.write_all(options.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !String::from_utf8_lossy(&got).contains("\r\n\r\n") {
        let n = tokio::time::timeout_at(deadline, tls.read(&mut buf))
            .await
            .expect("an answer to OPTIONS after the pings")
            .expect("read");
        assert!(n > 0, "the node closed the connection");
        got.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&got);
    assert!(
        text.trim_start().starts_with("SIP/2.0 200"),
        "OPTIONS after the pings: {text}"
    );
    stack.service.stop().await;
    stack.db.drop_db().await;
}

/// A caller on TLS behind a router names a LAN address in its Contact, so
/// the node can reach it only down the connection its INVITE came on. The
/// callee's hangup reaches it down that connection (#627); the BYE went to
/// the Contact and never arrived, so the caller never heard the call end.
/// (The callee's hold first: the node answers it with its music, and the
/// call goes on.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_callee_holds_and_hangs_up_a_tls_caller_behind_nat() {
    let Some(Stack {
        service,
        seed,
        db,
        tls,
        ca,
        _dir,
        ..
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    // Alice names an address she is not at; she connects from 127.0.0.1.
    let lan: std::net::IpAddr = "127.0.0.9".parse().unwrap();
    let alice_phone = Phone::behind_nat_tls(
        "127.0.0.1:0",
        lan,
        &alice.username,
        &alice.password,
        REALM,
        tls,
        &ca.ca_path,
    )
    .await
    .unwrap();
    let bob_phone = Phone::new_tls(&bob.username, &bob.password, REALM, tls, &ca.ca_path)
        .await
        .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    assert_eq!(bob_phone.register().await.unwrap(), 200);

    let call = alice_phone.call(&bob.extension).await.unwrap();
    let Some(incoming) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("answered");

    // Bob holds, and the call goes on.
    let held = bob_call.hold().await;
    if !matches!(held, Ok(200)) {
        let logs = service.kill().await;
        panic!("Bob's hold: {held:?}\n{logs}");
    }
    // Bob hangs up: Alice hears the BYE down her connection.
    bob_call.hangup().await.unwrap();
    if !call.ended(SOON).await {
        let logs = service.kill().await;
        panic!("Alice never heard the call end\n{logs}");
    }

    service.stop().await;
    db.drop_db().await;
}

/// The body of the next NOTIFY of `event`, in the subscription `call_id`
/// when given (presence's NOTIFYs carry a Call-ID of their own).
async fn notified(phone: &Phone, call_id: Option<&str>, event: &str) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SOON;
    while tokio::time::Instant::now() < deadline {
        if let Some(PhoneEvent::Notify {
            call_id: theirs,
            event: package,
            body,
            ..
        }) = phone.next_event(Duration::from_millis(250)).await
        {
            if call_id.is_none_or(|c| c == theirs) && package.starts_with(event) {
                return Some(body);
            }
        }
    }
    None
}

/// A desk phone on TLS behind a router names a LAN address in its
/// Contact, so a subscription's NOTIFYs reach it only down the connection
/// its SUBSCRIBE came on (#627, T1b): its lamp for a colleague, lit when
/// the colleague is rung, and its own message waiting. They went to the
/// Contact and never arrived.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tls_phone_behind_nat_is_told_its_lamps_and_its_messages() {
    let Some(Stack {
        service,
        seed,
        db,
        udp,
        tls,
        ca,
        _dir,
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    let carol = seed.user("carol", "carol-pw", "1003").await;

    // Alice has a mailbox with one new message.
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
        "1001".into(),
        "1234".into(),
    );
    let mailbox_id = mailbox.id.to_string();
    storage.put_phone_number(number).await.unwrap();
    storage.put_line_binding(binding).await.unwrap();
    storage.put_mailbox(mailbox).await.unwrap();
    storage
        .put_message(fcp_core::VoicemailMessage::new(
            mailbox_id,
            "sip:+15125550901@pstn".into(),
            10,
            _dir.path().join("m1.wav"),
        ))
        .await
        .unwrap();

    // Alice names an address she is not at; she connects from 127.0.0.1.
    let lan: std::net::IpAddr = "127.0.0.9".parse().unwrap();
    let alice_phone = Phone::behind_nat_tls(
        "127.0.0.1:0",
        lan,
        &alice.username,
        &alice.password,
        REALM,
        tls,
        &ca.ca_path,
    )
    .await
    .unwrap();
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(bob_phone.register().await.unwrap(), 200);
    let carol_phone = Phone::new(&carol.username, &carol.password, REALM, udp)
        .await
        .unwrap();
    assert_eq!(carol_phone.register().await.unwrap(), 200);

    // Her messages, at once.
    let messages = alice_phone
        .subscribe(&alice.username, "message-summary", 600, None)
        .await
        .unwrap();
    assert_eq!(messages.code, 200, "the message-summary subscription");
    let Some(body) = notified(&alice_phone, Some(&messages.call_id), "message-summary").await
    else {
        let logs = service.kill().await;
        panic!("Alice was never told her messages\n{logs}");
    };
    assert!(body.contains("Messages-Waiting: yes"), "{body}");

    // Bob's lamp: idle at once, then lit while Carol rings him.
    let lamp = alice_phone
        .subscribe(&bob.extension, "dialog", 600, None)
        .await
        .unwrap();
    assert_eq!(lamp.code, 200, "the dialog subscription");
    if notified(&alice_phone, None, "dialog").await.is_none() {
        let logs = service.kill().await;
        panic!("Alice was never shown Bob's lamp\n{logs}");
    }
    let call = carol_phone.call(&bob.extension).await.unwrap();
    let Some(_ringing) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let deadline = tokio::time::Instant::now() + SOON;
    let mut lit = false;
    while !lit && tokio::time::Instant::now() < deadline {
        lit = notified(&alice_phone, None, "dialog")
            .await
            .is_some_and(|body| body.contains("<state>early</state>") || body.contains(">early<"));
    }
    if !lit {
        let logs = service.kill().await;
        panic!("Bob's lamp never lit on Alice's phone\n{logs}");
    }
    drop(call);

    service.stop().await;
    db.drop_db().await;
}

/// A desk phone on TLS behind a router, without RFC 5626 outbound, names
/// its LAN address in its Contact and SDP. Rung down its connection, it
/// answers from the router's address: its RTP is learned from there, as a
/// caller's is. Found by D8a from outside D8 (`docs/DEEP_TESTING_2.md`
/// D8a): the callee's leg was read off the Contact the registrar keeps for
/// a TLS phone, a LAN address, so the node sent its audio to that address
/// and refused what came from the router.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tls_phones_behind_nat_hear_each_other() {
    let Some(Stack {
        service,
        seed,
        db,
        tls,
        ca,
        _dir,
        ..
    }) = stack().await
    else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    // Each names an address it is not at; both connect from 127.0.0.1.
    let lan: std::net::IpAddr = "127.0.0.9".parse().unwrap();
    let phone = |user: &fcp_testkit::seed::SeededUser| {
        let (ca, user) = (ca.ca_path.clone(), user.clone());
        async move {
            Phone::behind_nat_tls(
                "127.0.0.1:0",
                lan,
                &user.username,
                &user.password,
                REALM,
                tls,
                &ca,
            )
            .await
            .unwrap()
        }
    };
    let (alice_phone, bob_phone) = (phone(&alice).await, phone(&bob).await);
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    assert_eq!(bob_phone.register().await.unwrap(), 200);

    let call = alice_phone.call(&bob.extension).await.unwrap();
    let Some(incoming) = bob_phone.incoming(SOON).await else {
        let logs = service.kill().await;
        panic!("Bob's phone did not ring\n{logs}");
    };
    let bob_call = incoming.answer().await.unwrap();
    call.answered(SOON).await.expect("answered");
    call.media().play_tone(440.0, 3000);
    bob_call.media().play_tone(880.0, 3000);
    let bob_hears = bob_call.media().heard(440, SOON).await;
    let alice_hears = call.media().heard(880, SOON).await;
    if !(bob_hears && alice_hears) {
        let (a, b) = (
            call.media().packets_received(),
            bob_call.media().packets_received(),
        );
        let logs = service.kill().await;
        panic!(
            "Bob (the callee) hears Alice: {bob_hears} ({b} packets); \
             Alice hears Bob: {alice_hears} ({a} packets)\n{logs}"
        );
    }
    call.hangup().await.unwrap();
    assert!(bob_call.ended(SOON).await);

    service.stop().await;
    db.drop_db().await;
}
