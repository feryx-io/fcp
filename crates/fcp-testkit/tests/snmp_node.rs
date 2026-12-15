//! A node's own traps (`fcp_snmp::NodeTraps`, `docs/SNMP.md` §2.2, N3)
//! against the stand-in manager: started once, checks and dependencies sent
//! on transitions alone, each destination's filter obeyed, a destination
//! that does not answer its informs holding up no other, and stopping
//! waited for.

use fcp_core::snmp::{SnmpDestination, SnmpFilter, SnmpNotify, SnmpVersion};
use fcp_snmp::{engine_id_text, LocalEngine, NodeTraps};
use fcp_testkit::snmp::{StandInManager, Taken};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

fn destination(id: &str, manager: &StandInManager) -> SnmpDestination {
    SnmpDestination {
        id: id.into(),
        name: id.into(),
        host: "127.0.0.1".into(),
        port: manager.addr().port(),
        version: SnmpVersion::V2c,
        community: Some("node".into()),
        user: None,
        notify: SnmpNotify::Trap,
        timeout_ms: 300,
        retries: 1,
        filter: SnmpFilter::default(),
        rate_per_sec: 50,
        burst: 200,
        enabled: true,
    }
}

async fn until(manager: &StandInManager, check: impl Fn(&[Taken]) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if check(&manager.taken()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    check(&manager.taken())
}

fn count(taken: &[Taken], name: &str) -> usize {
    taken.iter().filter(|t| t.is(name)).count()
}

#[tokio::test]
async fn a_node_sends_its_transitions_and_nothing_else() {
    let noc = StandInManager::start(&["node"], Vec::new()).await;
    let quiet = StandInManager::start(&["node"], Vec::new()).await;
    let silent = StandInManager::start(&["node"], Vec::new()).await;
    silent.set_silent(true);

    let mut only_alarms = destination("quiet", &quiet);
    only_alarms.filter.exclude = vec!["fcpNodeStarted".into(), "fcpNodeStopping".into()];
    only_alarms.filter.min_severity = Some("major".into());
    let mut informs = destination("silent", &silent);
    informs.notify = SnmpNotify::Inform;
    let (tx, rx) = watch::channel(Arc::new(vec![
        destination("noc", &noc),
        only_alarms,
        informs,
    ]));
    let engine = Arc::new(LocalEngine::ephemeral(engine_id_text("node-1")));
    let traps = NodeTraps::new(engine, "node-1", "registrar", rx);
    traps.set_origin("registrar", Some("eu"));

    // Started, once, however often it is said.
    traps.started();
    traps.started();
    assert!(until(&noc, |t| count(t, "fcpNodeStarted") == 1).await);
    let started = noc
        .taken()
        .into_iter()
        .find(|t| t.is("fcpNodeStarted"))
        .unwrap();
    assert_eq!(started.object("fcpNodeId"), Some("node-1"));
    assert_eq!(started.object("fcpServiceKind"), Some("registrar"));
    assert_eq!(started.object("fcpRegion"), Some("eu"));

    // A dependency lost, and lost again: one raise; back, one clear; back
    // again, nothing.
    let lost = Err("connection refused".to_string());
    traps.check("redis", true, true, &lost);
    traps.check("redis", true, true, &lost);
    assert!(until(&noc, |t| count(t, "fcpDependencyLost") == 1).await);
    traps.check("redis", true, true, &Ok(()));
    traps.check("redis", true, true, &Ok(()));
    assert!(until(&noc, |t| count(t, "fcpDependencyRestored") == 1).await);
    let raise = noc
        .taken()
        .into_iter()
        .find(|t| t.is("fcpDependencyLost"))
        .unwrap();
    assert_eq!(
        raise.object("fcpAlarmId"),
        Some("fcpDependencyLost/redis@node-1")
    );
    assert_eq!(raise.object("fcpDependencyName"), Some("redis"));
    assert_eq!(raise.object("fcpReason"), Some("connection refused"));
    assert_eq!(raise.number("fcpSeverity"), Some(4));
    let clear = noc
        .taken()
        .into_iter()
        .find(|t| t.is("fcpDependencyRestored"))
        .unwrap();
    assert_eq!(
        clear.object("fcpAlarmId"),
        Some("fcpDependencyLost/redis@node-1")
    );
    assert_eq!(clear.number("fcpSeverity"), Some(1));

    // A check that passes was never raised: nothing. One not required
    // fails at warning, which the quiet destination's minimum leaves out.
    traps.check("tls", false, false, &Ok(()));
    traps.check("tls", false, false, &Err("expired".into()));
    assert!(until(&noc, |t| count(t, "fcpCheckFailed") == 1).await);
    let failed = noc
        .taken()
        .into_iter()
        .find(|t| t.is("fcpCheckFailed"))
        .unwrap();
    assert_eq!(failed.number("fcpSeverity"), Some(6), "warning");
    assert_eq!(failed.object("fcpCheckName"), Some("tls"));
    assert_eq!(
        traps.raised(),
        vec!["fcpCheckFailed/tls@node-1".to_string()]
    );
    traps.check("tls", false, false, &Ok(()));
    assert!(until(&noc, |t| count(t, "fcpCheckRecovered") == 1).await);
    assert!(traps.raised().is_empty());

    // The quiet destination took the major dependency alarm and its clear,
    // and nothing it excluded or that was under its minimum.
    let q = quiet.taken();
    assert_eq!(count(&q, "fcpDependencyLost"), 1);
    assert_eq!(count(&q, "fcpDependencyRestored"), 1);
    assert_eq!(count(&q, "fcpNodeStarted"), 0);
    assert_eq!(count(&q, "fcpCheckFailed"), 0);
    assert_eq!(count(&q, "fcpCheckRecovered"), 0);

    // The silent destination was asked (informs, tried twice each) and
    // held nobody up: everything above reached the others within the
    // waits.
    assert!(silent.taken().len() >= 2, "the informs were not sent");

    // The watchdog's alarm about another node: raised, and cleared every
    // time it is back, whatever this process raised before.
    traps.peer("cm-2", "call_manager", Some("its beacon stopped"));
    assert!(until(&noc, |t| count(t, "fcpServiceDown") == 1).await);
    traps.peer("cm-2", "call_manager", None);
    traps.peer("cm-2", "call_manager", None);
    assert!(until(&noc, |t| count(t, "fcpServiceUp") == 2).await);
    let down = noc
        .taken()
        .into_iter()
        .find(|t| t.is("fcpServiceDown"))
        .unwrap();
    assert_eq!(down.object("fcpPeerNodeId"), Some("cm-2"));
    assert_eq!(down.object("fcpAlarmId"), Some("fcpServiceDown/cm-2"));
    assert_eq!(down.object("fcpNodeId"), Some("node-1"));

    // A test trap to one destination, whatever its filter; one this
    // process has not been given is said so.
    let outcome = traps.test("quiet", "an operator").await;
    assert!(outcome.sent && !outcome.acknowledged, "{outcome:?}");
    assert!(until(&quiet, |t| count(t, "fcpTestTrap") == 1).await);
    let outcome = traps.test("silent", "an operator").await;
    assert!(!outcome.sent && outcome.attempts == 2, "{outcome:?}");
    let outcome = traps.test("nowhere", "an operator").await;
    assert!(outcome
        .error
        .unwrap()
        .contains("does not have destination nowhere"));

    // The destinations change: the next trap goes where they are now.
    let late = StandInManager::start(&["node"], Vec::new()).await;
    tx.send_replace(Arc::new(vec![destination("late", &late)]));
    let at = Instant::now();
    traps.stopping(Duration::from_secs(2)).await;
    assert!(at.elapsed() < Duration::from_secs(2));
    assert!(until(&late, |t| count(t, "fcpNodeStopping") == 1).await);
    assert_eq!(count(&noc.taken(), "fcpNodeStopping"), 0);
}
