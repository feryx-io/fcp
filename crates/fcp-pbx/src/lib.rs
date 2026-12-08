//! PBX feature library for the Ferrous Communications Platform.
//!
//! This crate is a **decision library** — it returns routing instructions and
//! metadata but never touches SIP messages directly. The SipMessageHandler
//! queries it ("is this a feature code?", "is this a hunt group?") and then
//! executes the actual SIP operations itself.
//!
//! # Features
//!
//! - **Feature codes**: Star-code parsing (`*8` pickup, `*70` park, etc.)
//! - **Hunt groups**: Ring strategy resolution (simultaneous, sequential, round-robin, random)
//! - **Call parking**: Orbit management with automatic timeout
//! - **Pickup groups**: Extension-to-group mapping for call pickup
//! - **Intercom**: Auto-answer header generation
//! - **CMC/FAC**: Client Matter Code and Forced Authorization Code validation

pub mod codes;
pub mod config;
pub mod error;
pub mod feature_codes;
pub mod hunt_group;
pub mod intercom;
pub mod parking;
pub mod pickup;
pub mod record;

pub use codes::AuthorizationRequirement;
pub use config::PbxConfig;
pub use error::PbxError;
pub use feature_codes::{CallingCode, FeatureCodeAction};
pub use hunt_group::{HuntGroup, HuntGroupPlan};
pub use intercom::{IntercomMode, IntercomParams};
pub use parking::{ParkedCall, ParkingManager};
pub use pickup::PickupGroups;

use fcp_b2bua_core::call::{CallId, CallState};
use fcp_b2bua_core::CallManager;
use std::collections::HashMap;
use std::sync::Arc;
use tracing::debug;

/// Central PBX handler that coordinates all PBX features.
///
/// Created once from configuration and shared (via `Arc`) across all
/// call-handling tasks. Thread-safe and lock-free for hot-path operations.
pub struct PbxHandler {
    config: PbxConfig,
    /// The feature codes, live (`set_feature_codes`,
    /// `docs/CONFIGURATION_IN_DATABASE.md` C5).
    feature_codes: std::sync::RwLock<config::FeatureCodeConfig>,
    /// Hunt groups by tenant and number, live (`set_groups`,
    /// `docs/CONFIGURATION_IN_DATABASE.md` C9c).
    hunt_groups: std::sync::RwLock<HashMap<(fcp_core::TenantId, String), Arc<HuntGroup>>>,
    /// Pickup groups by tenant, live.
    pickup_groups: std::sync::RwLock<HashMap<fcp_core::TenantId, Arc<PickupGroups>>>,
    parking_manager: ParkingManager,
}

/// The groups a node runs: hunt groups by tenant and number, pickup groups
/// by tenant and name.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    pub hunt: Vec<(fcp_core::TenantId, String, config::HuntGroupConfig)>,
    pub pickup: Vec<(fcp_core::TenantId, String, config::PickupGroupConfig)>,
}

impl Groups {
    /// A file's groups: a hunt group in its own `tenant` or
    /// `default_tenant`, every pickup group in `default_tenant`.
    pub fn from_file(config: &PbxConfig, default_tenant: fcp_core::TenantId) -> Self {
        Self {
            hunt: config
                .hunt_groups
                .iter()
                .map(|(ext, g)| (g.tenant_or(default_tenant), ext.clone(), g.clone()))
                .collect(),
            pickup: config
                .pickup_groups
                .iter()
                .map(|(name, g)| (default_tenant, name.clone(), g.clone()))
                .collect(),
        }
    }
}

impl PbxHandler {
    /// Create a new PBX handler from configuration, its file's groups in
    /// the nil tenant.
    pub fn new(config: PbxConfig) -> Self {
        Self::with_default_tenant(config, fcp_core::TenantId::nil())
    }

    /// A PBX handler whose file groups without a tenant serve
    /// `default_tenant`.
    pub fn with_default_tenant(config: PbxConfig, default_tenant: fcp_core::TenantId) -> Self {
        let parking_manager = ParkingManager::new(config.parking.clone());
        let handler = Self {
            feature_codes: std::sync::RwLock::new(config.feature_codes.clone()),
            hunt_groups: Default::default(),
            pickup_groups: Default::default(),
            parking_manager,
            config,
        };
        handler.set_groups(Groups::from_file(&handler.config, default_tenant));
        handler
    }

    /// Run `groups` from now on. A hunt group whose configuration is
    /// unchanged keeps its round-robin place.
    pub fn set_groups(&self, groups: Groups) {
        let mut hunt = self.hunt_groups.write().unwrap_or_else(|e| e.into_inner());
        let mut next = HashMap::with_capacity(groups.hunt.len());
        for (tenant, ext, config) in groups.hunt {
            let key = (tenant, ext.clone());
            let group = match hunt.get(&key) {
                Some(g) if g.config == config => Arc::clone(g),
                _ => Arc::new(HuntGroup::new(ext, config)),
            };
            next.insert(key, group);
        }
        *hunt = next;
        drop(hunt);
        let mut by_tenant: HashMap<fcp_core::TenantId, HashMap<String, config::PickupGroupConfig>> =
            HashMap::new();
        for (tenant, name, config) in groups.pickup {
            by_tenant.entry(tenant).or_default().insert(name, config);
        }
        *self
            .pickup_groups
            .write()
            .unwrap_or_else(|e| e.into_inner()) = by_tenant
            .into_iter()
            .map(|(t, g)| (t, Arc::new(PickupGroups::from_config(&g))))
            .collect();
    }

    /// How many hunt and pickup groups run.
    pub fn group_counts(&self) -> (usize, usize) {
        let hunt = self
            .hunt_groups
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        let pickup = self
            .pickup_groups
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|g| g.len())
            .sum();
        (hunt, pickup)
    }

    /// Parse a dialed string to see if it matches a configured feature code.
    pub fn parse_feature_code(&self, dialed: &str) -> Option<FeatureCodeAction> {
        let codes = self.feature_codes.read().unwrap_or_else(|e| e.into_inner());
        feature_codes::parse(dialed, &codes)
    }

    /// Change the feature codes, for the numbers dialed from now on.
    pub fn set_feature_codes(&self, codes: config::FeatureCodeConfig) {
        *self
            .feature_codes
            .write()
            .unwrap_or_else(|e| e.into_inner()) = codes;
    }

    /// Resolve a hunt group for the given extension, dialed by a caller of
    /// `tenant`: another tenant's group of that number is not theirs.
    ///
    /// Returns `None` if the extension is not this tenant's hunt group.
    pub fn resolve_hunt_group(
        &self,
        tenant: &fcp_core::TenantId,
        extension: &str,
    ) -> Option<HuntGroupPlan> {
        let group = self
            .hunt_groups
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(*tenant, extension.to_string()))
            .cloned()?;
        Some(group.resolve())
    }

    /// Take a parked call out of the tenant's slot on this node.
    pub fn retrieve_parked_call(
        &self,
        tenant_id: &fcp_core::TenantId,
        slot: &str,
    ) -> Result<ParkedCall, PbxError> {
        self.parking_manager.retrieve(tenant_id, slot)
    }

    /// Check whether a destination requires CMC, FAC, or both.
    pub fn check_authorization_required(&self, destination: &str) -> AuthorizationRequirement {
        codes::check_required(destination, &self.config.cmc, &self.config.fac)
    }

    /// Validate a Forced Authorization Code.
    pub fn validate_fac(&self, code: &str) -> bool {
        codes::validate_fac(code, &self.config.fac)
    }

    /// Validate a Client Matter Code.
    pub fn validate_cmc(&self, code: &str) -> bool {
        codes::validate_cmc(code, &self.config.cmc)
    }

    /// Find a ringing call targeting any member of the caller's pickup group.
    ///
    /// Returns the `CallId` of the first ringing call found, or `None`.
    pub fn find_ringing_in_group(
        &self,
        tenant: &fcp_core::TenantId,
        caller_extension: &str,
        call_manager: &CallManager,
    ) -> Option<CallId> {
        let groups = self
            .pickup_groups
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(tenant)
            .cloned()?;
        let group_members = groups.group_members_for(caller_extension)?;

        debug!(
            caller = caller_extension,
            group_size = group_members.len(),
            "Searching for ringing call in pickup group"
        );

        let active = call_manager.active_calls();
        for call in &active {
            if call.state != CallState::Proceeding || call.tenant_id != *tenant {
                continue;
            }
            // Check if the B-leg targets a group member
            if let Some(callee) = call.callee() {
                let callee_user = extract_user_part(callee);
                if group_members.iter().any(|m| m == callee_user) {
                    debug!(
                        call_id = %call.id,
                        callee = callee_user,
                        "Found ringing call for pickup"
                    );
                    return Some(call.id);
                }
            }
        }

        None
    }

    /// Find a ringing call targeting a specific extension (directed pickup).
    pub fn find_ringing_for_extension(
        &self,
        target_extension: &str,
        call_manager: &CallManager,
    ) -> Option<CallId> {
        let active = call_manager.active_calls();
        for call in &active {
            if call.state != CallState::Proceeding {
                continue;
            }
            if let Some(callee) = call.callee() {
                let callee_user = extract_user_part(callee);
                if callee_user == target_extension {
                    return Some(call.id);
                }
            }
        }
        None
    }

    /// Build intercom parameters for a target extension.
    pub fn build_intercom_params(
        &self,
        target_extension: &str,
        mode: IntercomMode,
    ) -> IntercomParams {
        intercom::build_intercom_params(target_extension, mode)
    }

    /// Access the parking manager directly (e.g., for the timeout sweep task).
    pub fn parking_manager(&self) -> &ParkingManager {
        &self.parking_manager
    }

    /// Whether PBX features are enabled.
    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }
}

/// Extract the user-part from a SIP URI, name-addr, or raw extension string.
///
/// Handles:
/// - `"Alice" <sip:1001@host>` → `1001`
/// - `<sip:1001@host>` → `1001`
/// - `sip:1001@host` → `1001`
/// - `1001` → `1001`
fn extract_user_part(input: &str) -> &str {
    let input = input.trim();

    // Handle name-addr: find the URI inside angle brackets
    let uri = if let Some(start) = input.find('<') {
        if let Some(end) = input.find('>') {
            &input[start + 1..end]
        } else {
            input
        }
    } else {
        input
    };

    // Strip scheme
    let without_scheme = uri
        .strip_prefix("sip:")
        .or_else(|| uri.strip_prefix("sips:"))
        .unwrap_or(uri);

    // Take user part before '@'
    without_scheme.split('@').next().unwrap_or(without_scheme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::*;
    use std::collections::HashMap;

    fn test_config() -> PbxConfig {
        let mut hunt_groups = HashMap::new();
        hunt_groups.insert(
            "5000".to_string(),
            HuntGroupConfig {
                name: "Sales".to_string(),
                tenant: None,
                strategy: RingStrategy::Simultaneous,
                members: vec!["1001".to_string(), "1002".to_string()],
                ring_timeout: 20,
                total_timeout: 30,
                no_answer_destination: None,
                skip_busy: false,
            },
        );

        let mut pickup_groups = HashMap::new();
        pickup_groups.insert(
            "floor1".to_string(),
            PickupGroupConfig {
                members: vec!["1001".to_string(), "1002".to_string()],
            },
        );

        let feature_codes = FeatureCodeConfig {
            group_pickup: "*8".to_string(),
            directed_pickup: "*9".to_string(),
            intercom_oneway: "*80".to_string(),
            intercom_twoway: "*81".to_string(),
            ..Default::default()
        };

        PbxConfig {
            enabled: true,
            feature_codes,
            hunt_groups,
            parking: ParkingConfig {
                enabled: true,
                orbit_start: 701,
                orbit_end: 703,
                timeout_seconds: 60,
            },
            pickup_groups,
            cmc: CmcConfig::default(),
            fac: FacConfig::default(),
            ..Default::default()
        }
    }

    #[test]
    fn test_pbx_handler_feature_codes() {
        let handler = PbxHandler::new(test_config());
        assert_eq!(
            handler.parse_feature_code("*8"),
            Some(FeatureCodeAction::GroupPickup)
        );
        assert_eq!(
            handler.parse_feature_code("*70"),
            Some(FeatureCodeAction::ParkCall)
        );
        assert_eq!(handler.parse_feature_code("1001"), None);
    }

    #[test]
    fn test_pbx_handler_hunt_group() {
        let handler = PbxHandler::new(test_config());
        let plan = handler.resolve_hunt_group(&fcp_core::TenantId::nil(), "5000");
        assert!(plan.is_some());
        let plan = plan.unwrap();
        assert_eq!(plan.ring_phases.len(), 1);
        assert!(plan.ring_phases[0].simultaneous);

        assert!(handler
            .resolve_hunt_group(&fcp_core::TenantId::nil(), "9999")
            .is_none());
        // Another tenant's caller does not reach the default tenant's group.
        assert!(handler
            .resolve_hunt_group(&fcp_core::TenantId::new(), "5000")
            .is_none());
    }

    #[test]
    fn test_pbx_handler_parking() {
        let handler = PbxHandler::new(test_config());
        let call_id = CallId::new();
        let tenant = fcp_core::TenantId::nil();

        let lot = handler.parking_manager().node_lot(tenant);
        let slot = handler
            .parking_manager()
            .park_in(&lot, call_id, "1001".to_string())
            .unwrap();
        assert_eq!(slot, "701");

        let parked = handler.retrieve_parked_call(&tenant, "701").unwrap();
        assert_eq!(parked.call_id, call_id);
    }

    #[test]
    fn test_extract_user_part() {
        assert_eq!(extract_user_part("sip:1001@10.0.0.1"), "1001");
        assert_eq!(extract_user_part("<sip:1001@10.0.0.1>"), "1001");
        assert_eq!(extract_user_part("1001"), "1001");
        assert_eq!(extract_user_part("\"Alice\" <sip:1001@10.0.0.1>"), "1001");
    }
}
