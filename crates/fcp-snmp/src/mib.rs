//! `FCP-MIB`, generated from the catalog (`docs/snmp/FCP-MIB.txt`).
//!
//! `docs_snmp_fcp_mib_is_the_catalog` fails when the file is not what this
//! renders (`FCP_WRITE_MIB=1` rewrites it), and CI compiles it with
//! `smilint -l 6` and net-snmp's parser.

use std::fmt::Write;

use crate::catalog::EventTrap;
use crate::catalog::{
    Family, Syntax, TrapKind, COMMON_OBJECTS, EVENTS, GENERIC_NUMBER, GENERIC_OBJECTS, OBJECTS,
    QUIET_FAMILIES, TRAPS,
};

/// The module's revisions, newest first: `LAST-UPDATED` is the first.
/// Add one whenever the MIB changes after it is published.
pub const REVISIONS: &[(&str, &str)] = &[
    (
        "202612160000Z",
        "The agent's objects: fcpNodeTable, fcpNodeLoadTable, fcpAlarmTable, fcpCounters, and fcpAgents for sysObjectID.",
    ),
    (
        "202612150000Z",
        "The first version: system, telephony and service traps, the generic event notification, and the objects they carry.",
    ),
];

/// The enterprise node's name.
const ENTERPRISE: &str = "feryx";

fn quoted(text: &str, indent: usize) -> String {
    // Wrap at 72 columns inside the quotes.
    let pad = " ".repeat(indent);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && pad.len() + 1 + line.len() + 1 + word.len() > 72 {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    lines.push(line);
    let mut out = String::from("\"");
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(&pad);
            out.push(' ');
        }
        out.push_str(l);
    }
    out.push('"');
    out
}

fn syntax(s: Syntax) -> &'static str {
    match s {
        Syntax::Text => "SnmpAdminString",
        Syntax::Json => "OCTET STRING (SIZE (0..1000))",
        Syntax::Unsigned32 => "Unsigned32",
        Syntax::Counter64 => "Counter64",
        Syntax::DateAndTime => "DateAndTime",
        Syntax::Severity => "FcpAlarmSeverity",
    }
}

/// What each event type becomes, for the generic notification's
/// description: the types it carries.
fn generic_event_types() -> Vec<&'static str> {
    EVENTS
        .iter()
        .filter(|(_, e)| matches!(e, EventTrap::Generic { .. }))
        .map(|(t, _)| *t)
        .collect()
}

/// The whole module.
pub fn render() -> String {
    let mut m = String::new();
    let uses = |s: Syntax| OBJECTS.iter().any(|o| o.syntax == s);
    let mut smi = vec!["MODULE-IDENTITY", "OBJECT-TYPE", "NOTIFICATION-TYPE"];
    smi.push("Unsigned32");
    smi.push("Gauge32");
    smi.push("Counter32");
    if uses(Syntax::Counter64) {
        smi.push("Counter64");
    }
    smi.push("enterprises");
    let mut tc = vec!["TEXTUAL-CONVENTION"];
    let _ = uses(Syntax::Unsigned32);
    tc.push("DateAndTime");
    tc.push("TruthValue");

    writeln!(m, "FCP-MIB DEFINITIONS ::= BEGIN\n").unwrap();
    writeln!(
        m,
        "-- Generated from crates/fcp-snmp/src/catalog.rs: do not edit by hand."
    )
    .unwrap();
    writeln!(m, "-- FCP_WRITE_MIB=1 cargo test -p fcp-snmp rewrites it.").unwrap();
    if crate::PEN_IS_PLACEHOLDER {
        writeln!(m, "--").unwrap();
        writeln!(
            m,
            "-- The enterprise number {} is RFC 5612's, for documentation: Feryx's own\n\
             -- is applied for. Every OID here moves under it when it is assigned.",
            crate::PEN
        )
        .unwrap();
    }
    writeln!(m, "\nIMPORTS").unwrap();
    writeln!(m, "    {}\n        FROM SNMPv2-SMI", smi.join(", ")).unwrap();
    writeln!(m, "    {}\n        FROM SNMPv2-TC", tc.join(", ")).unwrap();
    writeln!(
        m,
        "    MODULE-COMPLIANCE, OBJECT-GROUP, NOTIFICATION-GROUP\n        FROM SNMPv2-CONF"
    )
    .unwrap();
    writeln!(m, "    SnmpAdminString\n        FROM SNMP-FRAMEWORK-MIB;\n").unwrap();

    writeln!(m, "fcpMIB MODULE-IDENTITY").unwrap();
    writeln!(m, "    LAST-UPDATED \"{}\"", REVISIONS[0].0).unwrap();
    writeln!(m, "    ORGANIZATION \"Feryx\"").unwrap();
    writeln!(
        m,
        "    CONTACT-INFO\n        {}",
        quoted("Feryx. https://github.com/feryx-io/fcp", 8)
    )
    .unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted(
            "The notifications of the Ferrous Communications Platform (FCP): \
             alarms, raised and cleared, and notifications of what happened, \
             from every node, every service and the platform. A trap carries \
             where it happened, whose it is and one line to read; an alarm \
             carries its severity, its instance and its probable cause, so a \
             raise and its clear pair. Events without a typed notification \
             are sent as fcpEventNotification.",
            8
        )
    )
    .unwrap();
    for (date, text) in REVISIONS {
        writeln!(
            m,
            "    REVISION \"{date}\"\n    DESCRIPTION\n        {}",
            quoted(text, 8)
        )
        .unwrap();
    }
    writeln!(m, "    ::= {{ {ENTERPRISE} 1 }}\n").unwrap();
    writeln!(
        m,
        "{ENTERPRISE} OBJECT IDENTIFIER ::= {{ enterprises {} }}\n",
        crate::PEN
    )
    .unwrap();

    // The textual convention for severity.
    writeln!(m, "FcpAlarmSeverity ::= TEXTUAL-CONVENTION").unwrap();
    writeln!(m, "    STATUS current").unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted(
            "A perceived severity as ITU X.733 defines it, numbered as ITU-ALARM-TC numbers it.",
            8
        )
    )
    .unwrap();
    let values: Vec<String> = crate::catalog::Severity::ALL
        .iter()
        .map(|s| format!("{}({})", s.name(), *s as u32))
        .collect();
    writeln!(m, "    SYNTAX INTEGER {{ {} }}\n", values.join(", ")).unwrap();

    // The tree.
    writeln!(m, "fcpNotifications OBJECT IDENTIFIER ::= {{ fcpMIB 0 }}").unwrap();
    for family in Family::ALL {
        writeln!(
            m,
            "{} OBJECT IDENTIFIER ::= {{ fcpNotifications {} }}",
            family.mib_name(),
            family as u32
        )
        .unwrap();
        writeln!(
            m,
            "{}Prefix OBJECT IDENTIFIER ::= {{ {} 0 }}",
            family.mib_name(),
            family.mib_name()
        )
        .unwrap();
    }
    writeln!(m, "fcpObjects OBJECT IDENTIFIER ::= {{ fcpMIB 1 }}").unwrap();
    writeln!(m, "fcpTrapObjects OBJECT IDENTIFIER ::= {{ fcpObjects 1 }}").unwrap();
    writeln!(m, "fcpCounters OBJECT IDENTIFIER ::= {{ fcpObjects 4 }}").unwrap();
    writeln!(m, "fcpConformance OBJECT IDENTIFIER ::= {{ fcpMIB 2 }}").unwrap();
    writeln!(m, "fcpAgents OBJECT IDENTIFIER ::= {{ fcpMIB 3 }}").unwrap();
    writeln!(
        m,
        "fcpCompliances OBJECT IDENTIFIER ::= {{ fcpConformance 1 }}"
    )
    .unwrap();
    writeln!(
        m,
        "fcpGroups OBJECT IDENTIFIER ::= {{ fcpConformance 2 }}\n"
    )
    .unwrap();

    // The objects.
    writeln!(m, "-- The objects traps carry.\n").unwrap();
    for o in OBJECTS {
        writeln!(m, "{} OBJECT-TYPE", o.name).unwrap();
        writeln!(m, "    SYNTAX {}", syntax(o.syntax)).unwrap();
        writeln!(m, "    MAX-ACCESS accessible-for-notify").unwrap();
        writeln!(m, "    STATUS current").unwrap();
        writeln!(m, "    DESCRIPTION\n        {}", quoted(o.description, 8)).unwrap();
        writeln!(m, "    ::= {{ fcpTrapObjects {} }}\n", o.number).unwrap();
    }

    render_agent_objects(&mut m);

    // The notifications.
    for family in Family::ALL {
        writeln!(m, "-- {}\n", family.mib_name()).unwrap();
        for t in TRAPS.iter().filter(|t| t.family == family) {
            writeln!(m, "{} NOTIFICATION-TYPE", t.name).unwrap();
            writeln!(
                m,
                "    OBJECTS {{\n        {}\n    }}",
                t.all_objects().join(",\n        ")
            )
            .unwrap();
            writeln!(m, "    STATUS current").unwrap();
            let mut text = t.description.to_string();
            match t.kind {
                TrapKind::Raise => {
                    let clears: Vec<&str> = TRAPS
                        .iter()
                        .filter(|c| matches!(c.kind, TrapKind::Clear { clears } if clears.contains(&t.name)))
                        .map(|c| c.name)
                        .collect();
                    write!(
                        text,
                        " An alarm, raised at {} unless its source says otherwise, cleared by {}. Probable cause: {}.",
                        t.severity.name(),
                        clears.join(" or "),
                        t.cause
                    )
                    .unwrap();
                }
                TrapKind::Clear { clears } => {
                    write!(
                        text,
                        " Clears {} for the same fcpAlarmId.",
                        clears.join(" and ")
                    )
                    .unwrap();
                }
                TrapKind::Notification => {}
            }
            let events: Vec<&str> = EVENTS
                .iter()
                .filter(|(_, e)| match e {
                    EventTrap::Trap(n) => *n == t.name,
                    EventTrap::RaiseOrClear { raise, clear } => {
                        *raise == t.name || *clear == t.name
                    }
                    _ => false,
                })
                .map(|(e, _)| *e)
                .collect();
            match t.sender {
                crate::catalog::Sender::Node => text.push_str(" Sent by the node itself."),
                crate::catalog::Sender::Watchdog => text.push_str(" Sent by the admin's watchdog."),
                crate::catalog::Sender::Emitter => {}
            }
            if !events.is_empty() {
                write!(text, " From the event {}.", events.join(", ")).unwrap();
            }
            writeln!(m, "    DESCRIPTION\n        {}", quoted(&text, 8)).unwrap();
            writeln!(
                m,
                "    ::= {{ {}Prefix {} }}\n",
                family.mib_name(),
                t.number
            )
            .unwrap();
        }
    }

    writeln!(m, "-- Every other event.\n").unwrap();
    let mut generic_objects: Vec<&str> = COMMON_OBJECTS.to_vec();
    generic_objects.extend_from_slice(GENERIC_OBJECTS);
    writeln!(m, "fcpEventNotification NOTIFICATION-TYPE").unwrap();
    writeln!(
        m,
        "    OBJECTS {{\n        {}\n    }}",
        generic_objects.join(",\n        ")
    )
    .unwrap();
    writeln!(m, "    STATUS current").unwrap();
    let text = format!(
        "A platform event with no typed notification: fcpEventType names it and \
         fcpEventDetails carries it as JSON. The default filter leaves out the \
         families {} (their typed notifications are still sent). The event \
         types sent this way: {}.",
        QUIET_FAMILIES.join(", "),
        generic_event_types().join(", ")
    );
    writeln!(m, "    DESCRIPTION\n        {}", quoted(&text, 8)).unwrap();
    writeln!(m, "    ::= {{ fcpNotifications {GENERIC_NUMBER} }}\n").unwrap();

    // Conformance.
    writeln!(m, "-- Conformance.\n").unwrap();
    writeln!(m, "fcpCompliance MODULE-COMPLIANCE").unwrap();
    writeln!(m, "    STATUS current").unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted("What an FCP deployment sends.", 8)
    )
    .unwrap();
    let mut groups = vec!["fcpTrapObjectsGroup".to_string()];
    let optional = format!("fcpGroups {}", Family::ALL.len() + 3);
    for family in Family::ALL {
        groups.push(format!("{}Group", family.mib_name()));
    }
    groups.push("fcpEventNotificationGroup".into());
    writeln!(
        m,
        "    MODULE -- this module\n        MANDATORY-GROUPS {{\n            {}\n        }}",
        groups.join(",\n            ")
    )
    .unwrap();
    let _ = &optional;
    writeln!(
        m,
        "        GROUP fcpAgentObjectsGroup\n        DESCRIPTION\n            {}",
        quoted(
            "Required of a node whose agent is on ([snmp] agent_enabled); the alarm table and the cluster's rows only of the admin's.",
            12
        )
    )
    .unwrap();
    writeln!(m, "    ::= {{ fcpCompliances 1 }}\n").unwrap();

    writeln!(m, "fcpTrapObjectsGroup OBJECT-GROUP").unwrap();
    let names: Vec<&str> = OBJECTS.iter().map(|o| o.name).collect();
    writeln!(
        m,
        "    OBJECTS {{\n        {}\n    }}",
        names.join(",\n        ")
    )
    .unwrap();
    writeln!(m, "    STATUS current").unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted("The objects FCP's notifications carry.", 8)
    )
    .unwrap();
    writeln!(m, "    ::= {{ fcpGroups 1 }}\n").unwrap();

    for (i, family) in Family::ALL.iter().enumerate() {
        writeln!(m, "{}Group NOTIFICATION-GROUP", family.mib_name()).unwrap();
        let names: Vec<&str> = TRAPS
            .iter()
            .filter(|t| t.family == *family)
            .map(|t| t.name)
            .collect();
        writeln!(
            m,
            "    NOTIFICATIONS {{\n        {}\n    }}",
            names.join(",\n        ")
        )
        .unwrap();
        writeln!(m, "    STATUS current").unwrap();
        writeln!(
            m,
            "    DESCRIPTION\n        {}",
            quoted(
                &format!("The notifications under {}.", family.mib_name()),
                8
            )
        )
        .unwrap();
        writeln!(m, "    ::= {{ fcpGroups {} }}\n", i + 2).unwrap();
    }
    writeln!(m, "fcpEventNotificationGroup NOTIFICATION-GROUP").unwrap();
    writeln!(m, "    NOTIFICATIONS {{ fcpEventNotification }}").unwrap();
    writeln!(m, "    STATUS current").unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted("The generic event notification.", 8)
    )
    .unwrap();
    writeln!(m, "    ::= {{ fcpGroups {} }}\n", Family::ALL.len() + 2).unwrap();

    writeln!(m, "fcpAgentObjectsGroup OBJECT-GROUP").unwrap();
    writeln!(
        m,
        "    OBJECTS {{\n        {}\n    }}",
        crate::tables::object_names().join(",\n        ")
    )
    .unwrap();
    writeln!(m, "    STATUS current").unwrap();
    writeln!(
        m,
        "    DESCRIPTION\n        {}",
        quoted("What the agent answers.", 8)
    )
    .unwrap();
    writeln!(m, "    ::= {{ fcpGroups {} }}\n", Family::ALL.len() + 3).unwrap();

    writeln!(m, "END").unwrap();
    m
}

fn table_syntax(kind: crate::tables::Kind) -> &'static str {
    use crate::tables::Kind;
    match kind {
        Kind::Name => "OCTET STRING (SIZE (1..64))",
        Kind::ShortName => "OCTET STRING (SIZE (1..48))",
        Kind::Index => "Unsigned32 (1..4294967295)",
        Kind::Text => "SnmpAdminString",
        Kind::Gauge => "Gauge32",
        Kind::Counter => "Counter32",
        Kind::Time => "DateAndTime",
        Kind::Oid => "OBJECT IDENTIFIER",
        Kind::Truth => "TruthValue",
        Kind::Severity => "FcpAlarmSeverity",
        Kind::Status => "INTEGER",
    }
}

/// The agent's tables, counters and `sysObjectID`s (N5).
fn render_agent_objects(m: &mut String) {
    use crate::tables::{Kind, AGENTS, COUNTERS, TABLES};
    writeln!(m, "-- What the agent answers.\n").unwrap();
    for t in TABLES {
        writeln!(m, "{} OBJECT-TYPE", t.name).unwrap();
        writeln!(m, "    SYNTAX SEQUENCE OF {}", entry_type(t.entry)).unwrap();
        writeln!(m, "    MAX-ACCESS not-accessible").unwrap();
        writeln!(m, "    STATUS current").unwrap();
        writeln!(m, "    DESCRIPTION\n        {}", quoted(t.description, 8)).unwrap();
        writeln!(m, "    ::= {{ fcpObjects {} }}\n", t.number).unwrap();

        writeln!(m, "{} OBJECT-TYPE", t.entry).unwrap();
        writeln!(m, "    SYNTAX {}", entry_type(t.entry)).unwrap();
        writeln!(m, "    MAX-ACCESS not-accessible").unwrap();
        writeln!(m, "    STATUS current").unwrap();
        writeln!(
            m,
            "    DESCRIPTION\n        {}",
            quoted(&format!("One row of {}.", t.name), 8)
        )
        .unwrap();
        writeln!(m, "    INDEX {{ {} }}", t.index.join(", ")).unwrap();
        writeln!(m, "    ::= {{ {} 1 }}\n", t.name).unwrap();

        writeln!(m, "{} ::= SEQUENCE {{", entry_type(t.entry)).unwrap();
        let fields: Vec<String> = t
            .columns
            .iter()
            .map(|c| {
                let syntax = match c.kind {
                    Kind::Name | Kind::ShortName => "OCTET STRING",
                    Kind::Index => "Unsigned32",
                    Kind::Status => "INTEGER",
                    k => table_syntax(k),
                };
                format!("    {} {}", c.name, syntax)
            })
            .collect();
        writeln!(m, "{}\n}}\n", fields.join(",\n")).unwrap();

        for c in t.columns {
            writeln!(m, "{} OBJECT-TYPE", c.name).unwrap();
            if c.kind == Kind::Status {
                let values: Vec<String> = crate::tables::Status::ALL
                    .iter()
                    .map(|s| format!("{}({})", s.name(), *s as u32))
                    .collect();
                writeln!(m, "    SYNTAX INTEGER {{ {} }}", values.join(", ")).unwrap();
            } else {
                writeln!(m, "    SYNTAX {}", table_syntax(c.kind)).unwrap();
            }
            let access = if matches!(c.kind, Kind::Name | Kind::ShortName | Kind::Index) {
                "not-accessible"
            } else {
                "read-only"
            };
            writeln!(m, "    MAX-ACCESS {access}").unwrap();
            writeln!(m, "    STATUS current").unwrap();
            writeln!(m, "    DESCRIPTION\n        {}", quoted(c.description, 8)).unwrap();
            writeln!(m, "    ::= {{ {} {} }}\n", t.entry, c.number).unwrap();
        }
    }
    for c in COUNTERS {
        writeln!(m, "{} OBJECT-TYPE", c.name).unwrap();
        writeln!(m, "    SYNTAX {}", table_syntax(c.kind)).unwrap();
        writeln!(m, "    MAX-ACCESS read-only").unwrap();
        writeln!(m, "    STATUS current").unwrap();
        writeln!(m, "    DESCRIPTION\n        {}", quoted(c.description, 8)).unwrap();
        writeln!(m, "    ::= {{ fcpCounters {} }}\n", c.number).unwrap();
    }
    writeln!(m, "-- sysObjectID, one per kind of service.\n").unwrap();
    for (kind, name, n) in AGENTS {
        writeln!(
            m,
            "{name} OBJECT IDENTIFIER ::= {{ fcpAgents {n} }} -- {kind}"
        )
        .unwrap();
    }
    writeln!(m).unwrap();
}

/// `fcpNodeEntry` → `FcpNodeEntry`.
fn entry_type(entry: &str) -> String {
    let mut c = entry.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}
