//! SNMP N1 (`docs/SNMP.md` §5): `FCP-MIB` compiles cleanly under libsmi,
//! and net-snmp, loading it, names every trap the catalog sends as the MIB
//! names it — so the OIDs in code and in the MIB are one.
//!
//! Skipped without net-snmp, libsmi or the base MIBs unless
//! `FCP_SNMP_TESTS=required`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fcp_snmp::catalog::{self, Syntax, COMMON_OBJECTS, GENERIC_OBJECTS, TRAPS};
use fcp_snmp::{
    engine_id_text, Destination, LocalEngine, Notification, Security, TrapSender, Value, Varbind,
};
use fcp_testkit::snmp::{base_mibs, NetSnmp, Smilint};

fn mib_file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/snmp/FCP-MIB.txt")
}

fn sample(name: &str) -> Value {
    let object = catalog::object(name).unwrap();
    match object.syntax {
        Syntax::Text => Value::text(format!("{name}-value")),
        Syntax::Json => Value::text("{\"type\":\"user.created\"}"),
        Syntax::Unsigned32 => Value::Gauge32(42),
        Syntax::Counter64 => Value::Counter64(42),
        // 2026-12-15 12:00:00.0
        Syntax::DateAndTime => Value::OctetString(vec![0x07, 0xEA, 12, 15, 12, 0, 0, 0]),
        Syntax::Severity => Value::Integer(4),
    }
}

fn varbinds(objects: &[&str]) -> Vec<Varbind> {
    objects
        .iter()
        .map(|name| Varbind {
            oid: catalog::object_oid(name).unwrap(),
            value: sample(name),
        })
        .collect()
}

#[test]
fn the_mib_passes_smilint_at_level_6() {
    let (Some(smilint), Some(base)) = (Smilint::find(), base_mibs()) else {
        return;
    };
    let said = smilint.lint(&mib_file(), &[base]);
    assert!(
        said.trim().is_empty(),
        "smilint -l 6 on docs/snmp/FCP-MIB.txt:\n{said}"
    );
}

#[tokio::test]
async fn net_snmp_names_every_trap_as_the_mib_does() {
    let (Some(net), Some(base)) = (NetSnmp::find(), base_mibs()) else {
        return;
    };
    let docs = mib_file().parent().unwrap().to_path_buf();
    let trapd = net
        .trapd_with_mibs("authCommunity log public", &["FCP-MIB"], &[base, docs])
        .await;
    let engine = Arc::new(LocalEngine::ephemeral(engine_id_text("mib-test")));
    let sender = TrapSender::new(engine, "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let to = Destination::trap(trapd.addr, Security::Community("public".into()));

    let mut expected = Vec::new();
    for t in TRAPS {
        sender
            .send(
                &to,
                &Notification {
                    trap_oid: t.oid(),
                    varbinds: varbinds(&t.all_objects()),
                },
            )
            .await
            .unwrap();
        expected.push(t.name.to_string());
    }
    let mut generic = COMMON_OBJECTS.to_vec();
    generic.extend_from_slice(GENERIC_OBJECTS);
    sender
        .send(
            &to,
            &Notification {
                trap_oid: catalog::generic_oid(),
                varbinds: varbinds(&generic),
            },
        )
        .await
        .unwrap();
    expected.push("fcpEventNotification".into());

    for name in &expected {
        let wanted = format!("FCP-MIB::{name}");
        assert!(
            trapd
                .wait_for(Duration::from_secs(5), |l| l
                    .split_whitespace()
                    .any(|w| w == wanted))
                .await,
            "snmptrapd did not name {name}:\n{}",
            trapd.output()
        );
    }
    // The objects are named too, with their syntax understood: the
    // severity as its enumeration, the time as a date.
    let output = trapd.output();
    for name in ["fcpNodeId.0", "fcpTrunkName.0", "fcpEventDetails.0"] {
        assert!(
            output.contains(&format!("FCP-MIB::{name}")),
            "{name} unnamed:\n{output}"
        );
    }
    assert!(
        output.contains("major(4)"),
        "the severity is not the MIB's enumeration:\n{output}"
    );
    assert!(
        output.contains("2026-12-15,12:0:0.0"),
        "the time is not read as DateAndTime:\n{output}"
    );
}
