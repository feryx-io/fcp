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
pub mod markdown;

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

pub use catalog::{Apply, Scope, Service, Setting};
pub use fcp_settings_macros::section;

/// Every service in the catalog: every binary that reads a file of its own.
pub fn services() -> Vec<Service> {
    vec![
        Service::of::<registrar::RegistrarConfig>("registrar", "fcp-registrar", false),
        Service::of::<api_gateway::GatewayConfig>("api-gateway", "fcp-api-gateway", false),
        Service::of::<jobs::JobsConfig>("jobs", "fcp-jobs", false),
        Service::of::<backup::BackupConfig>("backup", "fcp-backup", false),
        Service::of::<link::LinkFileConfig>("link", "fcp-link", false),
        Service::of::<sbc::SbcDeployConfig>("sbc", "fcp-sbc", false),
        Service::of::<call_manager::CallManagerConfig>("call-manager", "fcp-call-manager", false),
        Service::of::<conference::ConferenceServerConfig>(
            "conference",
            "fcp-conference-server",
            false,
        ),
        Service::of::<ivr::IvrConfig>("ivr", "fcp-ivr", false),
        Service::of::<voicemail::VoicemailServerConfig>("voicemail", "fcp-voicemail-server", false),
        Service::of::<media_server::MediaServerConfig>("media", "fcp-media-server", false),
        Service::of::<webrtc_gateway::GatewayConfig>("webrtc-gateway", "fcp-webrtc-gateway", false),
        Service::of::<tts::TtsServerConfig>("tts", "fcp-tts-server", false),
        Service::of::<presence::PresenceServerConfig>("presence", "fcp-presence-server", false),
        Service::of::<admin::AdminConfig>("admin", "fcp-admin", false),
        Service::of::<events::EventsConfig>("events", "fcp-events-server", false),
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
