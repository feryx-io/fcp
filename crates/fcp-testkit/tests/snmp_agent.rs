//! SNMP N5 (`docs/SNMP.md` §2.7): `fcp-snmp`'s agent read by net-snmp's
//! `snmpwalk`, `snmpbulkwalk` and `snmpget`, over v2c with a read community
//! and v3 under every authentication and privacy algorithm we offer, with
//! net-snmp's own engine discovery and time synchronization.
//!
//! Skipped without net-snmp unless `FCP_SNMP_TESTS=required`.

use std::sync::Arc;

use fcp_snmp::agent::{Agent, AgentConfig, Mib, SystemInfo};
use fcp_snmp::{engine_id_text, AuthProtocol, LocalEngine, PrivProtocol, UsmUser, Value};
use fcp_testkit::snmp::NetSnmp;

const AUTH_PASS: &str = "authpass-0123";
const PRIV_PASS: &str = "privpass-4567";

fn row(i: u32) -> Vec<u32> {
    vec![1, 3, 6, 1, 4, 1, fcp_snmp::PEN, 1, 1, 2, 1, 2, i]
}

fn users() -> Vec<UsmUser> {
    let mut users = Vec::new();
    for auth in AuthProtocol::ALL {
        users.push(
            UsmUser::new(
                format!("u-{}-none", auth.net_snmp_name()),
                auth,
                AUTH_PASS,
                None,
            )
            .unwrap(),
        );
        for privacy in fcp_snmp::PrivProtocol::ALL {
            users.push(
                UsmUser::new(
                    format!("u-{}-{}", auth.net_snmp_name(), privacy.net_snmp_name()),
                    auth,
                    AUTH_PASS,
                    Some((privacy, PRIV_PASS)),
                )
                .unwrap(),
            );
        }
    }
    users
}

async fn agent() -> Agent {
    let engine = Arc::new(LocalEngine::ephemeral(engine_id_text("agent-walk")));
    let config = AgentConfig {
        community: Some("ro-community".into()),
        users: users(),
        system: SystemInfo {
            descr: "FCP registrar test".into(),
            object_id: vec![1, 3, 6, 1, 4, 1, fcp_snmp::PEN, 1, 3, 1],
            name: "walk-node".into(),
            contact: "ops@example.com".into(),
            location: "rack 4".into(),
        },
    };
    let source = Arc::new(|| {
        (1..=300u32)
            .map(|i| (row(i), Value::text(format!("row {i}"))))
            .collect::<Mib>()
    });
    Agent::bind("127.0.0.1:0".parse().unwrap(), engine, config, source)
        .await
        .expect("bind the agent")
}

#[tokio::test]
async fn net_snmp_walks_the_agent_over_v2c_and_every_v3_algorithm() {
    let Some(net) = NetSnmp::find() else { return };
    let agent = agent().await;
    let target = format!("udp:{}", agent.local_addr());

    // v2c: a GetNext walk of everything, then a bulk walk.
    let (ok, out) = net
        .run(
            "snmpwalk",
            &[
                "-v2c",
                "-c",
                "ro-community",
                "-On",
                "-t",
                "2",
                "-r",
                "1",
                &target,
                ".1",
            ],
        )
        .await;
    assert!(ok, "{out}");
    assert!(
        out.contains(".1.3.6.1.2.1.1.5.0 = STRING: \"walk-node\""),
        "{out}"
    );
    assert!(out.contains("row 300"), "{out}");
    assert!(
        out.contains(".1.3.6.1.6.3.10.2.1.1.0 = Hex-STRING"),
        "{out}"
    );
    let (ok, out) = net
        .run(
            "snmpbulkwalk",
            &[
                "-v2c",
                "-c",
                "ro-community",
                "-On",
                "-Cr50",
                &target,
                ".1.3.6.1.4.1",
            ],
        )
        .await;
    assert!(ok, "{out}");
    assert_eq!(out.matches("row ").count(), 300, "{out}");

    // A wrong community is not answered.
    let (ok, out) = net
        .run(
            "snmpget",
            &[
                "-v2c",
                "-c",
                "public",
                "-t",
                "1",
                "-r",
                "0",
                &target,
                ".1.3.6.1.2.1.1.5.0",
            ],
        )
        .await;
    assert!(!ok, "{out}");

    // v3: every user at its level, discovered and synchronized by net-snmp.
    for user in users() {
        let auth = user.auth_protocol().unwrap();
        let mut args: Vec<String> = vec![
            "-v3".into(),
            "-On".into(),
            "-t".into(),
            "2".into(),
            "-r".into(),
            "1".into(),
            "-u".into(),
            user.name.clone(),
            "-a".into(),
            auth.net_snmp_name().into(),
            "-A".into(),
            AUTH_PASS.into(),
        ];
        match user.priv_protocol() {
            Some(p) => args.extend([
                "-l".into(),
                "authPriv".into(),
                "-x".into(),
                net_snmp_priv(p).into(),
                "-X".into(),
                PRIV_PASS.into(),
            ]),
            None => args.extend(["-l".into(), "authNoPriv".into()]),
        }
        args.extend(["-Cr25".into(), target.clone(), ".1.3.6.1.2.1.1".into()]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (ok, out) = net.run("snmpbulkwalk", &args).await;
        assert!(ok, "{}: {out}", user.name);
        assert!(out.contains("\"walk-node\""), "{}: {out}", user.name);
    }

    // A wrong password is refused.
    let (ok, out) = net
        .run(
            "snmpget",
            &[
                "-v3",
                "-t",
                "1",
                "-r",
                "0",
                "-u",
                "u-SHA-256-none",
                "-l",
                "authNoPriv",
                "-a",
                "SHA-256",
                "-A",
                "wrongpass-000",
                &target,
                ".1.3.6.1.2.1.1.5.0",
            ],
        )
        .await;
    assert!(!ok, "{out}");
}

/// What net-snmp's `-x` calls each privacy protocol: its Blumenthal
/// extension for AES-192 and AES-256, as our keys are made.
fn net_snmp_priv(p: PrivProtocol) -> &'static str {
    match p {
        PrivProtocol::Aes128 => "AES",
        PrivProtocol::Aes192 => "AES-192",
        PrivProtocol::Aes256 => "AES-256",
    }
}
