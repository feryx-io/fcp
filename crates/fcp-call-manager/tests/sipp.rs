//! The call manager against SIPp, a SIP implementation that is not ours
//! (`docs/DEEP_TESTING.md` D2): registration, calls answered, refused and
//! cancelled, re-INVITE, and messages no well-behaved phone sends. Both
//! ends of a call are SIPp, so nothing of siphon-rs is on the client
//! side. Skipped without `FCP_TEST_DATABASE_URL`, or without SIPp unless
//! `FCP_SIPP_TESTS=required`.

use fcp_testkit::seed::SeededUser;
use fcp_testkit::sipp::{Sipp, SippOutcome};
use fcp_testkit::smoke::{http_get, loopback};
use fcp_testkit::{free_port, Seed, Service, TestDatabase};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-call-manager");
const REALM: &str = "e2e.local";

/// A call manager on a fresh database.
struct Stack {
    service: tokio::sync::Mutex<Option<Service>>,
    _db: TestDatabase,
    alice: SeededUser,
    bob: SeededUser,
    carol: SeededUser,
    sip: SocketAddr,
    http: u16,
    _dir: tempfile::TempDir,
}

impl Stack {
    async fn start() -> Option<Self> {
        Self::start_with("").await
    }

    /// A stack whose configuration ends with `extra` (whole sections).
    async fn start_with(extra: &str) -> Option<Self> {
        Self::start_configured("", extra).await
    }

    /// [`Stack::start_with`], with `sip_extra` (keys) added to `[sip]`.
    ///
    /// SIPp signs its digests for `sip:<host>:<port>`, not the
    /// Request-URI, unless given one `-auth_uri` for the whole run — and
    /// the attended transfer authenticates INVITEs to two callees — so
    /// these stacks accept the mismatch; [`Stack::start_strict`] does not.
    async fn start_configured(sip_extra: &str, extra: &str) -> Option<Self> {
        Self::start_full("digest_uri_check = false", sip_extra, extra).await
    }

    /// A stack that refuses a digest signed for another Request-URI, as a
    /// node does by default (#307).
    async fn start_strict() -> Option<Self> {
        Self::start_full("", "", "").await
    }

    async fn start_full(registrar_extra: &str, sip_extra: &str, extra: &str) -> Option<Self> {
        let db = TestDatabase::create().await?;
        let seed = Seed::new(db.url(), REALM).await;
        let sip_port = free_port();
        let http = free_port();
        let rtp_start = fcp_testkit::media::allocate_rtp_range(40);
        let dir = tempfile::tempdir().expect("tempdir");
        let config = format!(
            r#"
[service]
node_id = "sipp-call-manager"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"
{sip_extra}

[registrar]
auth_enabled = true
auth_invites = true
realm = "{REALM}"
{registrar_extra}

[storage]
database_url = "{db}"

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"

[calls]

[b2bua.forking]
timeout = 3

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[logging]
level = "{log}"
format = "compact"
{extra}
"#,
            db = db.url(),
            rtp_end = rtp_start + 40,
            dir = dir.path().display(),
            // `FCP_SIPP_LOG=debug` for a failure the info log does not explain.
            log = std::env::var("FCP_SIPP_LOG").unwrap_or_else(|_| "info".into()),
        );
        let service =
            Service::start("call-manager", BIN, &config, &loopback(http, "/health")).await;
        let alice = seed.user("alice", "alice-pw", "1001").await;
        let bob = seed.user("bob", "bob-pw", "1002").await;
        let carol = seed.user("carol", "carol-pw", "1003").await;
        Some(Self {
            service: tokio::sync::Mutex::new(Some(service)),
            _db: db,
            alice,
            bob,
            carol,
            sip: SocketAddr::from(([127, 0, 0, 1], sip_port)),
            http,
            _dir: dir,
        })
    }
}

impl Stack {
    /// Panic, with SIPp's errors and messages and the node's log, unless
    /// every call of the run passed.
    async fn passed(&self, out: &SippOutcome, what: &str) {
        if out.code == Some(0) {
            return;
        }
        let logs = match self.service.lock().await.take() {
            Some(service) => service.kill().await,
            None => String::new(),
        };
        eprintln!("--- call manager ---\n{logs}");
        out.assert_passed(what);
    }

    /// [`Stack::passed`] for both ends of a call: either failing shows
    /// both.
    async fn both_passed(&self, uac: &SippOutcome, uas: &SippOutcome, what: &str) {
        if uac.code != Some(0) || uas.code != Some(0) {
            eprintln!(
                "--- callee ({:?}) errors ---\n{}\n--- callee messages ---\n{}",
                uas.code, uas.errors, uas.messages
            );
        }
        self.passed(uac, &format!("{what}: caller")).await;
        self.passed(uas, &format!("{what}: callee")).await;
    }

    async fn get(&self, path: &str) -> serde_json::Value {
        let (code, body) = http_get(&loopback(self.http, path))
            .await
            .unwrap_or_else(|e| panic!("GET {path}: {e}"));
        assert_eq!(code, 200, "GET {path}: {body}");
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("GET {path}: {e}: {body}"))
    }

    /// The node's bindings for `user`.
    async fn registrations(&self, user: &str) -> Vec<serde_json::Value> {
        let regs = self.get("/registrations").await;
        regs["registrations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["aor"].as_str().is_some_and(|a| {
                    a.starts_with(&format!("{user}@")) || a.contains(&format!(":{user}@"))
                })
            })
            .cloned()
            .collect()
    }
}

fn scenario(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/sipp")
        .join(format!("{name}.xml"))
}

/// SIPp and a stack, or `None` (skip).
async fn setup() -> Option<(Sipp, Stack)> {
    let sipp = Sipp::find()?;
    let stack = Stack::start().await?;
    Some((sipp, stack))
}

#[tokio::test]
async fn sipp_registers_with_digest() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("register"),
            stack.sip,
            &[
                ("user", "alice"),
                ("domain", REALM),
                ("contact", "127.0.0.1:5999"),
                ("expires", "300"),
            ],
            &["-au", "alice", "-ap", "alice-pw"],
        )
        .await;
    stack.passed(&out, "register").await;
    let bindings = stack.registrations("alice").await;
    assert_eq!(bindings.len(), 1, "{bindings:?}");
}

/// SIPp's own form, `sip:127.0.0.1:<port>` for `REGISTER sip:<realm>`, is
/// a digest for another Request-URI: a node refuses it with `400` and
/// takes it once `-auth_uri` names the Request-URI (#307).
#[tokio::test]
async fn a_digest_for_another_request_uri_is_refused() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_strict().await else {
        return;
    };
    let vars = [
        ("user", "alice"),
        ("domain", REALM),
        ("contact", "127.0.0.1:5999"),
        ("expires", "300"),
    ];
    let out = sipp
        .run(
            &scenario("register"),
            stack.sip,
            &vars,
            &["-au", "alice", "-ap", "alice-pw"],
        )
        .await;
    assert_ne!(out.code, Some(0), "SIPp's own uri was taken");
    assert!(
        out.messages
            .contains("SIP/2.0 400 Bad Request - digest uri"),
        "{}",
        out.messages
    );
    assert!(stack.registrations("alice").await.is_empty());

    let out = sipp
        .run(
            &scenario("register"),
            stack.sip,
            &vars,
            &["-au", "alice", "-ap", "alice-pw", "-auth_uri", REALM],
        )
        .await;
    stack
        .passed(&out, "register signed for the Request-URI")
        .await;
    assert_eq!(stack.registrations("alice").await.len(), 1);
}

#[tokio::test]
async fn sipp_is_refused_on_a_forged_nonce_and_a_wrong_password() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("register_refused"),
            stack.sip,
            &[
                ("user", "alice"),
                ("domain", REALM),
                ("contact", "127.0.0.1:5999"),
            ],
            &["-au", "alice", "-ap", "not-alices-password"],
        )
        .await;
    stack.passed(&out, "refused").await;
    // Nothing was bound.
    let bindings = stack.registrations("alice").await;
    assert!(bindings.is_empty(), "alice bound: {bindings:?}");
}

impl Stack {
    /// `user` registered by SIPp with its Contact at `contact`.
    async fn register(&self, sipp: &Sipp, user: &str, password: &str, contact: SocketAddr) {
        self.register_from(sipp, Ipv4Addr::LOCALHOST, user, password, contact)
            .await;
    }

    /// [`Stack::register`] sent from `ip`.
    async fn register_from(
        &self,
        sipp: &Sipp,
        ip: Ipv4Addr,
        user: &str,
        password: &str,
        contact: SocketAddr,
    ) {
        let contact = contact.to_string();
        let out = sipp
            .start_at(
                ip,
                &scenario("register"),
                Some(self.sip),
                &[
                    ("user", user),
                    ("domain", REALM),
                    ("contact", &contact),
                    ("expires", "300"),
                ],
                &["-au", user, "-ap", password],
            )
            .wait(Duration::from_secs(40))
            .await;
        self.passed(&out, &format!("register {user}")).await;
    }

    /// The node's live calls, once there are none (or panic after 5 s).
    async fn no_calls_up(&self, what: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let live = self.get("/calls").await;
            if live["calls"].as_array().expect("calls").is_empty() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{what}: calls still up: {live}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A call from SIPp's `caller` scenario as alice to bob's extension,
    /// bob being SIPp's `callee` scenario. Returns both outcomes.
    async fn call(&self, sipp: &Sipp, caller: &str, callee: &str) -> (SippOutcome, SippOutcome) {
        self.call_within(sipp, caller, callee, Duration::from_secs(30))
            .await
    }

    /// [`Stack::call`] for a scenario that runs up to `within`.
    async fn call_within(
        &self,
        sipp: &Sipp,
        caller: &str,
        callee: &str,
        within: Duration,
    ) -> (SippOutcome, SippOutcome) {
        let (alice, bob) = (&self.alice, &self.bob);
        let timeout = format!("{}s", within.as_secs());
        let uas = sipp.start(&scenario(callee), None, &[], &["-timeout", &timeout]);
        self.register(sipp, &bob.username, &bob.password, uas.addr())
            .await;
        let uac = sipp
            .start(
                &scenario(caller),
                Some(self.sip),
                &[
                    ("user", &alice.username),
                    ("domain", REALM),
                    ("callee", &bob.extension),
                ],
                &[
                    "-au",
                    &alice.username,
                    "-ap",
                    &alice.password,
                    "-timeout",
                    &timeout,
                ],
            )
            .wait(within + Duration::from_secs(10))
            .await;
        let uas = uas.wait(Duration::from_secs(10)).await;
        (uac, uas)
    }
}

#[tokio::test]
async fn sipp_calls_sipp_answered_and_hung_up() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack.call(&sipp, "uac_answered", "uas_answer").await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("answered").await;
}

/// A callee's 180 and 200 sent back to back reach the caller in that
/// order, over forty calls at eight a second (two INVITEs each, under the
/// node's twenty a second per source). Each inbound packet used to
/// be handled on a task of its own, and the 200 was sometimes taken first
/// and the 180 dropped (#313).
#[tokio::test]
async fn a_callees_ringing_and_answer_reach_the_caller_in_order() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (alice, bob) = (&stack.alice, &stack.bob);
    let calls = "40";
    let uas = sipp.start(
        &scenario("uas_answer"),
        None,
        &[],
        &["-m", calls, "-timeout", "60s"],
    );
    stack
        .register(&sipp, &bob.username, &bob.password, uas.addr())
        .await;
    let uac = sipp
        .start(
            &scenario("uac_rung_then_answered"),
            Some(stack.sip),
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
            ],
            &[
                "-au",
                &alice.username,
                "-ap",
                &alice.password,
                "-m",
                calls,
                "-r",
                "8",
                "-timeout",
                "60s",
            ],
        )
        .wait(Duration::from_secs(70))
        .await;
    let uas = uas.wait(Duration::from_secs(10)).await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("rung and answered").await;
}

#[tokio::test]
async fn sipp_calls_sipp_refused_busy() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack.call(&sipp, "uac_busy", "uas_busy").await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("busy").await;
}

/// A caller behind a proxy — a carrier's edge, two Vias — is told its
/// call rings and is refused: the challenge, the 180 and the 486 carry
/// every Via, and the 180 names this node, not the callee (D8: Twilio's
/// callers heard no ringback and no refusal).
#[tokio::test]
async fn a_caller_behind_a_proxy_hears_it_ring_and_be_refused() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack
        .call(&sipp, "uac_proxied_busy", "uas_ring_then_busy")
        .await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("refused").await;
}

#[tokio::test]
async fn sipp_cancels_a_ringing_call() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack.call(&sipp, "uac_cancel", "uas_ring").await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("cancelled").await;
}

/// CANCEL crossing the callee's 200 at the node: the caller cancels on
/// the callee's 180 while the callee answers at once (five times, it is a
/// race) or after 50 ms unless cancelled first. Whichever way it goes, an
/// answered callee is ACKed and then hung up, the node never cancels after
/// it has the 200, and nothing is left up. SIPp has a window of its own
/// between sending the 180 and the 200: a CANCEL that lands in it finds a
/// callee that has not answered, which is not the node's fault.
#[tokio::test]
async fn a_cancel_racing_the_answer_leaves_nothing_up() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    // tests/sipp/scenarios.py's RACE_DELAYS.
    for (round, delay) in [0, 0, 0, 0, 0, 50].into_iter().enumerate() {
        let what = format!("round {round}, answer after {delay} ms");
        let (uac, uas) = stack
            .call(
                &sipp,
                "uac_cancel_race",
                &format!("uas_answer_after_{delay}"),
            )
            .await;
        stack.passed(&uac, &format!("caller, {what}")).await;
        if uas.sent_response(200, "INVITE") {
            stack.passed(&uas, &format!("callee, {what}")).await;
        }
        stack.no_calls_up(&what).await;
        let outcome = if uac.received_request("BYE") || uac.messages.contains("BYE sip:") {
            "answered, the caller hung up"
        } else if uas.sent_response(200, "INVITE") {
            "cancelled as the callee answered; the node hung up the callee"
        } else {
            "cancelled while ringing"
        };
        eprintln!("{what}: {outcome}");
    }
}

/// A caller who hangs up as soon as the node has the INVITE — before it is
/// authenticated and routed — is cancelled, and nobody is rung. The node
/// sends 100 first, so a CANCEL can arrive before the call exists; it used
/// to be answered 200 and forgotten, and the call put through.
#[tokio::test]
async fn a_cancel_before_the_call_is_set_up_rings_no_one() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    for round in 0..3 {
        let uas = sipp.start(&scenario("uas_answer"), None, &[], &[]);
        stack
            .register(&sipp, &stack.bob.username, &stack.bob.password, uas.addr())
            .await;
        let uac = sipp
            .run(
                &scenario("uac_cancel_early"),
                stack.sip,
                &[
                    ("user", &stack.alice.username),
                    ("domain", REALM),
                    ("callee", &stack.bob.extension),
                ],
                &["-au", &stack.alice.username, "-ap", &stack.alice.password],
            )
            .await;
        stack.passed(&uac, &format!("caller, round {round}")).await;
        let uas = uas.wait(Duration::from_secs(2)).await;
        assert!(
            !uas.received_request("INVITE"),
            "round {round}: the callee was rung for a cancelled call\n{}",
            uas.messages
        );
        stack.no_calls_up(&format!("round {round}")).await;
    }
}

/// A phone offering G.722 first (a Poly VVX) dials `*98`, which the node
/// answers itself: the answer must lead with the codec the node then sends
/// in. It led with the node's configured order (PCMU) while the media
/// session sent G.722, and every prompt was static (`docs/DEEP_TESTING.md`
/// D8).
#[tokio::test]
async fn a_wideband_phone_is_answered_in_the_codec_the_node_sends() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let uac = sipp
        .run(
            &scenario("uac_wideband_answered_by_the_node"),
            stack.sip,
            &[
                ("user", &stack.alice.username),
                ("domain", REALM),
                ("callee", "*98"),
            ],
            &["-au", &stack.alice.username, "-ap", &stack.alice.password],
        )
        .await;
    stack.passed(&uac, "a wideband caller to *98").await;
}

#[tokio::test]
async fn sipp_reinvites_an_answered_call() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack.call(&sipp, "uac_reinvite", "uas_reinvite").await;
    stack.passed(&uac, "caller").await;
    stack.passed(&uas, "callee").await;
    stack.no_calls_up("re-INVITE").await;
}

/// Requests for dialogs that do not exist, from a client that is not ours:
/// each is refused as RFC 3261 says, none is taken as a call.
#[tokio::test]
async fn requests_for_no_dialog_are_refused() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("strays"),
            stack.sip,
            &[
                ("user", &stack.alice.username),
                ("domain", REALM),
                ("callee", &stack.bob.extension),
            ],
            &[],
        )
        .await;
    stack.passed(&out, "strays").await;
    stack.no_calls_up("strays").await;
}

/// Messages no parser should accept — no SIP at all, a bad Request-URI, a
/// header without a colon, a Content-Length that lies either way, seventy
/// Vias, a 30 KB header, a stray response, a CSeq that is not a number:
/// the node takes none of them for a call and goes on answering.
#[tokio::test]
async fn messages_no_parser_should_accept_are_survived() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("junk"),
            stack.sip,
            &[
                ("user", &stack.alice.username),
                ("domain", REALM),
                ("callee", &stack.bob.extension),
            ],
            &[],
        )
        .await;
    stack.passed(&out, "junk").await;
    // Nine broken messages and the OPTIONS, all sent.
    let sent = out.messages.matches("message sent").count();
    assert!(sent >= 10, "SIPp sent {sent} messages:\n{}", out.messages);
    stack.no_calls_up("junk").await;
    let (code, body) = http_get(&loopback(stack.http, "/health")).await.unwrap();
    assert_eq!(code, 200, "{body}");
}

/// UPDATE in an answered call (RFC 3311) is relayed to the callee and its
/// answer back.
#[tokio::test]
async fn sipp_updates_an_answered_call() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack.call(&sipp, "uac_update", "uas_until_bye").await;
    stack.both_passed(&uac, &uas, "call").await;
    assert!(uas.received_request("UPDATE"), "{}", uas.messages);
    stack.no_calls_up("UPDATE").await;
}

/// A callee that rings reliably (RFC 3262), to a caller that supports
/// 100rel and to one that does not: the node offers 100rel, PRACKs the
/// callee itself, and relays the ringing as an ordinary 180.
#[tokio::test]
async fn the_node_pracks_a_callee_that_rings_reliably() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    for caller in ["uac_prack", "uac_answered"] {
        let (uac, uas) = stack.call(&sipp, caller, "uas_prack").await;
        stack.both_passed(&uac, &uas, caller).await;
        // The node's BYE comes after its PRACK in the dialog: reusing the
        // PRACK's CSeq, it was refused 500 by a Poly VVX, which kept the
        // call (`docs/DEEP_TESTING.md` D8).
        let cseq = |method: &str| -> u32 {
            uas.messages
                .split("-----------------------------------------------")
                .filter(|block| block.contains("message received"))
                .flat_map(str::lines)
                .find_map(|l| {
                    let rest = l.strip_prefix("CSeq:")?.trim();
                    let (n, m) = rest.split_once(' ')?;
                    (m == method).then(|| n.parse().ok()).flatten()
                })
                .unwrap_or_else(|| panic!("no {method} received:\n{}", uas.messages))
        };
        let (prack, bye) = (cseq("PRACK"), cseq("BYE"));
        assert!(
            bye > prack,
            "{caller}: the node's BYE took CSeq {bye} after its PRACK's {prack}"
        );
        // Its PRACK names the node in its Via: a `placeholder` host sent
        // the VVX's 200 nowhere, and the PRACK ran to Timer F (D8).
        let prack_block = uas
            .messages
            .split("-----------------------------------------------")
            .find(|block| {
                block.contains("message received")
                    && block.contains("CSeq: ")
                    && block.contains(" PRACK")
            })
            .unwrap_or_else(|| panic!("no PRACK received:\n{}", uas.messages));
        assert!(
            !prack_block.contains("placeholder"),
            "{caller}: the node's PRACK has no address in its Via:\n{prack_block}"
        );
        stack.no_calls_up(caller).await;
    }
}

/// A caller that requires 100rel (RFC 3262 §3, #310) gets every
/// provisional but the 100 reliably: an RSeq and `Require: 100rel`, sent
/// again until its PRACK, which is answered 200. Early media's answer is
/// held until the 183 is PRACKed (the scenario fails on a 200 before it).
#[tokio::test]
async fn a_caller_requiring_100rel_gets_reliable_provisionals() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (uac, uas) = stack
        .call(&sipp, "uac_requires_100rel", "uas_ring_then_answer")
        .await;
    stack.both_passed(&uac, &uas, "ringing").await;
    // The caller waits 1.2 s to PRACK: the 180 is sent again at 0.5 s.
    let ringing = answered(&uac, 180);
    assert!(
        ringing >= 2,
        "the reliable 180 was not sent again ({ringing}):\n{}",
        uac.messages
    );
    stack.no_calls_up("ringing").await;

    let (uac, uas) = stack
        .call(
            &sipp,
            "uac_requires_100rel_early_media",
            "uas_early_media_then_answer",
        )
        .await;
    stack.both_passed(&uac, &uas, "early media").await;
    stack.no_calls_up("early media").await;
}

/// A blind transfer by the caller (REFER, RFC 3515), carried out by the
/// node: it dials carol back through itself, moves bob onto her, NOTIFYs
/// alice and hangs her up. Carol hangs up later and bob is hung up too.
#[tokio::test]
async fn sipp_transfers_a_call_blind() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (alice, bob, carol) = (&stack.alice, &stack.bob, &stack.carol);
    let target = sipp.start(&scenario("uas_answer_then_bye"), None, &[], &[]);
    stack
        .register(&sipp, &carol.username, &carol.password, target.addr())
        .await;
    let uas = sipp.start(&scenario("uas_until_bye"), None, &[], &[]);
    stack
        .register(&sipp, &bob.username, &bob.password, uas.addr())
        .await;
    let uac = sipp
        .run(
            &scenario("uac_refer"),
            stack.sip,
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
                ("target", &carol.extension),
            ],
            &["-au", &alice.username, "-ap", &alice.password],
        )
        .await;
    stack.passed(&uac, "referrer").await;
    let target = target.wait(Duration::from_secs(10)).await;
    stack.passed(&target, "target").await;
    let uas = uas.wait(Duration::from_secs(10)).await;
    stack.passed(&uas, "transferred").await;
    assert!(uac.received_request("NOTIFY"), "{}", uac.messages);
    stack.no_calls_up("transfer").await;
}

/// An attended transfer (REFER with Replaces, RFC 3891), carried out by
/// the node: alice calls bob, then carol, and REFERs bob to carol naming
/// her call to carol. The node dials carol back through itself with the
/// Replaces, which takes alice's leg of the second call; alice is hung up
/// on both calls and bob and carol are left talking, until carol hangs up.
#[tokio::test]
async fn sipp_transfers_a_call_attended() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (alice, bob, carol) = (&stack.alice, &stack.bob, &stack.carol);
    let transferred = sipp.start(&scenario("uas_until_bye"), None, &[], &[]);
    stack
        .register(&sipp, &bob.username, &bob.password, transferred.addr())
        .await;
    let target = sipp.start(&scenario("uas_hangs_up_after_3000"), None, &[], &[]);
    stack
        .register(&sipp, &carol.username, &carol.password, target.addr())
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let calls = dir.path().join("calls.csv");
    std::fs::write(
        &calls,
        format!(
            "SEQUENTIAL\n{bob};{carol};\n{carol};{carol};\n",
            bob = bob.extension,
            carol = carol.extension
        ),
    )
    .expect("injection file");
    let calls = calls.display().to_string();
    let uac = sipp
        .run(
            &scenario("uac_attended"),
            stack.sip,
            &[("user", &alice.username), ("domain", REALM)],
            &[
                "-au",
                &alice.username,
                "-ap",
                &alice.password,
                "-inf",
                &calls,
                "-m",
                "2",
                "-cid_str",
                "%u-%p-attended",
            ],
        )
        .await;
    stack.passed(&uac, "referrer").await;
    assert!(uac.received_request("NOTIFY"), "{}", uac.messages);
    // Alice is on no call; bob and carol are joined, through the node's
    // own leg to carol (a call of its own).
    let live = stack.get("/calls").await;
    let calls = live["calls"].as_array().expect("calls");
    assert!(!calls.is_empty(), "after the transfer: {live}");
    for call in calls {
        assert_eq!(call["state"], "Established", "{live}");
        for party in ["caller", "callee"] {
            let party = call[party].as_str().unwrap_or_default();
            assert!(!party.contains(&alice.username), "alice still up: {live}");
        }
    }
    let target = target.wait(Duration::from_secs(15)).await;
    stack.passed(&target, "target").await;
    let transferred = transferred.wait(Duration::from_secs(15)).await;
    stack.passed(&transferred, "transferred").await;
    stack.no_calls_up("attended transfer").await;
}

/// The node's `/metrics`, as text.
async fn metrics(stack: &Stack) -> String {
    let (code, body) = http_get(&loopback(stack.http, "/metrics"))
        .await
        .expect("GET /metrics");
    assert_eq!(code, 200, "{body}");
    body
}

/// How many of a flood's requests were answered `code`.
fn answered(out: &SippOutcome, code: u16) -> usize {
    received(out, code).count()
}

/// How many of SIPp's requests were answered `code`, each counted once:
/// over UDP a request sent again (or a response the node resends to it)
/// arrives twice, and a flood's count is of requests, not of datagrams.
fn requests_answered(out: &SippOutcome, code: u16) -> usize {
    received(out, code)
        .filter_map(|m| {
            m.lines().find_map(|l| {
                let (name, value) = l.split_once(':')?;
                let name = name.trim();
                (name.eq_ignore_ascii_case("call-id") || name.eq_ignore_ascii_case("i"))
                    .then(|| value.trim().to_string())
            })
        })
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// A REGISTER whose 401 SIPp received twice, the second time because
/// it sent the REGISTER again, was one request challenged: a trusted
/// flood of 400 once counted 401 challenges this way.
#[test]
fn a_response_received_twice_answered_one_request() {
    let block = |call_id: &str, compact: bool| {
        let header = if compact { "i" } else { "Call-ID" };
        format!(
            "-----------------------------------------------\n\
             2026-12-27 UDP message received [500] bytes :\n\n\
             SIP/2.0 401 Unauthorized\n\
             {header}: {call_id}\n\
             CSeq: 1 REGISTER\n\n"
        )
    };
    let out = SippOutcome {
        code: Some(0),
        messages: [
            block("1-1@127.0.0.2", false),
            block("1-1@127.0.0.2", false),
            block("2-1@127.0.0.2", true),
        ]
        .concat(),
        errors: String::new(),
    };
    assert_eq!(answered(&out, 401), 3, "every datagram");
    assert_eq!(requests_answered(&out, 401), 2, "every request once");
    assert_eq!(requests_answered(&out, 503), 0);
}

/// The responses `code` SIPp received, each as its message log block.
fn received(out: &SippOutcome, code: u16) -> impl Iterator<Item = &str> {
    let status = format!("SIP/2.0 {code} ");
    out.messages
        .split("-----------------------------------------------")
        .filter(move |m| m.contains("message received") && m.contains(&status))
}

/// A REGISTER flood from one address, then an INVITE flood from it, each
/// at 200 a second with no credentials: admission refuses what is over
/// the source's limit (`[admission] max_register_cps_per_source`,
/// `[security] max_invite_cps_per_source`) before any credential work,
/// while phones at other addresses register and call as if nothing were
/// happening. Nothing the floods sent rings anyone or stays up.
///
/// siphon-rs's own per-source limit (`[sip] max_messages_per_source`) is
/// off: the INVITE flood and its ACKs are 400 messages a second, and at
/// the default 200 it dropped some 155 INVITEs unanswered. The count of
/// refusals passed only while each refusal was resent (#315).
/// Blocking sources (`max_auth_failures_per_source = 0`) is off: a flood
/// that never answers its challenges would be blocked after 30 (v0.25.701)
/// and dropped silently, and what is counted here is admission's refusals.
#[tokio::test]
async fn a_flood_from_one_source_costs_that_source() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured(
        "max_messages_per_source = 0\nmax_auth_failures_per_source = 0",
        "\n[admission]\nmax_register_cps_per_source = 10\n\n[security]\nmax_invite_cps_per_source = 20\n",
    )
    .await
    else {
        return;
    };
    let (alice, bob, carol) = (&stack.alice, &stack.bob, &stack.carol);
    let flooder = Ipv4Addr::LOCALHOST;
    let (caller_ip, callee_ip) = (Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::new(127, 0, 0, 3));

    // REGISTERs: bob registers mid-flood from his own address.
    let flood = sipp.start_at(
        flooder,
        &scenario("flood_register"),
        Some(stack.sip),
        &[("user", &alice.username), ("domain", REALM)],
        &["-r", "200", "-m", "400", "-timeout", "20s"],
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let callee = sipp.start_at(callee_ip, &scenario("uas_answer"), None, &[], &[]);
    stack
        .register_from(
            &sipp,
            callee_ip,
            &bob.username,
            &bob.password,
            callee.addr(),
        )
        .await;
    let flood = flood.wait(Duration::from_secs(30)).await;
    let (challenged, refused) = (
        requests_answered(&flood, 401),
        requests_answered(&flood, 503),
    );
    eprintln!("REGISTER flood: {challenged} challenged, {refused} refused");
    assert!(
        refused > 300,
        "400 REGISTERs in 2 s, {refused} refused: {}",
        flood.errors
    );
    assert!(challenged > 0, "the limit refused every REGISTER");
    let text = metrics(&stack).await;
    assert!(
        text.lines()
            .any(|l| l.starts_with("fcp_admission_refused_total") && l.contains("register_rate")),
        "{text}"
    );

    // INVITEs: carol calls bob mid-flood from her own address.
    let flood = sipp.start_at(
        flooder,
        &scenario("flood_invite"),
        Some(stack.sip),
        &[
            ("user", &alice.username),
            ("domain", REALM),
            ("callee", &bob.extension),
        ],
        &["-r", "200", "-m", "400", "-timeout", "20s"],
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let caller = sipp
        .start_at(
            caller_ip,
            &scenario("uac_answered"),
            Some(stack.sip),
            &[
                ("user", &carol.username),
                ("domain", REALM),
                ("callee", &bob.extension),
            ],
            &["-au", &carol.username, "-ap", &carol.password],
        )
        .wait(Duration::from_secs(40))
        .await;
    let callee = callee.wait(Duration::from_secs(10)).await;
    stack.both_passed(&caller, &callee, "carol's call").await;
    let flood = flood.wait(Duration::from_secs(30)).await;
    let (challenged, refused) = (
        requests_answered(&flood, 401),
        requests_answered(&flood, 503),
    );
    eprintln!("INVITE flood: {challenged} challenged, {refused} refused");
    assert!(
        refused > 300,
        "400 INVITEs in 2 s, {refused} refused: {}",
        flood.errors
    );
    assert!(challenged > 0, "the limit refused every INVITE");
    stack.no_calls_up("flood").await;
}

/// A refusal at the edge holds nothing (#315): an INVITE refused 503 by
/// `[security] max_invite_cps_per_source`, or challenged 401, is answered
/// once and forgotten. A flood from a spoofed source never ACKs, and a
/// stateful answer was resent by Timer G until Timer H, about eleven times;
/// here each call waits 2 s after its refusal and would hear it three
/// times.
/// Blocking sources (`max_auth_failures_per_source = 0`) is off: a flood
/// that never answers its challenges would be blocked after 30 (v0.25.701)
/// and dropped silently, and what is counted here is admission's refusals.
#[tokio::test]
async fn refusals_at_the_edge_are_sent_once() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured(
        "max_auth_failures_per_source = 0",
        "\n[security]\nmax_invite_cps_per_source = 20\n",
    )
    .await
    else {
        return;
    };
    let (alice, bob) = (&stack.alice, &stack.bob);
    let flood = sipp
        .start_at(
            Ipv4Addr::LOCALHOST,
            &scenario("flood_invite_unacked"),
            Some(stack.sip),
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
            ],
            &["-r", "100", "-m", "200", "-timeout", "20s"],
        )
        .wait(Duration::from_secs(30))
        .await;
    let (challenged, refused) = (
        requests_answered(&flood, 401),
        requests_answered(&flood, 503),
    );
    eprintln!("unACKed INVITE flood: {challenged} challenged, {refused} refused");
    assert!(
        refused > 100,
        "200 INVITEs in 2 s, {refused} refused: {}",
        flood.errors
    );
    assert!(challenged > 0, "the limit refused every INVITE");
    assert!(
        challenged + refused <= 200,
        "200 INVITEs answered {challenged} + {refused} times: refusals were resent"
    );
    stack.no_calls_up("flood").await;
}

/// OPTIONS at 400 a second, 1,200 of them, from `from`: how many were
/// answered.
async fn options_at_400(sipp: &Sipp, stack: &Stack, from: Ipv4Addr) -> usize {
    let out = sipp
        .start_at(
            from,
            &scenario("flood_options"),
            Some(stack.sip),
            &[("user", "probe"), ("domain", REALM)],
            &["-r", "400", "-m", "1200", "-timeout", "20s"],
        )
        .wait(Duration::from_secs(30))
        .await;
    requests_answered(&out, 200)
}

/// siphon-rs drops, unread, what one address sends over `[sip]
/// max_messages_per_source` (200 a second by default). A peer that carries
/// many parties' traffic passes that with ordinary load, so the sources a
/// node trusts are exempt: here one in `[sip] trusted_sources`. It gets all
/// 1,200 OPTIONS at 400 a second answered, where it got about half; an
/// address not listed still loses what is over the limit.
#[tokio::test]
async fn trusted_sources_are_not_limited_per_source() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured("trusted_sources = [\"127.0.0.2/32\"]", "").await
    else {
        return;
    };
    let trusted = options_at_400(&sipp, &stack, Ipv4Addr::new(127, 0, 0, 2)).await;
    let other = options_at_400(&sipp, &stack, Ipv4Addr::new(127, 0, 0, 3)).await;
    eprintln!("OPTIONS at 400/s: trusted {trusted} of 1200 answered, other {other}");
    assert!(
        trusted >= 1190,
        "a trusted source was limited: {trusted} of 1200"
    );
    assert!(other < 1000, "the limit no longer applies: {other} of 1200");
}

/// A node that writes no `[admission]` still bounds a REGISTER flood from
/// one address, at 50 a second (#314), and an address it trusts — an SBC,
/// a site's link — is exempt, since it carries many devices. 400
/// REGISTERs at 200 a second: most of the untrusted flood is refused 503,
/// and every one of the trusted is challenged.
///
/// siphon-rs's own per-source limit is off, so what is counted is
/// admission's.
/// Blocking sources (`max_auth_failures_per_source = 0`) is off: a flood
/// that never answers its challenges would be blocked after 30 (v0.25.701)
/// and dropped silently, and what is counted here is admission's refusals.
#[tokio::test]
async fn registers_per_source_are_limited_by_default() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured(
        "max_messages_per_source = 0\nmax_auth_failures_per_source = 0\ntrusted_sources = [\"127.0.0.2/32\"]",
        "",
    )
    .await
    else {
        return;
    };
    let alice = &stack.alice;
    let mut answers = Vec::new();
    for source in [Ipv4Addr::new(127, 0, 0, 3), Ipv4Addr::new(127, 0, 0, 2)] {
        let flood = sipp
            .start_at(
                source,
                &scenario("flood_register"),
                Some(stack.sip),
                &[("user", &alice.username), ("domain", REALM)],
                &["-r", "200", "-m", "400", "-timeout", "20s"],
            )
            .wait(Duration::from_secs(30))
            .await;
        answers.push((
            requests_answered(&flood, 401),
            requests_answered(&flood, 503),
        ));
        // The next second's bucket is the next source's.
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let [(challenged, refused), (trusted_challenged, trusted_refused)] = answers[..] else {
        unreachable!()
    };
    eprintln!(
        "REGISTER floods: untrusted {challenged} challenged, {refused} refused; \
         trusted {trusted_challenged} challenged, {trusted_refused} refused"
    );
    assert!(
        // Two seconds of flood touch three or four one-second windows.
        refused >= 200 && challenged <= 200,
        "50 a second by default: {challenged} challenged, {refused} refused"
    );
    assert_eq!(
        (trusted_challenged, trusted_refused),
        (400, 0),
        "a trusted source is exempt"
    );
}

/// `[sip] max_messages_per_source` is the node's to set: at 1,000 a second
/// an address it does not trust gets 400 a second through.
#[tokio::test]
async fn the_per_source_limit_is_configurable() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured("max_messages_per_source = 1000", "").await else {
        return;
    };
    let answered = options_at_400(&sipp, &stack, Ipv4Addr::new(127, 0, 0, 3)).await;
    assert!(
        answered >= 1190,
        "{answered} of 1200 answered under a limit of 1000"
    );
}

const SESSION_TIMERS: &str = r#"
[b2bua.session_timer]
enabled = true
"#;

/// An INVITE asking for less than the node's Min-SE is refused 422 with
/// the Min-SE (RFC 4028 §7.4) and rings no one.
#[tokio::test]
async fn a_session_shorter_than_min_se_is_refused_422() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_with(SESSION_TIMERS).await else {
        return;
    };
    let (uac, uas) = stack
        .call(&sipp, "uac_session_too_short", "uas_answer")
        .await;
    stack.passed(&uac, "caller").await;
    assert!(!uas.received_request("INVITE"), "{}", uas.messages);
    stack.no_calls_up("422").await;
}

/// A 90 s session the node refreshes: the answer keeps the caller's
/// interval and refresher (RFC 4028 §9), and the node refreshes within it.
#[tokio::test]
async fn a_session_the_node_refreshes_is_refreshed() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_with(SESSION_TIMERS).await else {
        return;
    };
    let (uac, uas) = stack
        .call_within(
            &sipp,
            "uac_session_refreshed",
            "uas_until_bye",
            Duration::from_secs(90),
        )
        .await;
    stack.both_passed(&uac, &uas, "call").await;
    stack.no_calls_up("refreshed").await;
}

/// A 90 s session the caller was to refresh and never does: the node ends
/// the call on both legs before the session expires (RFC 4028 §10).
#[tokio::test]
async fn a_session_nobody_refreshes_is_ended() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_with(SESSION_TIMERS).await else {
        return;
    };
    let (uac, uas) = stack
        .call_within(
            &sipp,
            "uac_session_expires",
            "uas_until_bye",
            Duration::from_secs(110),
        )
        .await;
    stack.both_passed(&uac, &uas, "call").await;
    stack.no_calls_up("expired").await;
}

// ---------------------------------------------------------------------------
// docs/DEEP_TESTING_2.md D2: the settings audit's protocol answers, push
// addresses, and sign-in security, from a client that is not ours.

/// An INVITE with no hops left is refused 483 before it is challenged;
/// one with a hop left reaches its callee with none (RFC 3261 §16.6 step 3,
/// `docs/SETTINGS_AUDIT.md` §2.2).
#[tokio::test]
async fn max_forwards_is_counted_across_the_node() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (alice, bob) = (&stack.alice, &stack.bob);
    let out = sipp
        .run(
            &scenario("uac_no_hops"),
            stack.sip,
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
            ],
            &[],
        )
        .await;
    stack.passed(&out, "no hops left").await;

    let uas = sipp.start(&scenario("uas_answer_with_no_hops_left"), None, &[], &[]);
    stack
        .register(&sipp, &bob.username, &bob.password, uas.addr())
        .await;
    let uac = sipp
        .run(
            &scenario("uac_one_hop"),
            stack.sip,
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
            ],
            &["-au", &alice.username, "-ap", &alice.password],
        )
        .await;
    let uas = uas.wait(Duration::from_secs(10)).await;
    stack.both_passed(&uac, &uas, "one hop left").await;
    stack.no_calls_up("one hop left").await;
}

/// An expiry under `[registrar] min_expires` (60) is refused 423 naming
/// the minimum, and the minimum is then taken (RFC 3261 §10.3 step 7).
#[tokio::test]
async fn a_brief_registration_is_told_the_minimum() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("register_brief"),
            stack.sip,
            &[
                ("user", "alice"),
                ("domain", REALM),
                ("contact", "127.0.0.1:5999"),
                ("expires", "30"),
            ],
            &["-au", "alice", "-ap", "alice-pw"],
        )
        .await;
    stack.passed(&out, "brief").await;
    assert!(out.messages.contains("Min-Expires: 60"), "{}", out.messages);
    assert_eq!(stack.registrations("alice").await.len(), 1);
}

/// A push address the node cannot use is refused 555, an incomplete one
/// 400, and neither binds (RFC 8599 §5.2, `docs/PUSH.md` §2.1).
#[tokio::test]
async fn a_push_address_this_node_cannot_use_is_refused() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let out = sipp
        .run(
            &scenario("register_push"),
            stack.sip,
            &[
                ("user", "alice"),
                ("domain", REALM),
                ("contact", "127.0.0.1:5999"),
                ("expires", "300"),
            ],
            &["-au", "alice", "-ap", "alice-pw"],
        )
        .await;
    stack.passed(&out, "push").await;
    assert!(stack.registrations("alice").await.is_empty());
}

/// `Refer-Sub: false` (RFC 4488) on a transfer the node runs: the 202
/// says so and no NOTIFY follows, only the node's BYE.
#[tokio::test]
async fn a_transfer_without_a_subscription_sends_no_notify() {
    let Some((sipp, stack)) = setup().await else {
        return;
    };
    let (alice, bob, carol) = (&stack.alice, &stack.bob, &stack.carol);
    let target = sipp.start(&scenario("uas_answer_then_bye"), None, &[], &[]);
    stack
        .register(&sipp, &carol.username, &carol.password, target.addr())
        .await;
    let uas = sipp.start(&scenario("uas_until_bye"), None, &[], &[]);
    stack
        .register(&sipp, &bob.username, &bob.password, uas.addr())
        .await;
    let uac = sipp
        .run(
            &scenario("uac_refer_unsubscribed"),
            stack.sip,
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
                ("target", &carol.extension),
            ],
            &["-au", &alice.username, "-ap", &alice.password],
        )
        .await;
    stack.passed(&uac, "referrer").await;
    assert!(!uac.received_request("NOTIFY"), "{}", uac.messages);
    let target = target.wait(Duration::from_secs(10)).await;
    stack.passed(&target, "target").await;
    let uas = uas.wait(Duration::from_secs(10)).await;
    stack.passed(&uas, "transferred").await;
    stack.no_calls_up("transfer").await;
}

/// The same REFER to a node that relays transfers (`[b2bua.transfer]
/// execute = false`): the far end is asked with `Refer-Sub: false` too, and
/// its 202 comes back saying so.
#[tokio::test]
async fn a_relayed_transfer_keeps_refer_sub_false() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_with("[b2bua.transfer]\nexecute = false\n").await else {
        return;
    };
    let (alice, bob, carol) = (&stack.alice, &stack.bob, &stack.carol);
    let uas = sipp.start(&scenario("uas_refer_unsubscribed"), None, &[], &[]);
    stack
        .register(&sipp, &bob.username, &bob.password, uas.addr())
        .await;
    let uac = sipp
        .run(
            &scenario("uac_refer_unsubscribed_relayed"),
            stack.sip,
            &[
                ("user", &alice.username),
                ("domain", REALM),
                ("callee", &bob.extension),
                ("target", &carol.extension),
            ],
            &["-au", &alice.username, "-ap", &alice.password],
        )
        .await;
    let uas = uas.wait(Duration::from_secs(10)).await;
    stack.both_passed(&uac, &uas, "relayed REFER").await;
    assert!(!uac.received_request("NOTIFY"), "{}", uac.messages);
    stack.no_calls_up("relayed transfer").await;
}

impl Stack {
    /// The sources this node blocks now, with the seconds left on each.
    async fn blocked(&self) -> Vec<(String, u64)> {
        let status = self.get("/status").await;
        status["auth_block"]["blocked"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                (
                    b["source"].as_str().unwrap_or_default().to_string(),
                    b["secs_left"].as_u64().unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Once `source` is no longer blocked (or panic after `within`).
    async fn unblocked(&self, source: &str, within: Duration) {
        let deadline = tokio::time::Instant::now() + within;
        while self.blocked().await.iter().any(|(s, _)| s == source) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{source} still blocked after {within:?}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The node's log, the node stopped, without its terminal colours.
    async fn log(&self) -> String {
        let log = match self.service.lock().await.take() {
            Some(service) => service.kill().await,
            None => String::new(),
        };
        let mut plain = String::with_capacity(log.len());
        let mut chars = log.chars();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                // An escape sequence: `ESC [ … letter`.
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                plain.push(c);
            }
        }
        plain
    }
}

/// `calls` runs of `name` from `from`, a call at a time, each given 3 s.
async fn from_source(
    sipp: &Sipp,
    stack: &Stack,
    from: Ipv4Addr,
    name: &str,
    calls: u32,
    password: &str,
) -> SippOutcome {
    let calls = calls.to_string();
    sipp.start_at(
        from,
        &scenario(name),
        Some(stack.sip),
        &[
            ("user", "alice"),
            ("domain", REALM),
            ("contact", "127.0.0.1:5999"),
            ("expires", "300"),
        ],
        &[
            "-au",
            "alice",
            "-ap",
            password,
            "-m",
            &calls,
            "-l",
            "1",
            "-timeout",
            "60s",
            "-recv_timeout",
            "3000",
        ],
    )
    .wait(Duration::from_secs(70))
    .await
}

/// A source guessing passwords is blocked at the limit, and blocked twice
/// as long when it comes back (`docs/SIGN_IN_SECURITY.md` §2.1); everyone
/// else carries on.
#[tokio::test]
async fn a_guessing_source_is_blocked_longer_each_time_it_returns() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) =
        Stack::start_configured("max_auth_failures_per_source = 3\nauth_block_secs = 3", "").await
    else {
        return;
    };
    let scanner = Ipv4Addr::new(127, 0, 0, 5);
    from_source(&sipp, &stack, scanner, "register_guess", 3, "guess").await;
    let blocked = stack.blocked().await;
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert_eq!(blocked[0].0, "127.0.0.5");
    assert!(blocked[0].1 <= 3, "a first block lasts 3 s: {blocked:?}");

    // Blocked: a guess is not answered at all.
    let silent = from_source(&sipp, &stack, scanner, "register_guess", 1, "guess").await;
    assert!(
        !silent.messages.contains("SIP/2.0 401"),
        "a blocked source was answered\n{}",
        silent.messages
    );

    // Back after the block: three more guesses, and a block twice as long.
    stack.unblocked("127.0.0.5", Duration::from_secs(6)).await;
    from_source(&sipp, &stack, scanner, "register_guess", 3, "guess").await;
    let blocked = stack.blocked().await;
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert!(blocked[0].1 >= 4, "a second block lasts 6 s: {blocked:?}");

    // Alice, elsewhere, is not blocked.
    stack
        .register(
            &sipp,
            "alice",
            "alice-pw",
            "127.0.0.1:5999".parse().unwrap(),
        )
        .await;

    let log = stack.log().await;
    assert!(
        log.contains("repeat=1") && log.contains("block_secs=6"),
        "the second block is logged as a repeat:\n{log}"
    );
}

/// Challenges a source never answers block it at `max_unanswered` (30)
/// when no one signs in from the address (`docs/SIGN_IN_SECURITY.md`
/// §2.2). Where another account does — a home or an office behind one NAT
/// address — only the failing name is held there, and everyone else at the
/// address carries on (§2.6): D8's home address was denied for a week by a
/// desk phone left on an old password beside an app that signed in.
#[tokio::test]
async fn unanswered_challenges_hold_the_name_at_a_shared_address_and_block_a_lone_one() {
    let Some(sipp) = Sipp::find() else {
        return;
    };
    let Some(stack) = Stack::start_configured(
        "max_auth_failures_per_source = 20\nauth_block_secs = 60",
        "",
    )
    .await
    else {
        return;
    };
    // An address no one signs in from: blocked at 30.
    let lone = Ipv4Addr::new(127, 0, 0, 7);
    from_source(&sipp, &stack, lone, "register_unanswered", 30, "x").await;
    let blocked = stack.blocked().await;
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert_eq!(blocked[0].0, "127.0.0.7");

    // An office: Bob signs in, and a phone there never answers for Alice.
    let office = Ipv4Addr::new(127, 0, 0, 6);
    stack
        .register_from(
            &sipp,
            office,
            "bob",
            "bob-pw",
            "127.0.0.6:5998".parse().unwrap(),
        )
        .await;
    from_source(&sipp, &stack, office, "register_unanswered", 32, "x").await;
    let blocked = stack.blocked().await;
    assert!(
        blocked.iter().all(|(source, _)| source != "127.0.0.6"),
        "the shared address was blocked: {blocked:?}"
    );
    let status = stack.get("/status").await;
    let held = &status["auth_block"]["held_names"];
    assert_eq!(held[0]["source"], "127.0.0.6", "{status}");
    assert_eq!(held[0]["username"], "alice", "{status}");

    // Bob at the office carries on; Alice there is refused, even with her
    // password, until the hold ends; Alice elsewhere is not.
    stack
        .register_from(
            &sipp,
            office,
            "bob",
            "bob-pw",
            "127.0.0.6:5998".parse().unwrap(),
        )
        .await;
    let held = from_source(&sipp, &stack, office, "register", 1, "alice-pw").await;
    assert_ne!(
        held.code,
        Some(0),
        "a held name signed in\n{}",
        held.messages
    );
    stack
        .register(
            &sipp,
            "alice",
            "alice-pw",
            "127.0.0.1:5999".parse().unwrap(),
        )
        .await;

    // Read last: taking the log stops the call manager.
    let log = stack.log().await;
    assert!(
        log.contains("never signed in"),
        "the lone address is blocked for unanswered challenges:\n{log}"
    );
    assert!(
        log.contains("Holding a name at a shared address") && log.contains("username=alice"),
        "Alice is held at the office:\n{log}"
    );
}
