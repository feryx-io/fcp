//! SNMP N0 (`docs/SNMP.md` §5): `fcp-snmp`'s traps and informs against
//! net-snmp both ways — ours to `snmptrapd`, net-snmp's `snmptrap` and
//! `snmpinform` to the stand-in manager — for v2c and every v3
//! authentication and privacy algorithm we offer.
//!
//! Skipped without net-snmp unless `FCP_SNMP_TESTS=required`.

use std::sync::Arc;
use std::time::Duration;

use fcp_snmp::{
    engine_id_text, test_trap_oid, text_oid, AuthProtocol, Destination, LocalEngine, Notification,
    Outcome, PduKind, PrivProtocol, Security, TrapSender, UsmUser, Value, Varbind,
};
use fcp_testkit::snmp::{NetSnmp, StandInManager};

const AUTH_PASS: &str = "authpass-0123";
const PRIV_PASS: &str = "privpass-4567";

fn dotted(oid: &[u32]) -> String {
    oid.iter().map(|a| format!(".{a}")).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn note(text: &str) -> Notification {
    Notification {
        trap_oid: test_trap_oid(),
        varbinds: vec![Varbind::new(&text_oid(), Value::text(text))],
    }
}

/// Every security level and algorithm pair, named for its user.
fn combos() -> Vec<(String, AuthProtocol, Option<PrivProtocol>)> {
    let mut all = Vec::new();
    for auth in AuthProtocol::ALL {
        all.push((format!("u-{}-none", auth.net_snmp_name()), auth, None));
        for privacy in PrivProtocol::ALL {
            all.push((
                format!("u-{}-{}", auth.net_snmp_name(), privacy.net_snmp_name()),
                auth,
                Some(privacy),
            ));
        }
    }
    all
}

fn user(name: &str, auth: AuthProtocol, privacy: Option<PrivProtocol>) -> UsmUser {
    UsmUser::new(name, auth, AUTH_PASS, privacy.map(|p| (p, PRIV_PASS))).unwrap()
}

/// `createUser` for `snmptrapd.conf`; with `engine`, for traps from it.
fn create_user(
    name: &str,
    auth: AuthProtocol,
    privacy: Option<PrivProtocol>,
    engine: Option<&[u8]>,
) -> String {
    let engine = engine
        .map(|e| format!("-e 0x{} ", hex(e)))
        .unwrap_or_default();
    let privacy = privacy
        .map(|p| format!(" {} {PRIV_PASS}", p.net_snmp_name()))
        .unwrap_or_default();
    format!(
        "createUser {engine}{name} {} {AUTH_PASS}{privacy}",
        auth.net_snmp_name()
    )
}

async fn sender(name: &str) -> TrapSender {
    let engine = Arc::new(LocalEngine::ephemeral(engine_id_text(name)));
    TrapSender::new(engine, "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn our_v2c_trap_and_inform_reach_snmptrapd() {
    let Some(net) = NetSnmp::find() else { return };
    let trapd = net.trapd("authCommunity log,execute,net public").await;
    let sender = sender("v2c-sender").await;
    let to = Destination::trap(trapd.addr, Security::Community("public".into()));
    assert_eq!(
        sender.send(&to, &note("v2c-trap-1")).await.unwrap(),
        Outcome::Sent
    );
    assert!(
        trapd
            .wait_for(Duration::from_secs(5), |l| l.contains("v2c-trap-1"))
            .await,
        "snmptrapd did not log the trap:\n{}",
        trapd.output()
    );
    let output = trapd.output();
    assert!(output.contains(&dotted(&test_trap_oid())), "{output}");

    let to = Destination::inform(trapd.addr, Security::Community("public".into()));
    let outcome = sender.send(&to, &note("v2c-inform-1")).await.unwrap();
    assert_eq!(outcome, Outcome::Acknowledged { attempts: 1 });

    // A community it does not take: logged by nobody.
    let to = Destination::trap(trapd.addr, Security::Community("wrong".into()));
    sender
        .send(&to, &note("v2c-wrong-community"))
        .await
        .unwrap();
    assert!(
        !trapd
            .wait_for(Duration::from_secs(1), |l| l
                .contains("v2c-wrong-community"))
            .await
    );
}

#[tokio::test]
async fn our_v3_traps_reach_snmptrapd_under_every_algorithm() {
    let Some(net) = NetSnmp::find() else { return };
    let sender = sender("v3-trap-sender").await;
    let engine = sender.engine().id().to_vec();
    let mut config = Vec::new();
    for (name, auth, privacy) in combos() {
        config.push(create_user(&name, auth, privacy, Some(&engine)));
        config.push(format!("authUser log,execute,net {name}"));
    }
    let trapd = net.trapd(&config.join("\n")).await;
    for (name, auth, privacy) in combos() {
        let to = Destination::trap(trapd.addr, Security::Usm(user(&name, auth, privacy)));
        let text = format!("trap-{name}");
        sender.send(&to, &note(&text)).await.unwrap();
        assert!(
            trapd
                .wait_for(Duration::from_secs(5), |l| l
                    .contains(&format!("\"{text}\"")))
                .await,
            "snmptrapd did not take {name}'s trap:\n{}",
            trapd.output()
        );
    }

    // A wrong password does not authenticate.
    let wrong = UsmUser::new(
        "u-SHA-256-AES",
        AuthProtocol::Sha256,
        "not-the-password",
        Some((PrivProtocol::Aes128, PRIV_PASS)),
    )
    .unwrap();
    let to = Destination::trap(trapd.addr, Security::Usm(wrong));
    sender
        .send(&to, &note("trap-wrong-password"))
        .await
        .unwrap();
    assert!(
        !trapd
            .wait_for(Duration::from_secs(1), |l| l
                .contains("trap-wrong-password"))
            .await,
        "{}",
        trapd.output()
    );
}

#[tokio::test]
async fn our_v3_informs_are_acknowledged_by_snmptrapd() {
    let Some(net) = NetSnmp::find() else { return };
    let mut config = Vec::new();
    let picked = [
        ("i-sha1", AuthProtocol::Sha1, None),
        (
            "i-sha256-aes",
            AuthProtocol::Sha256,
            Some(PrivProtocol::Aes128),
        ),
        (
            "i-sha512-aes256",
            AuthProtocol::Sha512,
            Some(PrivProtocol::Aes256),
        ),
        (
            "i-sha224-aes192",
            AuthProtocol::Sha224,
            Some(PrivProtocol::Aes192),
        ),
    ];
    for (name, auth, privacy) in picked {
        // Informs are authoritative at the receiver: no engine id.
        config.push(create_user(name, auth, privacy, None));
        config.push(format!("authUser log,execute,net {name}"));
    }
    let trapd = net.trapd(&config.join("\n")).await;
    let sender = sender("v3-inform-sender").await;
    for (name, auth, privacy) in picked {
        let to = Destination::inform(trapd.addr, Security::Usm(user(name, auth, privacy)));
        let text = format!("inform-{name}");
        let outcome = sender.send(&to, &note(&text)).await.unwrap_or_else(|e| {
            panic!("{name}: {e}\n{}", trapd.output());
        });
        assert_eq!(outcome, Outcome::Acknowledged { attempts: 1 }, "{name}");
        assert!(
            trapd
                .wait_for(Duration::from_secs(5), |l| l.contains(&text))
                .await,
            "{}",
            trapd.output()
        );
    }
}

#[tokio::test]
async fn net_snmp_traps_and_informs_reach_the_stand_in() {
    let Some(net) = NetSnmp::find() else { return };
    let users = combos()
        .into_iter()
        .map(|(name, auth, privacy)| user(&name, auth, privacy))
        .collect();
    let manager = StandInManager::start(&["public"], users).await;
    let to = manager.addr().to_string();
    let trap_oid = dotted(&test_trap_oid());
    let text_dotted = dotted(&text_oid());

    // v2c, trap then inform.
    for (inform, text) in [(false, "netsnmp-v2c-trap"), (true, "netsnmp-v2c-inform")] {
        let args: Vec<String> = [
            "-v",
            "2c",
            "-c",
            "public",
            &to,
            "",
            &trap_oid,
            &text_dotted,
            "s",
            text,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (ok, out) = net.send(inform, &args).await;
        assert!(ok, "{out}");
        let taken = manager
            .expect(Duration::from_secs(5), |t| {
                t.text(&text_oid()) == Some(text)
            })
            .await
            .unwrap_or_else(|| panic!("{text} not taken: {:?}", manager.refused()));
        assert_eq!(taken.version, "v2c");
        assert_eq!(taken.trap_oid(), Some(test_trap_oid().as_slice()));
        assert_eq!(
            taken.kind,
            if inform {
                PduKind::Inform
            } else {
                PduKind::Trap
            }
        );
    }

    // v3, every pair, as traps from net-snmp's own engine.
    let theirs = format!("0x{}", hex(&engine_id_text("net-snmp")));
    for (name, auth, privacy) in combos() {
        let text = format!("netsnmp-{name}");
        let mut args: Vec<String> = vec![
            "-v".into(),
            "3".into(),
            "-e".into(),
            theirs.clone(),
            "-u".into(),
            name.clone(),
        ];
        args.extend([
            "-a".into(),
            auth.net_snmp_name().into(),
            "-A".into(),
            AUTH_PASS.into(),
        ]);
        match privacy {
            Some(p) => args.extend([
                "-l".into(),
                "authPriv".into(),
                "-x".into(),
                p.net_snmp_name().into(),
                "-X".into(),
                PRIV_PASS.into(),
            ]),
            None => args.extend(["-l".into(), "authNoPriv".into()]),
        }
        args.extend([
            to.clone(),
            String::new(),
            trap_oid.clone(),
            text_dotted.clone(),
            "s".into(),
            text.clone(),
        ]);
        let (ok, out) = net.send(false, &args).await;
        assert!(ok, "{name}: {out}");
        let taken = manager
            .expect(Duration::from_secs(5), |t| {
                t.text(&text_oid()) == Some(text.as_str())
            })
            .await
            .unwrap_or_else(|| panic!("{name}'s trap not taken: {:?}", manager.refused()));
        assert!(taken.authenticated);
        assert_eq!(taken.encrypted, privacy.is_some());
        assert_eq!(taken.principal, name);
    }

    // v3 informs: net-snmp discovers the stand-in's engine and waits for
    // its answer; snmpinform fails when none comes.
    for (name, auth, privacy) in [
        (
            "u-SHA-256-AES".to_string(),
            AuthProtocol::Sha256,
            Some(PrivProtocol::Aes128),
        ),
        (
            "u-SHA-512-AES-256".to_string(),
            AuthProtocol::Sha512,
            Some(PrivProtocol::Aes256),
        ),
        ("u-SHA-none".to_string(), AuthProtocol::Sha1, None),
    ] {
        let text = format!("netsnmp-inform-{name}");
        let mut args: Vec<String> = vec![
            "-v".into(),
            "3".into(),
            "-u".into(),
            name.clone(),
            "-r".into(),
            "0".into(),
        ];
        args.extend([
            "-a".into(),
            auth.net_snmp_name().into(),
            "-A".into(),
            AUTH_PASS.into(),
        ]);
        match privacy {
            Some(p) => args.extend([
                "-l".into(),
                "authPriv".into(),
                "-x".into(),
                p.net_snmp_name().into(),
                "-X".into(),
                PRIV_PASS.into(),
            ]),
            None => args.extend(["-l".into(), "authNoPriv".into()]),
        }
        args.extend([
            to.clone(),
            String::new(),
            trap_oid.clone(),
            text_dotted.clone(),
            "s".into(),
            text.clone(),
        ]);
        let (ok, out) = net.send(true, &args).await;
        assert!(
            ok,
            "{name}'s inform: {out}\nrefused: {:?}",
            manager.refused()
        );
        let taken = manager
            .expect(Duration::from_secs(5), |t| {
                t.text(&text_oid()) == Some(text.as_str())
            })
            .await
            .expect("taken");
        assert_eq!(taken.kind, PduKind::Inform);
        assert_eq!(taken.engine_id, manager.engine_id());
    }

    // A wrong password is refused, not taken.
    let refused_before = manager.refused().len();
    let args: Vec<String> = [
        "-v",
        "3",
        "-e",
        &theirs,
        "-u",
        "u-SHA-256-AES",
        "-l",
        "authPriv",
        "-a",
        "SHA-256",
        "-A",
        "not-the-password",
        "-x",
        "AES",
        "-X",
        PRIV_PASS,
        &to,
        "",
        &trap_oid,
        &text_dotted,
        "s",
        "netsnmp-wrong-password",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    net.send(false, &args).await;
    assert!(manager
        .expect(Duration::from_secs(1), |t| t.text(&text_oid())
            == Some("netsnmp-wrong-password"))
        .await
        .is_none());
    assert!(manager.refused().len() > refused_before);
}

#[tokio::test]
async fn our_informs_to_the_stand_in_are_answered_and_retried_when_not() {
    let users = vec![user(
        "ops",
        AuthProtocol::Sha256,
        Some(PrivProtocol::Aes128),
    )];
    let manager = StandInManager::start(&["public"], users.clone()).await;
    let sender = sender("stand-in-sender").await;

    let mut to = Destination::inform(manager.addr(), Security::Usm(users[0].clone()));
    to.timeout = Duration::from_millis(300);
    to.retries = 2;
    assert_eq!(
        sender.send(&to, &note("answered")).await.unwrap(),
        Outcome::Acknowledged { attempts: 1 }
    );
    let taken = manager
        .expect(Duration::from_secs(2), |t| {
            t.text(&text_oid()) == Some("answered")
        })
        .await
        .unwrap();
    assert!(taken.encrypted && taken.authenticated);
    assert_eq!(taken.engine_id, manager.engine_id());

    // Silent: sent once and twice again, then given up on.
    manager.set_silent(true);
    let err = sender.send(&to, &note("unanswered")).await.unwrap_err();
    assert!(matches!(err, fcp_snmp::SnmpError::Unanswered(_)), "{err}");
    let tries = manager
        .taken()
        .iter()
        .filter(|t| t.text(&text_oid()) == Some("unanswered"))
        .count();
    assert_eq!(tries, 3);

    // A v3 trap carries the sender's engine, unreportable.
    let trap = Destination::trap(manager.addr(), Security::Usm(users[0].clone()));
    sender.send(&trap, &note("v3-trap")).await.unwrap();
    let taken = manager
        .expect(Duration::from_secs(2), |t| {
            t.text(&text_oid()) == Some("v3-trap")
        })
        .await
        .unwrap();
    assert_eq!(taken.engine_id, sender.engine().id());
    assert_eq!(taken.kind, PduKind::Trap);
}
