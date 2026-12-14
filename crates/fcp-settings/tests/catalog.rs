//! "Every single item" (`docs/CONFIGURATION_IN_DATABASE.md` §2.1): every
//! setting of every service is described and marked, agrees with the rules
//! the store follows today, and is in `docs/SETTINGS.md` as rendered.

use fcp_settings::{services, Apply, Scope};
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn every_setting_is_described_and_marked() {
    let mut problems = Vec::new();
    for service in services() {
        match service.settings() {
            Ok(settings) => assert!(!settings.is_empty(), "{} has no settings", service.kind),
            Err(p) => problems.extend(p.into_iter().map(|p| format!("{}: {p}", service.kind))),
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// Until the store holds settings by key (C2), C0's rules keep a node's own
/// settings and secrets out of `config_settings` by name. A key they call a
/// node's own must be one here, and a key they call secret must be marked
/// secret, or the catalog and the store disagree about where it lives.
/// Keys C0's name rule calls a node's own that are not: it keeps them from
/// the store, so each node takes them from its file, which is safe. C2
/// replaces the rule with the catalog's marks, and this list goes with it.
const NOT_A_NODES_OWN: &[&str] = &[
    // A URL's path on the backend, not a file.
    "api-gateway.backends.*.health_check_path",
    // The bucket's region, not the node's.
    "*.s3.region",
    // The path XCAP is served under on the HTTP API, not a file.
    "presence.xcap.root_path",
    // The mail relay's address, not this node's.
    "*.smtp.host",
    "*.smtp.port",
];

fn misread(service: &str, key: &str) -> bool {
    let full = format!("{service}.{key}");
    NOT_A_NODES_OWN.iter().any(|pattern| {
        let parts: Vec<&str> = pattern.split('.').collect();
        let have: Vec<&str> = full.split('.').collect();
        // A leading `*` matches any prefix; another `*` one part.
        let (parts, have) = if parts[0] == "*" {
            let n = parts.len() - 1;
            (&parts[1..], &have[have.len().saturating_sub(n)..])
        } else {
            (&parts[..], &have[..])
        };
        parts.len() == have.len() && parts.iter().zip(have).all(|(p, h)| *p == "*" || p == h)
    })
}

#[test]
fn the_marks_agree_with_what_the_store_keeps_out() {
    let mut problems = Vec::new();
    for service in services() {
        for s in service.settings().unwrap_or_default() {
            let name = s.key.rsplit('.').next().unwrap_or(&s.key);
            let outside = matches!(s.apply, Apply::Bootstrap | Apply::Content(_));
            if fcp_core::config_store::is_node_key(name)
                && !outside
                && !misread(service.kind, &s.key)
                && s.scope != Some(Scope::Node)
            {
                problems.push(format!(
                    "{}.{}: kept from the store as a node's own, but its scope is {:?}",
                    service.kind, s.key, s.scope
                ));
            }
            let text = s.kind.contains("string");
            if fcp_core::config::is_secret_key(name) && text && !s.secret && !outside {
                problems.push(format!(
                    "{}.{}: kept from the store as a secret, but not marked secret",
                    service.kind, s.key
                ));
            }
            if matches!(s.apply, Apply::Live(_) | Apply::Restart(_)) && s.scope.is_none() {
                problems.push(format!("{}.{}: no scope", service.kind, s.key));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// Every binary that reads a TOML file of its own is in the catalog: C1
/// moved them all (`docs/CONFIGURATION_IN_DATABASE.md` §7).
#[test]
fn every_binary_is_in_the_catalog() {
    let mut listed: Vec<String> = services().iter().map(|s| s.binary.to_string()).collect();
    listed.sort();
    let mut binaries = Vec::new();
    for entry in std::fs::read_dir(repo().join("crates")).unwrap() {
        let dir = entry.unwrap().path();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        let main = dir.join("src/main.rs");
        let config = dir.join("src/config.rs");
        if main.exists() && config.exists() && name != "fcp-cli" && name != "fcp-loadgen" {
            binaries.push(name);
        }
    }
    binaries.sort();
    assert_eq!(
        binaries, listed,
        "a binary with a config.rs is not in the catalog"
    );
}

/// A key deleted as never read (`docs/SETTINGS_AUDIT.md` §5) is refused at
/// startup, like any key that is not a setting.
#[test]
fn a_key_no_binary_reads_is_refused() {
    let refused = fcp_settings::parse_file::<fcp_settings::registrar::RegistrarConfig>(
        "registrar",
        "[registrar]\nrealm = \"example.com\"\n\n[service]\nservice_type = \"registrar\"\n",
    )
    .unwrap_err();
    assert!(
        format!("{refused:#}").contains("service_type"),
        "{refused:#}"
    );
    let parsed: fcp_settings::registrar::RegistrarConfig =
        fcp_settings::parse_file("registrar", "[registrar]\nrealm = \"example.com\"\n").unwrap();
    assert_eq!(parsed.registrar.realm, "example.com");
}

/// The code a service's binary runs, without its tests: its own sources
/// and the settings crate's, which reads the sections every binary shares
/// (`[settings]`, the pool).
fn code_of(binary: &str) -> String {
    fn walk(dir: &std::path::Path, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                out.push_str(code);
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    walk(&repo().join("crates").join(binary).join("src"), &mut out);
    walk(&repo().join("crates/fcp-settings/src"), &mut out);
    out
}

/// Whether `code` reads a field named `field`: `.field` with nothing of an
/// identifier after it (`config.storage\n    .max_connections` counts).
fn reads_field(code: &str, field: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(field).any(|(at, _)| {
        let before = code[..at].trim_end();
        let after = code[at + field.len()..].chars().next();
        before.ends_with('.') && !after.is_some_and(ident)
    })
}

/// Every restart and bootstrap setting is read by the binary that has it
/// (`docs/SETTINGS_AUDIT.md` §6): a key nothing reads is deleted, not kept.
/// Live settings are held to being taken by each binary's
/// `every_live_key_is_taken` (`docs/LIVE_SETTINGS.md` L0b). This is a
/// floor, not a proof: a field read and then ignored passes.
#[test]
fn every_restart_and_bootstrap_setting_is_read() {
    let mut unread = Vec::new();
    for service in services() {
        let code = code_of(service.binary);
        for s in service.settings().expect("the catalog") {
            if !matches!(s.apply, Apply::Restart(_) | Apply::Bootstrap) {
                continue;
            }
            let field = s
                .key
                .split('.')
                .map(|p| p.trim_end_matches("[]"))
                .rfind(|p| !p.is_empty() && *p != "*")
                .unwrap_or(&s.key);
            if !reads_field(&code, field) {
                unread.push(format!("{}.{}", service.kind, s.key));
            }
        }
    }
    assert!(
        unread.is_empty(),
        "restart or bootstrap settings nothing in their binary reads: {unread:#?}"
    );
}

/// The reader finds a field however the call is laid out, and not a longer
/// name it begins.
#[test]
fn reads_field_finds_a_field_access() {
    assert!(reads_field(
        "let n = config.storage\n    .max_connections;",
        "max_connections"
    ));
    assert!(reads_field("x.cache_file()", "cache_file"));
    assert!(!reads_field(
        "x.max_connections_per_node",
        "max_connections"
    ));
    assert!(!reads_field("pub max_connections: u32,", "max_connections"));
}

#[test]
fn a_secret_s_default_is_never_shown() {
    for service in services() {
        for s in service.settings().unwrap_or_default() {
            if s.secret {
                assert!(s.default.is_none(), "{}.{}", service.kind, s.key);
            }
        }
    }
}

#[test]
fn docs_settings_md_is_the_catalog() {
    let rendered = fcp_settings::markdown::render(&services());
    assert_eq!(
        rendered,
        fcp_settings::markdown::render(&services()),
        "rendered twice, the catalog differs: a default is made at run time \
         (give the field #[setting(default = \"...\")])"
    );
    let path = repo().join("docs/SETTINGS.md");
    if std::env::var("FCP_WRITE_SETTINGS").is_ok() {
        std::fs::write(&path, &rendered).unwrap();
        return;
    }
    let written = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        written == rendered,
        "docs/SETTINGS.md is not the catalog: run \
         `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings --test catalog`"
    );
}

/// A key set alone in its table — what an import leaves when every other
/// key there is the code's default, or a change at the admin writes — is
/// read: no field of a section depends on the section's own `Default` for
/// its value (`docs/CONFIGURATION_IN_DATABASE.md` §2.10, C8).
#[test]
fn a_key_alone_in_its_table_is_read() {
    let mut missing = Vec::new();
    for service in services() {
        let Some(defaults) = service.defaults() else {
            continue;
        };
        for setting in service.settings().unwrap_or_default() {
            let Some(value) = fcp_settings::delivery::get_at(&defaults, &setting.key) else {
                continue;
            };
            if value.is_null() || !setting.key.contains('.') {
                continue;
            }
            let mut doc = serde_json::Value::Object(Default::default());
            fcp_settings::delivery::set_at(&mut doc, &setting.key, value.clone());
            if let Err(e) = service.check_node_file(doc) {
                if e.contains("missing field") {
                    missing.push(format!("{} {}: {e}", service.kind, setting.key));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// Every setting the catalog lists by its reason to take a restart
/// (`docs/LIVE_SETTINGS.md` §3.1), counted as `docs/SETTINGS.md` lists them:
/// once per service that reads it.
fn restart_rows() -> Vec<(String, String, fcp_settings::Because)> {
    let mut rows = Vec::new();
    for service in services() {
        for s in service.settings().expect("the catalog") {
            if let Apply::Restart(r) = &s.apply {
                rows.push((service.kind.to_string(), s.key.clone(), r.because));
            }
        }
    }
    rows
}

#[test]
fn restart_is_kept_for_its_reasons() {
    use fcp_settings::Because;
    let rows = restart_rows();
    // None is left to be made live since L5: a new restart-only setting
    // names one of the seven reasons that are real
    // (`docs/LIVE_SETTINGS.md` §3.1, §5), or is made live.
    let not_yet: Vec<_> = rows
        .iter()
        .filter(|(_, _, b)| *b == Because::NotYetLive)
        .map(|(kind, key, _)| format!("{kind}.{key}"))
        .collect();
    assert!(
        not_yet.is_empty(),
        "restart-only and not yet live: {not_yet:?}; a restart-only setting names why \
         (socket, pool, directory, device, lifeline, counting, store), or is made live"
    );
    // The admin's lifelines are the settings a change to which is typed
    // back (§2.8), and nothing else is one.
    let lifelines: std::collections::BTreeSet<_> = rows
        .iter()
        .filter(|(_, _, b)| *b == Because::Lifeline)
        .map(|(kind, key, _)| format!("{kind}.{key}"))
        .collect();
    let expected: std::collections::BTreeSet<_> = fcp_settings::store::ADMIN_LIFELINES
        .iter()
        .map(|k| format!("admin.{k}"))
        .collect();
    assert_eq!(
        lifelines, expected,
        "lifelines and ADMIN_LIFELINES disagree"
    );
    // A SIP address is what phones and peers hold; a socket held for
    // another reason is not yet live (§3.3). The SBC's `transports` says
    // which of its SIP listeners are bound at all.
    for (kind, key, because) in &rows {
        if *because == Because::Socket {
            let field = key.rsplit('.').next().unwrap_or(key);
            assert!(
                field.ends_with("_bind")
                    || [
                        "local_ip",
                        "local_uri",
                        "public_ip",
                        "external_ip",
                        "transports"
                    ]
                    .contains(&field),
                "{kind}.{key}: `socket` is kept for a SIP or media address (§3.3)"
            );
        }
    }
}

/// Every key that has ever been read from a node's file (bootstrap or
/// content), as `<kind> <key>`, kept in `crates/fcp-settings/file_keys.txt`.
/// Lines are only ever added: a key that later becomes a store key stays
/// listed, which is how the next test sees that it moved.
fn file_keys_now() -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for service in services() {
        for s in service.settings().unwrap_or_default() {
            if matches!(s.apply, Apply::Bootstrap | Apply::Content(_)) {
                out.insert(format!("{} {}", service.kind, s.key));
            }
        }
    }
    out
}

/// A key the store takes that a node used to read from its file is listed
/// in `fcp_settings::promoted::PROMOTED`, or a node that imported its file
/// before would drop the value it runs on (v0.25.810 did this to the
/// admin's `cluster.redis_url`; `docs/CONFIGURATION_IN_DATABASE.md` C3a).
#[test]
fn a_key_the_store_takes_from_a_nodes_file_is_promoted() {
    let path = repo().join("crates/fcp-settings/file_keys.txt");
    let written = std::fs::read_to_string(&path).unwrap_or_default();
    let mut history: std::collections::BTreeSet<String> = written
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let now = file_keys_now();
    let mut problems = Vec::new();
    for service in services() {
        let keys = fcp_settings::delivery::Keys::of(&service).unwrap();
        for k in &keys.keys {
            let line = format!("{} {}", service.kind, k.key);
            let promoted =
                fcp_settings::promoted::promoted_for(service.kind).any(|p| p.key == k.key);
            if history.contains(&line) && !promoted {
                problems.push(format!(
                    "{}: read from a node's file before and a store key now: add it to \
                     fcp_settings::promoted::PROMOTED with this release, so a node that \
                     imported its file before takes it from there",
                    line
                ));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    let missing: Vec<&String> = now.difference(&history).collect();
    if std::env::var("FCP_WRITE_SETTINGS").is_ok() {
        history.extend(now);
        let mut text = String::from(
            "# Every key ever read from a node's file (bootstrap or content), as\n\
             # `<kind> <key>`. Written by `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings\n\
             # --test catalog`; lines are only added, never removed (see\n\
             # `a_key_the_store_takes_from_a_nodes_file_is_promoted`).\n",
        );
        for line in &history {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(&path, text).unwrap();
        return;
    }
    assert!(
        missing.is_empty(),
        "file keys not in crates/fcp-settings/file_keys.txt: {missing:?}; run \
         `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings --test catalog`"
    );
}
