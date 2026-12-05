//! "Every single item" (`docs/CONFIGURATION_IN_DATABASE.md` §2.1): every
//! setting of every service is described and marked, agrees with the rules
//! the store follows today, and is in `docs/SETTINGS.md` as rendered.

use fcp_settings::{services, Apply, Scope};
use std::path::PathBuf;

/// Binaries whose configuration has not moved into `fcp-settings` yet; each
/// part of C1 takes its own off, and C1 ends with none.
const PENDING: &[&str] = &[
    "fcp-sbc",
    "fcp-call-manager",
    "fcp-presence-server",
    "fcp-media-server",
    "fcp-tts-server",
    "fcp-conference-server",
    "fcp-ivr",
    "fcp-voicemail-server",
    "fcp-webrtc-gateway",
    "fcp-admin",
    "fcp-events-server",
];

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
            let outside = matches!(
                s.apply,
                Apply::Bootstrap | Apply::Unused(_) | Apply::Content(_)
            );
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
            if matches!(s.apply, Apply::Live | Apply::Restart(_)) && s.scope.is_none() {
                problems.push(format!("{}.{}: no scope", service.kind, s.key));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_binary_is_in_the_catalog_or_pending() {
    let listed: Vec<&str> = services().iter().map(|s| s.binary).collect();
    for b in &listed {
        assert!(
            !PENDING.contains(b),
            "{b} is in the catalog and still pending"
        );
    }
    // Every binary that reads a TOML file of its own.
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
    let mut known: Vec<String> = listed
        .iter()
        .chain(PENDING.iter())
        .map(|s| s.to_string())
        .collect();
    known.sort();
    assert_eq!(
        binaries, known,
        "a binary with a config.rs is in neither list"
    );
}

#[test]
fn a_key_never_read_is_found_in_a_file() {
    let service = fcp_settings::service("registrar").unwrap();
    let file: toml::Value = toml::from_str(
        "[registrar]\nrealm = \"example.com\"\nmax_expires = 600\n\n[service]\nservice_type = \"registrar\"\n",
    )
    .unwrap();
    let file = serde_json::to_value(file).unwrap();
    let mut found: Vec<String> = fcp_settings::catalog::unused_keys_set(&service, &file)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    found.sort();
    assert_eq!(found, vec!["registrar.max_expires", "service.service_type"]);
    // And the file still loads, with a warning.
    let parsed: fcp_settings::registrar::RegistrarConfig = fcp_settings::parse_file(
        "registrar",
        "[registrar]\nrealm = \"example.com\"\nmax_expires = 600\n",
    )
    .unwrap();
    assert_eq!(parsed.registrar.realm, "example.com");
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
