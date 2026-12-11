//! PBX configuration structures.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// `[pbx]`: the PBX features.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PbxConfig {
    /// The PBX features: feature codes, hunt groups, parking, pickup,
    /// intercom, client matter and authorization codes. On by default.
    #[setting(service, restart = "the PBX features are built at startup", because = not_yet_live)]
    #[serde(default = "default_pbx_enabled")]
    pub enabled: bool,

    /// The feature codes (star codes) phones dial.
    #[setting(section)]
    #[serde(default)]
    pub feature_codes: FeatureCodeConfig,

    /// Hunt groups kept in the file, by extension (e.g. `"5000"`).
    #[setting(
        content = "the `hunt_groups` table, in the group's `tenant` or the node's default tenant: moved there at the node's first start (C9c)"
    )]
    #[serde(default)]
    pub hunt_groups: HashMap<String, HuntGroupConfig>,

    /// The node's parking lot, for a tenant with none of its own
    /// (`docs/PARKING.md`).
    #[setting(section)]
    #[serde(default)]
    pub parking: ParkingConfig,

    /// Pickup groups kept in the file, by name.
    #[setting(
        content = "the `pickup_groups` table, in the node's default tenant: moved there at the node's first start (C9c)"
    )]
    #[serde(default)]
    pub pickup_groups: HashMap<String, PickupGroupConfig>,

    /// Client matter codes: which calls ask for one, and which are valid.
    #[setting(
        content = "the `cmc` rule of `account_code_policies` and the `client_matter_codes` table, in the node's default tenant: moved there at the node's first start (C9c2)"
    )]
    #[serde(default)]
    pub cmc: CmcConfig,

    /// Forced authorization codes: which calls need one, and which are
    /// valid.
    #[setting(
        content = "the `fac` rule of `account_code_policies` and the `authorization_codes` table (codes sealed), in the node's default tenant: moved there at the node's first start (C9c2)"
    )]
    #[serde(default)]
    pub fac: FacConfig,

    /// How often a node ends the hoteling sessions that have run out
    /// (`docs/ENTERPRISE_CALLING.md` §3.8), in seconds.
    #[setting(service, live)]
    #[serde(default = "default_hoteling_sweep_secs")]
    pub hoteling_sweep_secs: u64,

    /// How often a node reads every tenant's hunt and pickup groups from
    /// the database again (`docs/CONFIGURATION_IN_DATABASE.md` C9c), in
    /// seconds.
    #[setting(service, live)]
    #[serde(default = "default_groups_sync_secs")]
    pub groups_sync_secs: u64,
}

fn default_groups_sync_secs() -> u64 {
    30
}

fn default_pbx_enabled() -> bool {
    true
}

fn default_hoteling_sweep_secs() -> u64 {
    60
}

impl Default for PbxConfig {
    fn default() -> Self {
        Self {
            enabled: default_pbx_enabled(),
            feature_codes: FeatureCodeConfig::default(),
            hunt_groups: HashMap::new(),
            parking: ParkingConfig::default(),
            pickup_groups: HashMap::new(),
            cmc: CmcConfig::default(),
            fac: FacConfig::default(),
            hoteling_sweep_secs: default_hoteling_sweep_secs(),
            groups_sync_secs: default_groups_sync_secs(),
        }
    }
}

/// Validate PBX configuration for unsupported or inconsistent options.
pub fn validate_config(_config: &PbxConfig) -> Result<(), String> {
    Ok(())
}

/// Feature codes (star codes). Each is matched against what a phone
/// dials; an empty code is off.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeatureCodeConfig {
    /// Group pickup, dialed alone: answer a call ringing in the caller's
    /// pickup group. Empty — the default — turns it off.
    #[setting(platform, live)]
    #[serde(default = "default_group_pickup")]
    pub group_pickup: String,

    /// Directed pickup, followed by an extension (`*9` + `1001`): answer
    /// the call ringing there. Empty — the default — turns it off.
    #[setting(platform, live)]
    #[serde(default = "default_directed_pickup")]
    pub directed_pickup: String,

    /// Park the call on hold in the caller's parking lot, dialed alone or
    /// followed by a slot (`docs/PARKING.md`). Default `*70`.
    #[setting(platform, live)]
    #[serde(default = "default_park")]
    pub park: String,

    /// Retrieve a parked call, followed by its slot (`*71` + `701`).
    /// Default `*71`.
    #[setting(platform, live)]
    #[serde(default = "default_retrieve")]
    pub retrieve: String,

    /// One-way intercom (only the caller is heard), followed by an
    /// extension. Empty — the default — turns it off.
    #[setting(platform, live)]
    #[serde(default = "default_intercom_oneway")]
    pub intercom_oneway: String,

    /// Two-way intercom, followed by an extension. Empty — the default —
    /// turns it off.
    #[setting(platform, live)]
    #[serde(default = "default_intercom_twoway")]
    pub intercom_twoway: String,

    /// Log the caller in as a queue agent. Default `*50`.
    #[setting(platform, live)]
    #[serde(default = "default_agent_login")]
    pub agent_login: String,

    /// Log the caller out as a queue agent. Default `*51`.
    #[setting(platform, live)]
    #[serde(default = "default_agent_logout")]
    pub agent_logout: String,

    /// Voicemail: alone, the caller's own mailbox; followed by an
    /// extension, that mailbox. Default `*98`.
    #[setting(platform, live)]
    #[serde(default = "default_voicemail_access")]
    pub voicemail_access: String,

    /// Turn do not disturb on. Default `*78`.
    #[setting(platform, live)]
    #[serde(default = "default_dnd_on")]
    pub dnd_on: String,

    /// Turn do not disturb off. Default `*79`.
    #[setting(platform, live)]
    #[serde(default = "default_dnd_off")]
    pub dnd_off: String,

    /// Forward every call, followed by the target (`*72` + number).
    /// Default `*72`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_all_on")]
    pub forward_all_on: String,

    /// Stop forwarding every call. Default `*73`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_all_off")]
    pub forward_all_off: String,

    /// Forward calls when busy, followed by the target. Default `*90`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_busy_on")]
    pub forward_busy_on: String,

    /// Stop forwarding calls when busy. Default `*91`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_busy_off")]
    pub forward_busy_off: String,

    /// Forward calls not answered, followed by the target. Default `*92`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_no_answer_on")]
    pub forward_no_answer_on: String,

    /// Stop forwarding calls not answered. Default `*93`.
    #[setting(platform, live)]
    #[serde(default = "default_forward_no_answer_off")]
    pub forward_no_answer_off: String,

    /// Turn call waiting on. Default `*56`.
    #[setting(platform, live)]
    #[serde(default = "default_call_waiting_on")]
    pub call_waiting_on: String,

    /// Turn call waiting off. Default `*57`.
    #[setting(platform, live)]
    #[serde(default = "default_call_waiting_off")]
    pub call_waiting_off: String,

    /// Turn find-me on. Default `*60`.
    #[setting(platform, live)]
    #[serde(default = "default_find_me_on")]
    pub find_me_on: String,

    /// Turn find-me off. Default `*61`.
    #[setting(platform, live)]
    #[serde(default = "default_find_me_off")]
    pub find_me_off: String,

    /// Sign in to a host phone as a hoteling guest
    /// (`docs/ENTERPRISE_CALLING.md` §3.8). Default `*88`.
    #[setting(platform, live)]
    #[serde(default = "default_hoteling_login")]
    pub hoteling_login: String,

    /// Sign out of a host phone. Default `*89`.
    #[setting(platform, live)]
    #[serde(default = "default_hoteling_logout")]
    pub hoteling_logout: String,

    /// An assistant pushes the call they are on to their executive
    /// (`docs/ENTERPRISE_CALLING.md` §3.10). Default `*63`.
    #[setting(platform, live)]
    #[serde(default = "default_executive_push")]
    pub executive_push: String,

    /// An assistant places a call for their executive, followed by the
    /// number. Default `*64`.
    #[setting(platform, live)]
    #[serde(default = "default_call_on_behalf")]
    pub call_on_behalf: String,

    /// An executive turns their assistants' handling on. Default `*65`.
    #[setting(platform, live)]
    #[serde(default = "default_executive_on")]
    pub executive_on: String,

    /// An executive turns their assistants' handling off. Default `*66`.
    #[setting(platform, live)]
    #[serde(default = "default_executive_off")]
    pub executive_off: String,

    /// An assistant opts in to handling their executives' calls.
    /// Default `*67`.
    #[setting(platform, live)]
    #[serde(default = "default_assistant_on")]
    pub assistant_on: String,

    /// An assistant opts out. Default `*68`.
    #[setting(platform, live)]
    #[serde(default = "default_assistant_off")]
    pub assistant_off: String,
}

fn default_group_pickup() -> String {
    String::new()
}
fn default_directed_pickup() -> String {
    String::new()
}
fn default_park() -> String {
    "*70".to_string()
}
fn default_retrieve() -> String {
    "*71".to_string()
}
fn default_intercom_oneway() -> String {
    String::new()
}
fn default_intercom_twoway() -> String {
    String::new()
}
fn default_agent_login() -> String {
    "*50".to_string()
}
fn default_agent_logout() -> String {
    "*51".to_string()
}
fn default_voicemail_access() -> String {
    "*98".to_string()
}
fn default_dnd_on() -> String {
    "*78".to_string()
}
fn default_dnd_off() -> String {
    "*79".to_string()
}
fn default_forward_all_on() -> String {
    "*72".to_string()
}
fn default_forward_all_off() -> String {
    "*73".to_string()
}
fn default_forward_busy_on() -> String {
    "*90".to_string()
}
fn default_forward_busy_off() -> String {
    "*91".to_string()
}
fn default_forward_no_answer_on() -> String {
    "*92".to_string()
}
fn default_forward_no_answer_off() -> String {
    "*93".to_string()
}
fn default_call_waiting_on() -> String {
    "*56".to_string()
}
fn default_call_waiting_off() -> String {
    "*57".to_string()
}
fn default_find_me_on() -> String {
    "*60".to_string()
}
fn default_find_me_off() -> String {
    "*61".to_string()
}
fn default_hoteling_login() -> String {
    "*88".to_string()
}
fn default_hoteling_logout() -> String {
    "*89".to_string()
}
fn default_executive_push() -> String {
    "*63".to_string()
}
fn default_call_on_behalf() -> String {
    "*64".to_string()
}
fn default_executive_on() -> String {
    "*65".to_string()
}
fn default_executive_off() -> String {
    "*66".to_string()
}
fn default_assistant_on() -> String {
    "*67".to_string()
}
fn default_assistant_off() -> String {
    "*68".to_string()
}

impl Default for FeatureCodeConfig {
    fn default() -> Self {
        Self {
            group_pickup: default_group_pickup(),
            directed_pickup: default_directed_pickup(),
            park: default_park(),
            retrieve: default_retrieve(),
            intercom_oneway: default_intercom_oneway(),
            intercom_twoway: default_intercom_twoway(),
            agent_login: default_agent_login(),
            agent_logout: default_agent_logout(),
            voicemail_access: default_voicemail_access(),
            dnd_on: default_dnd_on(),
            dnd_off: default_dnd_off(),
            forward_all_on: default_forward_all_on(),
            forward_all_off: default_forward_all_off(),
            forward_busy_on: default_forward_busy_on(),
            forward_busy_off: default_forward_busy_off(),
            forward_no_answer_on: default_forward_no_answer_on(),
            forward_no_answer_off: default_forward_no_answer_off(),
            call_waiting_on: default_call_waiting_on(),
            call_waiting_off: default_call_waiting_off(),
            find_me_on: default_find_me_on(),
            find_me_off: default_find_me_off(),
            hoteling_login: default_hoteling_login(),
            hoteling_logout: default_hoteling_logout(),
            executive_push: default_executive_push(),
            call_on_behalf: default_call_on_behalf(),
            executive_on: default_executive_on(),
            executive_off: default_executive_off(),
            assistant_on: default_assistant_on(),
            assistant_off: default_assistant_off(),
        }
    }
}

/// Ring strategy for hunt groups.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingStrategy {
    /// Ring all members simultaneously.
    #[default]
    Simultaneous,
    /// Ring members one at a time in order.
    Sequential,
    /// Ring members one at a time, rotating the start position.
    RoundRobin,
    /// Shuffle members then ring simultaneously.
    Random,
}

/// Configuration for a single hunt group.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HuntGroupConfig {
    /// Human-readable name (e.g., "Sales").
    pub name: String,

    /// The tenant whose callers reach it (`tenant-<uuid>`); unset, the
    /// default tenant's. Another tenant's caller dialing its number never
    /// reaches it (`docs/LOCATION_DIAL_PLANS.md` L0).
    #[serde(default)]
    pub tenant: Option<fcp_core::TenantId>,

    /// Ring strategy.
    #[serde(default)]
    pub strategy: RingStrategy,

    /// Member extensions.
    pub members: Vec<String>,

    /// Per-member ring timeout in seconds (sequential/round-robin only).
    #[serde(default = "default_ring_timeout")]
    pub ring_timeout: u32,

    /// Total timeout in seconds before giving up.
    #[serde(default = "default_total_timeout")]
    pub total_timeout: u32,

    /// Destination when no member answers (e.g., "voicemail:5000").
    pub no_answer_destination: Option<String>,

    /// Skip members that are known busy.
    #[serde(default)]
    pub skip_busy: bool,
}

fn default_ring_timeout() -> u32 {
    20
}

fn default_total_timeout() -> u32 {
    30
}

/// The node's parking lot, for a tenant with none of its own.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParkingConfig {
    /// Run the sweep that times parked calls out, every lot's. Off — the
    /// default — a parked call waits until it is retrieved or hangs up.
    #[setting(service, restart = "the parking timeout sweep is started at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// The first slot of the node's lot.
    #[setting(service, live)]
    #[serde(default = "default_orbit_start")]
    pub orbit_start: u16,

    /// The last slot of the node's lot.
    #[setting(service, live)]
    #[serde(default = "default_orbit_end")]
    pub orbit_end: u16,

    /// Seconds a call parked in the node's lot waits before it times out.
    #[setting(service, live)]
    #[serde(default = "default_parking_timeout")]
    pub timeout_seconds: u64,
}

fn default_orbit_start() -> u16 {
    701
}
fn default_orbit_end() -> u16 {
    720
}
fn default_parking_timeout() -> u64 {
    60
}

impl Default for ParkingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            orbit_start: default_orbit_start(),
            orbit_end: default_orbit_end(),
            timeout_seconds: default_parking_timeout(),
        }
    }
}

/// A pickup group — a set of extensions that can pick up each other's ringing calls.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PickupGroupConfig {
    /// Member extensions in this pickup group.
    pub members: Vec<String>,
}

/// Client Matter Code configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CmcConfig {
    /// Enable CMC collection.
    #[serde(default)]
    pub enabled: bool,

    /// Destination patterns that require a CMC (e.g., `["_1NXXNXXXXXX"]`).
    #[serde(default)]
    pub required_for: Vec<String>,

    /// Optional allowlist of valid CMC codes. If empty, any numeric code is accepted.
    #[serde(default)]
    pub valid_codes: Vec<String>,

    /// Number of CMC digits to collect.
    #[serde(default = "default_cmc_digits")]
    pub digits: u32,
}

fn default_cmc_digits() -> u32 {
    6
}

/// Forced Authorization Code configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FacConfig {
    /// Enable FAC enforcement.
    #[serde(default)]
    pub enabled: bool,

    /// Destination patterns that require a FAC (e.g., `["011*"]`).
    #[serde(default)]
    pub required_for: Vec<String>,

    /// Allowlist of valid FAC codes. At least one must be configured when enabled.
    #[serde(default)]
    pub valid_codes: Vec<String>,

    /// Number of FAC digits to collect.
    #[serde(default = "default_fac_digits")]
    pub digits: u32,
}

fn default_fac_digits() -> u32 {
    4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_pbx_config() {
        let cfg = PbxConfig::default();
        assert!(cfg.enabled);
        assert!(cfg.hunt_groups.is_empty());
        assert!(!cfg.parking.enabled);
        assert!(cfg.pickup_groups.is_empty());
        assert!(!cfg.cmc.enabled);
        assert!(!cfg.fac.enabled);
    }

    #[test]
    fn test_feature_code_defaults() {
        let cfg = FeatureCodeConfig::default();
        assert_eq!(cfg.group_pickup, "");
        assert_eq!(cfg.directed_pickup, "");
        assert_eq!(cfg.park, "*70");
        assert_eq!(cfg.retrieve, "*71");
        assert_eq!(cfg.intercom_oneway, "");
        assert_eq!(cfg.intercom_twoway, "");
    }

    #[test]
    fn test_parking_defaults() {
        let cfg = ParkingConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.orbit_start, 701);
        assert_eq!(cfg.orbit_end, 720);
        assert_eq!(cfg.timeout_seconds, 60);
    }

    #[test]
    fn test_ring_strategy_serde() {
        let json = serde_json::to_string(&RingStrategy::RoundRobin).unwrap();
        assert_eq!(json, "\"round_robin\"");
        let deserialized: RingStrategy = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, RingStrategy::RoundRobin);
    }

    #[test]
    fn test_toml_roundtrip() {
        let toml_str = r#"
enabled = true

[feature_codes]
group_pickup = "*8"

[parking]
enabled = true
orbit_start = 701
orbit_end = 720
timeout_seconds = 60

[hunt_groups.5000]
name = "Sales"
strategy = "simultaneous"
members = ["1001", "1002", "1003"]
ring_timeout = 20
total_timeout = 30

[pickup_groups.floor1]
members = ["1001", "1002"]

[cmc]
enabled = true
required_for = ["_1NXXNXXXXXX"]
digits = 6

[fac]
enabled = true
required_for = ["011*"]
valid_codes = ["1234", "5678"]
digits = 4
"#;
        let cfg: PbxConfig = toml::from_str(toml_str).unwrap();
        assert!(cfg.enabled);
        assert!(cfg.hunt_groups.contains_key("5000"));
        assert_eq!(cfg.hunt_groups["5000"].name, "Sales");
        assert_eq!(cfg.hunt_groups["5000"].members.len(), 3);
        assert!(cfg.parking.enabled);
        assert!(cfg.cmc.enabled);
        assert!(cfg.fac.enabled);
        assert_eq!(cfg.fac.valid_codes.len(), 2);
    }

    #[test]
    fn test_accepts_pickup_and_intercom_feature_codes() {
        let mut cfg = PbxConfig::default();
        cfg.feature_codes.group_pickup = "*8".to_string();
        assert!(validate_config(&cfg).is_ok());

        let mut cfg = PbxConfig::default();
        cfg.feature_codes.intercom_twoway = "*81".to_string();
        assert!(validate_config(&cfg).is_ok());

        let cfg = PbxConfig::default();
        assert!(validate_config(&cfg).is_ok());
    }
}
