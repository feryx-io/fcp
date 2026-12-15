//! The catalog accounts for every event, holds together, and is the MIB.

use std::collections::{BTreeSet, HashSet};

use fcp_events::PlatformEvent;
use fcp_snmp::catalog::{
    self, EventTrap, Family, Sender, TrapKind, ALARM_OBJECTS, COMMON_OBJECTS, EVENTS,
    GENERIC_OBJECTS, OBJECTS, TRAPS,
};

#[test]
fn every_event_type_is_in_the_catalog_once() {
    let listed: Vec<&str> = EVENTS.iter().map(|(t, _)| *t).collect();
    let unique: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(unique.len(), listed.len(), "an event type is listed twice");
    let types: BTreeSet<&str> = PlatformEvent::EVENT_TYPES.iter().copied().collect();
    let missing: Vec<_> = types.difference(&unique).collect();
    let extra: Vec<_> = unique.difference(&types).collect();
    assert!(
        missing.is_empty(),
        "event types with no entry in fcp_snmp::catalog::EVENTS — map each to a trap, \
         the generic notification, or NotATrap with a reason: {missing:?}"
    );
    assert!(
        extra.is_empty(),
        "catalog entries for event types that do not exist: {extra:?}"
    );
}

#[test]
fn the_catalog_holds_together() {
    let mut names = HashSet::new();
    let mut numbers = HashSet::new();
    for t in TRAPS {
        assert!(names.insert(t.name), "{} twice", t.name);
        assert!(
            numbers.insert((t.family, t.number)),
            "{}: number {} taken",
            t.name,
            t.number
        );
        assert!(t.name.starts_with("fcp"), "{}", t.name);
        assert!(
            !t.description.contains('"'),
            "{}: a quote in its description",
            t.name
        );
        assert!(
            t.number != 0 && !(t.family == Family::System && t.number == catalog::GENERIC_NUMBER)
        );
        let objects = t.all_objects();
        let unique: HashSet<_> = objects.iter().collect();
        assert_eq!(
            unique.len(),
            objects.len(),
            "{} carries an object twice",
            t.name
        );
        for o in &objects {
            assert!(
                catalog::object(o).is_some(),
                "{} carries {o}, which is not an object",
                t.name
            );
        }
        match t.kind {
            TrapKind::Raise => {
                assert!(!t.cause.is_empty(), "{} has no probable cause", t.name);
                assert!(
                    TRAPS.iter().any(
                        |c| matches!(c.kind, TrapKind::Clear { clears } if clears.contains(&t.name))
                    ),
                    "nothing clears {}",
                    t.name
                );
            }
            TrapKind::Clear { clears } => {
                assert!(!clears.is_empty());
                for r in clears {
                    let raised = catalog::trap(r)
                        .unwrap_or_else(|| panic!("{} clears {r}, unknown", t.name));
                    assert_eq!(
                        raised.kind,
                        TrapKind::Raise,
                        "{} clears {r}, not a raise",
                        t.name
                    );
                    assert_eq!(
                        raised.sender, t.sender,
                        "{} and {r} come from different senders",
                        t.name
                    );
                }
            }
            TrapKind::Notification => assert!(t.cause.is_empty(), "{}", t.name),
        }
    }

    let mut object_names = HashSet::new();
    let mut object_numbers = HashSet::new();
    for o in OBJECTS {
        assert!(object_names.insert(o.name), "{} twice", o.name);
        assert!(
            object_numbers.insert(o.number),
            "{}: number {} taken",
            o.name,
            o.number
        );
        assert!(!o.description.contains('"'), "{}", o.name);
    }
    // MIB identifiers must differ in more than case (RFC 2578 §3.1).
    let mut every = HashSet::new();
    for name in TRAPS
        .iter()
        .map(|t| t.name)
        .chain(OBJECTS.iter().map(|o| o.name))
        .chain(["fcpEventNotification", "FcpAlarmSeverity"])
    {
        assert!(
            every.insert(name.to_lowercase()),
            "{name} is used twice in the MIB"
        );
    }
    for o in COMMON_OBJECTS
        .iter()
        .chain(ALARM_OBJECTS)
        .chain(GENERIC_OBJECTS)
    {
        assert!(catalog::object(o).is_some(), "{o}");
    }

    for (event, what) in EVENTS {
        match what {
            EventTrap::Trap(name) => {
                let t = catalog::trap(name).unwrap_or_else(|| panic!("{event} → {name}, unknown"));
                assert_eq!(t.kind != TrapKind::Notification, t.is_alarm(), "{event}");
            }
            EventTrap::RaiseOrClear { raise, clear } => {
                let r = catalog::trap(raise).unwrap_or_else(|| panic!("{event} → {raise}"));
                let c = catalog::trap(clear).unwrap_or_else(|| panic!("{event} → {clear}"));
                assert_eq!(r.kind, TrapKind::Raise, "{event}");
                assert!(
                    matches!(c.kind, TrapKind::Clear { clears } if clears.contains(raise)),
                    "{event}: {clear} does not clear {raise}"
                );
            }
            EventTrap::Generic { omit } => {
                for field in *omit {
                    assert!(!field.is_empty(), "{event}");
                }
            }
            EventTrap::NotATrap(reason) => assert!(!reason.is_empty(), "{event} needs a reason"),
        }
    }
}

#[test]
fn what_another_sender_sends_is_not_emitted_again() {
    for t in TRAPS.iter().filter(|t| t.sender != Sender::Emitter) {
        for (event, what) in EVENTS {
            if *what == EventTrap::Trap(t.name) {
                assert!(
                    catalog::emitted_trap(event, true).is_none(),
                    "{event} would send {} twice",
                    t.name
                );
            }
        }
    }
    assert!(catalog::emitted_trap("system.service_down", true).is_none());
    assert_eq!(
        catalog::emitted_trap("trunk.health_changed", true).map(|t| t.name),
        Some("fcpTrunkDown")
    );
    assert_eq!(
        catalog::emitted_trap("trunk.health_changed", false).map(|t| t.name),
        Some("fcpTrunkUp")
    );
    assert!(catalog::emitted_trap("call.ended", true).is_none());
    assert!(!catalog::sent_by_default("call.ended") && catalog::sent_by_default("user.created"));
}

#[test]
fn docs_snmp_fcp_mib_is_the_catalog() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/snmp/FCP-MIB.txt");
    let rendered = fcp_snmp::mib::render();
    if std::env::var_os("FCP_WRITE_MIB").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &rendered).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == rendered,
        "docs/snmp/FCP-MIB.txt is not the catalog: FCP_WRITE_MIB=1 cargo test -p fcp-snmp --test catalog"
    );
}
