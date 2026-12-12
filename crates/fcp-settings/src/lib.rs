//! Every service's settings, declared once (`docs/CONFIGURATION_IN_DATABASE.md`
//! §2.1).
//!
//! The configuration structs the binaries read live here, one module per
//! service, with the checks that refuse a value at startup. Each field says
//! what it is with `#[setting(...)]` under [`section`]: its scope, how it is
//! applied, whether it is secret. The [`catalog`] reads those marks from
//! each struct's JSON Schema, so the admin can show, check and (from C2)
//! store another binary's settings, and [`markdown`] renders
//! `docs/SETTINGS.md` from it.
//!
//! The types a library owns and several binaries embed (admission, push)
//! stay in their library and carry the same marks.

pub mod catalog;
pub mod client;
pub mod content;
pub mod delivery;
pub mod import;
pub mod markdown;
pub mod store;

pub mod admin;
pub mod api_gateway;
pub mod backup;
pub mod call_manager;
pub mod conference;
pub mod events;
pub mod ivr;
pub mod jobs;
pub mod link;
pub mod media_server;
pub mod presence;
pub mod registrar;
pub mod sbc;
pub mod tts;
pub mod voicemail;
pub mod webrtc_gateway;

pub use catalog::{Apply, Because, Restart, Scope, Service, Setting, Takes};
pub use fcp_core::live::Slot;
pub use fcp_settings_macros::section;

/// Every service in the catalog: every binary that reads a file of its own.
/// Where a binary refuses a configuration at startup with checks of its
/// own, the service runs them too (`Service::checked`), so the store can
/// refuse what the binary would. The SBC's checks only warn: its are
/// deserialized only.
pub fn services() -> Vec<Service> {
    vec![
        Service::checked::<registrar::RegistrarConfig>(
            "registrar",
            "fcp-registrar",
            true,
            registrar::validate_config,
        )
        .with_node_file_check(registrar::validate_node_file),
        Service::of::<api_gateway::GatewayConfig>("api-gateway", "fcp-api-gateway", true),
        Service::of::<jobs::JobsConfig>("jobs", "fcp-jobs", true),
        Service::checked::<backup::BackupConfig>("backup", "fcp-backup", true, backup::validate),
        Service::checked::<link::LinkFileConfig>("link", "fcp-link", true, link::validate_config)
            .with_node_file_check(link::validate_node_file),
        Service::of::<sbc::SbcDeployConfig>("sbc", "fcp-sbc", true),
        Service::checked::<call_manager::CallManagerConfig>(
            "call-manager",
            "fcp-call-manager",
            true,
            call_manager::validate_config,
        )
        .with_node_file_check(call_manager::validate_node_file),
        Service::checked::<conference::ConferenceServerConfig>(
            "conference",
            "fcp-conference-server",
            true,
            conference::validate_config,
        )
        .with_node_file_check(conference::validate_node_file),
        Service::checked::<ivr::IvrConfig>("ivr", "fcp-ivr", true, ivr::validate_config)
            .with_node_file_check(ivr::validate_node_file),
        Service::checked::<voicemail::VoicemailServerConfig>(
            "voicemail",
            "fcp-voicemail-server",
            true,
            voicemail::validate_config,
        )
        .with_node_file_check(voicemail::validate_node_file),
        Service::checked::<media_server::MediaServerConfig>(
            "media",
            "fcp-media-server",
            true,
            media_server::validate_config,
        )
        .with_node_file_check(media_server::validate_node_file),
        Service::checked::<webrtc_gateway::GatewayConfig>(
            "webrtc-gateway",
            "fcp-webrtc-gateway",
            true,
            webrtc_gateway::validate_config,
        )
        .with_node_file_check(webrtc_gateway::validate_node_file),
        Service::checked::<tts::TtsServerConfig>(
            "tts",
            "fcp-tts-server",
            true,
            tts::validate_runtime_config,
        )
        .with_node_file_check(tts::validate_node_file),
        Service::checked::<presence::PresenceServerConfig>(
            "presence",
            "fcp-presence-server",
            true,
            presence::validate_config,
        )
        .with_node_file_check(presence::validate_node_file),
        Service::checked::<admin::AdminConfig>("admin", "fcp-admin", true, admin::validate_config)
            .with_node_file_check(admin::validate_node_file),
        Service::checked::<events::EventsConfig>(
            "events",
            "fcp-events-server",
            true,
            events::validate_config,
        )
        .with_node_file_check(events::validate_node_file),
    ]
}

/// The service of this kind.
pub fn service(kind: &str) -> Option<Service> {
    services().into_iter().find(|s| s.kind == kind)
}

/// Read a service's file as [`fcp_core::config::parse_toml`] does, and warn
/// of each key it sets that is never read: accepted for this release,
/// refused in the next (Q11).
pub fn parse_file<T: serde::de::DeserializeOwned>(kind: &str, text: &str) -> anyhow::Result<T> {
    let parsed = fcp_core::config::parse_toml(text)?;
    if let (Some(service), Ok(raw)) = (service(kind), toml::from_str::<toml::Value>(text)) {
        if let Ok(raw) = serde_json::to_value(raw) {
            for (key, why) in catalog::unused_keys_set(&service, &raw) {
                let line = format!(
                    "{kind}: `{key}` is never read ({why}); it is accepted for this \
                     release and refused in the next: remove it from the file"
                );
                // A file is read before the log is set up, by most binaries.
                if tracing::dispatcher::has_been_set() {
                    tracing::warn!(key = %key, "{line}");
                } else {
                    eprintln!("WARN {line}");
                }
            }
        }
    }
    Ok(parsed)
}

/// The file a binary reads, and its text: `config_path` (its `--config`)
/// when given, else `default_name` in the working directory when there is
/// one, else none (the defaults, and whatever the admin delivers).
pub fn read_file(
    config_path: Option<&std::path::Path>,
    default_name: &str,
) -> anyhow::Result<(Option<std::path::PathBuf>, Option<String>)> {
    use anyhow::Context;
    let path = match config_path {
        Some(p) => Some(p.to_path_buf()),
        None => {
            let default_path = std::path::Path::new(default_name);
            default_path.exists().then(|| default_path.to_path_buf())
        }
    };
    let Some(path) = path else {
        tracing::info!("No configuration file found, using defaults");
        return Ok((None, None));
    };
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;
    tracing::info!("Configuration read from {}", path.display());
    Ok((Some(path), Some(text)))
}
