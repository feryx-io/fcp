//! The call manager between two baresip phones, a softphone that is not
//! ours, with real media (`docs/DEEP_TESTING.md` D2): each phone sends a
//! tone and the test listens to what the other heard, through codecs,
//! transcoding, DTMF and SRTP. Skipped without `FCP_TEST_DATABASE_URL`,
//! or without baresip unless `FCP_BARESIP_TESTS=required`.

use fcp_testkit::baresip::{Baresip, BaresipPhone, PhoneSetup};
use fcp_testkit::certs::ClusterCa;
use fcp_testkit::seed::SeededUser;
use fcp_testkit::smoke::{http_get, loopback, toml_path};
use fcp_testkit::{free_port, Seed, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const REALM: &str = "e2e.local";
/// Alice's tone, and Bob's.
const ALICE_HZ: f32 = 440.0;
const BOB_HZ: f32 = 880.0;
/// How long a call runs before its sound is judged.
const TALK: Duration = Duration::from_secs(3);

/// A call manager on a fresh database.
struct Stack {
    service: tokio::sync::Mutex<Option<Service>>,
    _db: TestDatabase,
    alice: SeededUser,
    bob: SeededUser,
    sip: SocketAddr,
    /// The node's TLS listener, and the CA its certificate is from.
    tls: SocketAddr,
    ca: ClusterCa,
    http: u16,
    _dir: tempfile::TempDir,
}

impl Stack {
    async fn start() -> Option<Self> {
        let db = TestDatabase::create().await?;
        let seed = Seed::new(db.url(), REALM).await;
        let sip_port = free_port();
        let tls_port = free_port();
        let http = free_port();
        let rtp_start = fcp_testkit::media::allocate_rtp_range(40);
        let dir = tempfile::tempdir().expect("tempdir");
        let ca = ClusterCa::new(dir.path());
        let cert = ca.node("baresip-call-manager");
        let config = format!(
            r#"
[service]
node_id = "baresip-call-manager"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
sips_bind = "127.0.0.1:{tls_port}"
tls_cert_path = "{cert}"
tls_key_path = "{key}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
auth_invites = true
realm = "{REALM}"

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
level = "{log}"
format = "compact"
"#,
            db = db.url(),
            cert = toml_path(&cert.cert_path),
            key = toml_path(&cert.key_path),
            rtp_end = rtp_start + 40,
            dir = dir.path().display(),
            log = std::env::var("FCP_BARESIP_LOG").unwrap_or_else(|_| "info".into()),
        );
        let service =
            Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
        let alice = seed.user("alice", "alice-pw", "1001").await;
        let bob = seed.user("bob", "bob-pw", "1002").await;
        Some(Self {
            service: tokio::sync::Mutex::new(Some(service)),
            _db: db,
            alice,
            bob,
            sip: SocketAddr::from(([127, 0, 0, 1], sip_port)),
            tls: SocketAddr::from(([127, 0, 0, 1], tls_port)),
            ca,
            http,
            _dir: dir,
        })
    }

    fn setup(&self, user: &SeededUser, tone_hz: f32) -> PhoneSetup {
        PhoneSetup::new(&user.username, &user.password, REALM, self.sip, tone_hz)
    }

    /// Panic with `why`, both phones' output and the node's log.
    async fn fail(&self, why: &str, phones: &[&BaresipPhone]) -> ! {
        for phone in phones {
            eprintln!("--- {} ---\n{}", phone.user, phone.log());
        }
        if let Some(service) = self.service.lock().await.take() {
            eprintln!("--- call manager ---\n{}", service.kill().await);
        }
        panic!("{why}");
    }

    /// Once the node holds no calls (or fail after 5 s).
    async fn no_calls_up(&self, phones: &[&BaresipPhone]) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (code, body) = http_get(&loopback(self.http, "/calls"))
                .await
                .expect("/calls");
            assert_eq!(code, 200, "{body}");
            let live: serde_json::Value = serde_json::from_str(&body).expect("calls");
            if live["calls"].as_array().is_some_and(|c| c.is_empty()) {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                self.fail(&format!("calls still up: {live}"), phones).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Alice calls Bob, who answers; both talk for [`TALK`], each must
    /// hear the other's tone; Alice hangs up and both calls end. Returns
    /// the phones, still running, for a test that asks more of them.
    async fn call(&self, alice: &BaresipPhone, bob: &BaresipPhone) {
        let both = [alice, bob];
        if let Err(e) = alice
            .dial(&format!("sip:{}@{REALM}", self.bob.extension))
            .await
        {
            self.fail(&format!("dial: {e}"), &both).await;
        }
        for phone in both {
            if let Err(e) = phone
                .event(&["CALL_ESTABLISHED"], Duration::from_secs(10))
                .await
            {
                self.fail(&format!("{}: {e}", phone.user), &both).await;
            }
        }
        tokio::time::sleep(TALK).await;
        let window = TALK.as_millis() as usize / 2;
        if !alice.heard_tone(BOB_HZ as u32, window) {
            self.fail("Alice does not hear Bob", &both).await;
        }
        if !bob.heard_tone(ALICE_HZ as u32, window) {
            self.fail("Bob does not hear Alice", &both).await;
        }
        // The check tells tones apart: nobody hears their own.
        if alice.heard_tone(ALICE_HZ as u32, window) || bob.heard_tone(BOB_HZ as u32, window) {
            self.fail("a phone hears its own tone", &both).await;
        }
    }

    /// Alice hangs up; both see the call close and the node holds none.
    async fn hang_up(&self, alice: &BaresipPhone, bob: &BaresipPhone) {
        let both = [alice, bob];
        if let Err(e) = alice.hangup().await {
            self.fail(&format!("hangup: {e}"), &both).await;
        }
        for phone in both {
            if let Err(e) = phone.event(&["CALL_CLOSED"], Duration::from_secs(10)).await {
                self.fail(&format!("{}: {e}", phone.user), &both).await;
            }
        }
        self.no_calls_up(&both).await;
    }
}

/// baresip, a stack, and Alice's and Bob's phones as `alice` and `bob`
/// set them up (Bob answering at once), or `None` (skip).
async fn phones(
    alice: impl FnOnce(PhoneSetup) -> PhoneSetup,
    bob: impl FnOnce(PhoneSetup) -> PhoneSetup,
) -> Option<(Stack, BaresipPhone, BaresipPhone)> {
    let baresip = Baresip::find()?;
    let stack = Stack::start().await?;
    let alice = baresip
        .phone(alice(stack.setup(&stack.alice, ALICE_HZ)))
        .await
        .expect("alice's phone");
    let mut bob_setup = bob(stack.setup(&stack.bob, BOB_HZ));
    bob_setup.auto_answer = true;
    let bob = baresip.phone(bob_setup).await.expect("bob's phone");
    Some((stack, alice, bob))
}

fn codecs(setup: PhoneSetup, codecs: &[&str]) -> PhoneSetup {
    PhoneSetup {
        codecs: codecs.iter().map(|c| c.to_string()).collect(),
        ..setup
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_carries_sound_both_ways() {
    let Some((stack, alice, bob)) =
        phones(|s| codecs(s, &["PCMU"]), |s| codecs(s, &["PCMU"])).await
    else {
        return;
    };
    stack.call(&alice, &bob).await;
    stack.hang_up(&alice, &bob).await;
}

/// G.722 at both ends: wideband, carried as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_g722_call_carries_sound_both_ways() {
    let Some((stack, alice, bob)) = phones(
        |s| codecs(s, &["G722/16000/1"]),
        |s| codecs(s, &["G722/16000/1"]),
    )
    .await
    else {
        return;
    };
    stack.call(&alice, &bob).await;
    stack.hang_up(&alice, &bob).await;
}

/// Opus at one end and PCMA at the other: the node transcodes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opus_and_pcma_are_transcoded() {
    let Some((stack, alice, bob)) =
        phones(|s| codecs(s, &["opus/48000/2"]), |s| codecs(s, &["PCMA"])).await
    else {
        return;
    };
    stack.call(&alice, &bob).await;
    stack.hang_up(&alice, &bob).await;
}

/// Digits Alice sends reach Bob, as RFC 4733 events (`rtpevent`) and as
/// SIP INFO (`info`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dtmf_reaches_the_far_end_as_events_and_as_info() {
    for mode in ["rtpevent", "info"] {
        let with_mode = |s: PhoneSetup| PhoneSetup {
            dtmf_mode: Some(mode.into()),
            ..codecs(s, &["PCMU"])
        };
        let Some((stack, alice, bob)) = phones(with_mode, with_mode).await else {
            return;
        };
        stack.call(&alice, &bob).await;
        bob.digits_received().await;
        if let Err(e) = alice.send_digits("159#").await {
            stack
                .fail(&format!("{mode}: send digits: {e}"), &[&alice, &bob])
                .await;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        let got = bob.digits_received().await;
        if got != "159#" {
            stack
                .fail(
                    &format!("{mode}: Bob received {got:?}, not \"159#\""),
                    &[&alice, &bob],
                )
                .await;
        }
        stack.hang_up(&alice, &bob).await;
    }
}

/// Both phones registered over TLS, SDES SRTP required at both ends
/// (RFC 4568): the node offers SRTP only to a device whose signalling is
/// encrypted, and the call carries sound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_srtp_call_over_tls_carries_sound_both_ways() {
    let Some(baresip) = Baresip::find() else {
        return;
    };
    let Some(stack) = Stack::start().await else {
        return;
    };
    let srtp = |user: &SeededUser, tone: f32| PhoneSetup {
        media_encryption: Some("srtp-mand".into()),
        tls_ca: Some(stack.ca.ca_path.clone()),
        registrar: stack.tls,
        ..codecs(stack.setup(user, tone), &["PCMU"])
    };
    let alice = baresip
        .phone(srtp(&stack.alice, ALICE_HZ))
        .await
        .expect("alice's phone");
    let bob = baresip
        .phone(PhoneSetup {
            auto_answer: true,
            ..srtp(&stack.bob, BOB_HZ)
        })
        .await
        .expect("bob's phone");
    stack.call(&alice, &bob).await;
    stack.hang_up(&alice, &bob).await;
}

/// One note of the node's built-in hold music (`fcp_sip::hold_music`).
const DEFAULT_MUSIC_HZ: u32 = 659;

/// Alice holds: Bob hears the node's hold music instead of her, and her
/// tone again once she resumes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_party_hears_music_until_resumed() {
    let Some((stack, alice, bob)) =
        phones(|s| codecs(s, &["PCMU"]), |s| codecs(s, &["PCMU"])).await
    else {
        return;
    };
    let both = [&alice, &bob];
    stack.call(&alice, &bob).await;

    if let Err(e) = alice.command("hold", "").await {
        stack.fail(&format!("hold: {e}"), &both).await;
    }
    tokio::time::sleep(TALK).await;
    let window = TALK.as_millis() as usize / 2;
    if !bob.heard_tone(DEFAULT_MUSIC_HZ, window * 2) {
        stack
            .fail("Bob, held, does not hear the hold music", &both)
            .await;
    }
    if bob.heard_tone(ALICE_HZ as u32, window) {
        stack.fail("Bob, held, still hears Alice", &both).await;
    }

    // baresip 1.1 resumes and then answers the command "Invalid
    // argument"; what Bob hears is the judge.
    if let Err(e) = alice.command("resume", "").await {
        eprintln!("resume: {e}");
    }
    tokio::time::sleep(TALK).await;
    if !bob.heard_tone(ALICE_HZ as u32, window) {
        stack
            .fail("Bob does not hear Alice after she resumes", &both)
            .await;
    }
    stack.hang_up(&alice, &bob).await;
}

/// Telephone-event on another payload type than 101
/// (`docs/DEEP_TESTING_2.md` D2): our phone offers it on 96, baresip on
/// its own. Digits cross both ways, each arriving on the number its
/// receiver offered (RFC 4733 §2.1, RFC 3264 §6.1).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn digits_cross_between_telephone_event_payload_types() {
    let Some(baresip) = Baresip::find() else {
        return;
    };
    let Some(stack) = Stack::start().await else {
        return;
    };
    let mut bob_setup = codecs(stack.setup(&stack.bob, BOB_HZ), &["PCMU"]);
    bob_setup.auto_answer = true;
    bob_setup.dtmf_mode = Some("rtpevent".into());
    let bob = baresip.phone(bob_setup).await.expect("bob's phone");
    let alice = fcp_testkit::Phone::new(
        &stack.alice.username,
        &stack.alice.password,
        REALM,
        stack.sip,
    )
    .await
    .unwrap();
    assert_eq!(alice.register().await.unwrap(), 200);
    alice.set_telephone_event_pt(96);

    let call = alice.call(&stack.bob.extension).await.unwrap();
    if call.answered(Duration::from_secs(10)).await.is_err() {
        stack.fail("Bob's baresip did not answer", &[&bob]).await;
    }
    if let Err(e) = bob
        .event(&["CALL_ESTABLISHED"], Duration::from_secs(10))
        .await
    {
        stack.fail(&format!("bob: {e}"), &[&bob]).await;
    }
    // Alice to Bob: sent on the type the node answered her with.
    bob.digits_received().await;
    // Audio between the digits, as a phone sends: baresip's jitter
    // buffer drops a stream of events alone, whose timestamp never moves
    // ("discard old frame"), and reports only the first digit's start.
    call.media().play_tone(ALICE_HZ, 6000);
    for d in ['1', '5', '9', '#'] {
        call.media().send_dtmf(d);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let got = bob.digits_received().await;
    if got != "159#" {
        stack
            .fail(&format!("Bob received {got:?}, not \"159#\""), &[&bob])
            .await;
    }
    // Bob to Alice: they must reach her on 96.
    if let Err(e) = bob.send_digits("24*").await {
        stack.fail(&format!("send digits: {e}"), &[&bob]).await;
    }
    let mut heard = String::new();
    while heard.len() < 3 {
        match call.media().heard_dtmf(Duration::from_secs(3)).await {
            Some(d) => heard.push(d),
            None => break,
        }
    }
    if heard != "24*" {
        stack
            .fail(&format!("Alice heard {heard:?}, not \"24*\""), &[&bob])
            .await;
    }
    call.hangup().await.unwrap();
    let _ = bob.event(&["CALL_CLOSED"], Duration::from_secs(10)).await;
    stack.no_calls_up(&[&bob]).await;
}

/// G.722 kept wideband end to end (`docs/DEEP_TESTING_2.md` D2): both
/// phones at 16 kHz, each sending a tone above 4 kHz that a narrowband
/// hop anywhere would take away, and each hearing the other's at the
/// decoder's 16 kHz.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_g722_call_stays_wideband() {
    const ALICE_WIDE: f32 = 6000.0;
    const BOB_WIDE: f32 = 7000.0;
    let wide = |s: PhoneSetup, hz: f32| PhoneSetup {
        sample_rate: 16_000,
        tone_hz: hz,
        ..codecs(s, &["G722/16000/1"])
    };
    let Some((stack, alice, bob)) = phones(|s| wide(s, ALICE_WIDE), |s| wide(s, BOB_WIDE)).await
    else {
        return;
    };
    let both = [&alice, &bob];
    if let Err(e) = alice
        .dial(&format!("sip:{}@{REALM}", stack.bob.extension))
        .await
    {
        stack.fail(&format!("dial: {e}"), &both).await;
    }
    for phone in both {
        if let Err(e) = phone
            .event(&["CALL_ESTABLISHED"], Duration::from_secs(10))
            .await
        {
            stack.fail(&format!("{}: {e}", phone.user), &both).await;
        }
    }
    tokio::time::sleep(TALK).await;
    let window = TALK.as_millis() as usize / 2;
    let (rate, _) = bob.heard_native();
    if rate != 16_000 {
        stack
            .fail(&format!("Bob decoded at {rate} Hz, not 16 kHz"), &both)
            .await;
    }
    if !bob.heard_tone_native(ALICE_WIDE as u32, window) {
        stack
            .fail(
                "Bob does not hear Alice's 6 kHz: the call went narrowband",
                &both,
            )
            .await;
    }
    if !alice.heard_tone_native(BOB_WIDE as u32, window) {
        stack
            .fail(
                "Alice does not hear Bob's 7 kHz: the call went narrowband",
                &both,
            )
            .await;
    }
    stack.hang_up(&alice, &bob).await;
}

/// A transcoded call's timestamps on the receiver's clock
/// (`docs/NAT_AND_TLS.md` N2, `docs/DEEP_TESTING_2.md` D2): baresip
/// sends Opus at 48 kHz, our phone takes PCMU at 8 kHz and measures its
/// jitter on that clock. Opus's 960 a frame let through would read as
/// about 100 ms of jitter; on PCMU's 160 it is a few.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transcoded_stream_is_timed_on_the_receivers_clock() {
    let Some(baresip) = Baresip::find() else {
        return;
    };
    let Some(stack) = Stack::start().await else {
        return;
    };
    let alice = baresip
        .phone(codecs(
            stack.setup(&stack.alice, ALICE_HZ),
            &["opus/48000/2"],
        ))
        .await
        .expect("alice's phone");
    let bob = fcp_testkit::Phone::new(&stack.bob.username, &stack.bob.password, REALM, stack.sip)
        .await
        .unwrap();
    assert_eq!(bob.register().await.unwrap(), 200);

    if let Err(e) = alice
        .dial(&format!("sip:{}@{REALM}", stack.bob.extension))
        .await
    {
        stack.fail(&format!("dial: {e}"), &[&alice]).await;
    }
    let Some(incoming) = bob.incoming(Duration::from_secs(10)).await else {
        stack.fail("Bob's phone never rang", &[&alice]).await;
    };
    let call = incoming.answer().await.unwrap();
    if let Err(e) = alice
        .event(&["CALL_ESTABLISHED"], Duration::from_secs(10))
        .await
    {
        stack.fail(&format!("alice: {e}"), &[&alice]).await;
    }
    call.media()
        .play_tone(BOB_HZ, TALK.as_millis() as u64 + 1000);
    if !call.media().heard(ALICE_HZ as u32, TALK).await {
        stack
            .fail("Bob does not hear Alice's Opus", &[&alice])
            .await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let stats = call.media().stream_stats();
    eprintln!("Bob's PCMU from Alice's Opus: {stats:?}");
    if stats.jitter_ms > 20.0 {
        stack
            .fail(
                &format!(
                    "jitter {:.1} ms: the timestamps are not on PCMU's 8 kHz clock",
                    stats.jitter_ms
                ),
                &[&alice],
            )
            .await;
    }
    let window = TALK.as_millis() as usize / 2;
    if !alice.heard_tone(BOB_HZ as u32, window) {
        stack
            .fail("Alice does not hear Bob's PCMU", &[&alice])
            .await;
    }
    alice.hangup().await.unwrap();
    let _ = alice.event(&["CALL_CLOSED"], Duration::from_secs(10)).await;
    stack.no_calls_up(&[&alice]).await;
}

/// Video through the anchored relay (`docs/SOFTPHONE_VIDEO.md` F1a,
/// `docs/DEEP_TESTING_2.md` D2): two baresip phones on VP8, every call
/// anchored, each receiving the other's camera.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn video_crosses_the_anchored_relay_between_phones_not_ours() {
    let with_video = |s: PhoneSetup| PhoneSetup {
        video: true,
        ..codecs(s, &["PCMU"])
    };
    let Some((stack, alice, bob)) = phones(with_video, with_video).await else {
        return;
    };
    stack.call(&alice, &bob).await;
    // baresip logs the first decoded picture's size, from the stream it
    // took up: the node's relay, never the other phone.
    for phone in [&alice, &bob] {
        let log = phone.log();
        if !log.contains("video: receiving with resolution 320 x 240") {
            stack
                .fail(&format!("{} decoded no video", phone.user), &[&alice, &bob])
                .await;
        }
    }
    stack.hang_up(&alice, &bob).await;
}
