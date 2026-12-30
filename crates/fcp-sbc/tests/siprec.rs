//! The SBC records to SIPREC (`docs/SIPREC.md` S3): a carrier's call
//! through the SBC to the core, its two legs forked at the SBC's relay to
//! a stand-in recording server, each party heard on their own labelled
//! stream — every call under `policy = "All"`, only those a rule matches
//! under `"Selective"`. The SBC runs without a database: its trunks and
//! recording servers from its file. The carrier and the core are the test
//! kit's phones, at addresses of their own.

use fcp_testkit::siprec::StandInSrs;
use fcp_testkit::smoke::{free_port, loopback};
use fcp_testkit::{Phone, Service};
use std::net::SocketAddr;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-sbc");
const SOON: Duration = Duration::from_secs(5);
/// The carrier's address and the core's.
const CARRIER: &str = "127.0.0.2";
const CORE: &str = "127.0.0.3";

fn trunk(name: &str, direction: &str, host: SocketAddr, source: &str) -> String {
    format!(
        r#"
[[core.trunks]]
name = "{name}"
enabled = true
direction = "{direction}"
hosts = ["{host}"]
inbound_sources = ["{source}/32"]
priority = 1
weight = 100
register = false
max_concurrent_calls = 0

[core.trunks.failover]
max_failures = 5
recovery_interval_secs = 30
health_check_enabled = false
health_check_interval_secs = 30
"#
    )
}

/// An SBC between a carrier and `core`, recording by `siprec` (a
/// `[core.siprec]` table and what follows it).
async fn sbc(core: SocketAddr, siprec: &str) -> (Service, SocketAddr) {
    let sip = free_port();
    let http = free_port();
    let rtp = fcp_testkit::media::allocate_rtp_range(40);
    let unused = SocketAddr::from(([127, 0, 0, 2], 9));
    let config = format!(
        r#"[service]
node_id = "siprec-sbc"
drain_wait_secs = 0

[core]
external_domain = "sbc.test"

[core.nat]
rtp_port_start = {rtp}
rtp_port_end = {rtp_end}

[core.rate_limit]
enabled = false
{carrier}{core}
{siprec}"#,
        rtp_end = rtp + 40,
        carrier = trunk("carrier", "downstream", unused, CARRIER),
        core = trunk("core", "upstream", core, CORE),
    );
    let bind = format!("127.0.0.1:{sip}");
    let health = format!("127.0.0.1:{http}");
    let service = Service::start_with(
        "fcp-sbc",
        BIN,
        &config,
        &loopback(http, "/health"),
        &[
            ("FCP_SBC_BIND", bind.as_str()),
            ("FCP_SBC_HEALTH_BIND", health.as_str()),
        ],
    )
    .await;
    (service, SocketAddr::from(([127, 0, 0, 1], sip)))
}

fn servers(srs: &StandInSrs) -> String {
    format!(
        r#"
[[core.siprec.servers]]
name = "srs"
uri = "{}"
enabled = true
priority = 1
"#,
        srs.uri()
    )
}

/// A call from the carrier to `number`, answered by the core.
struct Answered {
    carrier: fcp_testkit::phone::Call,
    core: fcp_testkit::phone::Call,
}

async fn call(
    service: &mut Option<Service>,
    carrier: &Phone,
    core: &Phone,
    number: &str,
) -> Answered {
    let outgoing = carrier.call(number).await.unwrap();
    let Some(incoming) = core.incoming(SOON).await else {
        let logs = service.take().unwrap().kill().await;
        panic!("the core was not sent the call\n{logs}");
    };
    let answered = incoming.answer().await.unwrap();
    outgoing.answered(SOON).await.expect("answered");
    Answered {
        carrier: outgoing,
        core: answered,
    }
}

/// Under `policy = "All"` every call is recorded: both legs on their own
/// labelled streams, the caller's side `1` and the callee's `2`, with
/// metadata naming them; the recording ends with the call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_through_the_sbc_is_recorded_on_its_labelled_streams() {
    let srs = StandInSrs::start().await.unwrap();
    // The core's phone first: its trunk names its address. It sends
    // nothing of its own, so its server is any address.
    let core_phone = Phone::bound_to(&format!("{CORE}:0"), "core", "x", "sbc.test", srs.addr())
        .await
        .unwrap();
    let (service, sip) = sbc(
        core_phone.local_addr,
        &format!("[core.siprec]\npolicy = \"All\"\n{}", servers(&srs)),
    )
    .await;
    let mut service = Some(service);
    let carrier = Phone::bound_to(&format!("{CARRIER}:0"), "carrier", "x", "sbc.test", sip)
        .await
        .unwrap();

    let answered = call(&mut service, &carrier, &core_phone, "+15550001000").await;
    let Some(session) = srs.session(0, SOON).await else {
        let logs = service.take().unwrap().kill().await;
        panic!("the SBC did not record the call\n{logs}");
    };
    {
        let s = session.lock().await;
        assert_eq!(s.metadata.participants.len(), 2, "{}", s.metadata_xml);
        assert!(
            s.metadata_xml.contains("+15550001000"),
            "{}",
            s.metadata_xml
        );
    }
    answered.carrier.media().play_tone(440.0, 3000);
    answered.core.media().play_tone(880.0, 3000);
    let heard = {
        let s = session.lock().await;
        (
            s.stream("1").heard(440, SOON).await,
            s.stream("2").heard(880, SOON).await,
        )
    };
    if heard != (true, true) {
        let logs = service.take().unwrap().kill().await;
        panic!("the server heard {heard:?}\n{logs}");
    }

    assert_eq!(answered.carrier.hangup().await.unwrap(), 200);
    assert!(srs.ended(0, SOON).await, "the recording outlived the call");
}

/// Under `policy = "Selective"` only the calls a rule matches are
/// recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn under_a_selective_policy_only_the_calls_a_rule_matches_are_recorded() {
    let srs = StandInSrs::start().await.unwrap();
    let core_phone = Phone::bound_to(&format!("{CORE}:0"), "core", "x", "sbc.test", srs.addr())
        .await
        .unwrap();
    let siprec = format!(
        "[core.siprec]\npolicy = \"Selective\"\n{}\n[[core.siprec.rules]]\nname = \"sales\"\nenabled = true\ncallee_pattern = \"5550002000\"\n",
        servers(&srs)
    );
    let (service, sip) = sbc(core_phone.local_addr, &siprec).await;
    let mut service = Some(service);
    let carrier = Phone::bound_to(&format!("{CARRIER}:0"), "carrier", "x", "sbc.test", sip)
        .await
        .unwrap();

    // No rule matches: not recorded.
    let first = call(&mut service, &carrier, &core_phone, "+15550001000").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        srs.received_of("INVITE").is_empty(),
        "a call no rule matches was recorded"
    );
    assert_eq!(first.carrier.hangup().await.unwrap(), 200);
    assert!(first.core.ended(SOON).await);

    // The rule's number: recorded.
    let second = call(&mut service, &carrier, &core_phone, "+15550002000").await;
    let Some(session) = srs.session(0, SOON).await else {
        let logs = service.take().unwrap().kill().await;
        panic!("the rule's call was not recorded\n{logs}");
    };
    second.carrier.media().play_tone(440.0, 3000);
    assert!(session.lock().await.stream("1").heard(440, SOON).await);
    assert_eq!(second.carrier.hangup().await.unwrap(), 200);
    assert!(srs.ended(0, SOON).await);
}
