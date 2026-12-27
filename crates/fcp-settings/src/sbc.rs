//! Configuration loading for fcp-sbc.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tracing::info;

/// The SBC's file: the node, its cluster membership, and the engine under
/// `[core]`.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbcDeployConfig {
    /// How this node names itself and how it leaves service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// Cluster membership: whether this node joins, its region and its
    /// heartbeat.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// The cluster's Redis: cluster membership, the service beacon that
    /// lists this node on the Services page, the sign-in security blocks
    /// shared across nodes, and the events the rest of the platform must
    /// hear from the SBC — its trunks' health and registrations, and its
    /// drain — for webhooks and SNMP traps. Unset, the node is neither a
    /// member nor listed, and those events stay in the SBC.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,

    /// The SBC engine, under `[core]` (see `fcp-sbc-local.toml` and
    /// `docs/SINGLE-NODE-SETUP.md`). Every field falls back to its default,
    /// so a partial file works.
    #[setting(section)]
    #[serde(default)]
    pub core: fcp_sbc_core::SbcConfig,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C6).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,

    /// The read-only SNMP agent (`docs/SNMP.md` §2.7).
    #[setting(section)]
    #[serde(default)]
    pub snmp_agent: crate::snmp_agent::SnmpAgentSection,
}

/// What this node calls itself, and how long it waits for the calls it is
/// carrying when it leaves service
/// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// This node's id: in cluster membership, in the drain's events, on
    /// the calls it carries and on the trunks it registers — one id, the
    /// same everywhere (`docs/DEPLOYMENT_GAPS.md` §1.2). `sbc-<uuid>`,
    /// fresh per run, when unset.
    #[setting(bootstrap, default = "sbc-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// Seconds a drain waits for the calls this node is carrying before it
    /// ends what is left with a BYE that says why. Zero — the default — is
    /// what the SBC always did: it stops where it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_node_id() -> String {
    format!("sbc-{}", uuid::Uuid::new_v4())
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            node_id: default_node_id(),
            drain_wait_secs: 0,
        }
    }
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `redis_url`, so placement, drain and
    /// the call managers see this node. Off by default; the service beacon
    /// is written whenever `redis_url` is set.
    #[setting(
        service,
        restart = "the membership's connection to the cluster's Redis is made at startup only when it is on (turned off, the node leaves at its next beat)", because = store
    )]
    #[serde(default)]
    pub enabled: bool,

    /// Deployment region this node advertises in cluster membership, e.g.
    /// `us-east`; falls back to the `FCP_REGION` environment variable.
    /// Placement prefers nodes in the caller's region. See
    /// `docs/MULTI_REGION.md`.
    #[setting(node, live)]
    #[serde(default)]
    pub region: Option<String>,

    /// Seconds between this node's membership heartbeats. Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_heartbeat_interval")]
    pub heartbeat_interval_secs: u64,

    /// Seconds a heartbeat stays valid: a node silent for longer is taken
    /// to be gone. Default: 15; keep it a few heartbeats long.
    #[setting(service, live)]
    #[serde(default = "default_heartbeat_ttl")]
    pub heartbeat_ttl_secs: u64,
}

fn default_heartbeat_interval() -> u64 {
    5
}
fn default_heartbeat_ttl() -> u64 {
    15
}

impl Default for ClusterSection {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            heartbeat_interval_secs: default_heartbeat_interval(),
            heartbeat_ttl_secs: default_heartbeat_ttl(),
        }
    }
}

/// Load SBC configuration from a TOML file or use defaults.
///
/// If no path is provided, tries `fcp-sbc.toml` in the current directory,
/// then falls back to `SbcDeployConfig::default()`.
pub fn load_config(config_path: Option<&Path>) -> Result<SbcDeployConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-sbc.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            SbcDeployConfig::default()
        }
    };

    Ok(config)
}

fn load_config_from_file(path: &Path) -> Result<SbcDeployConfig> {
    let contents = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: SbcDeployConfig = crate::parse_file("sbc", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}
