//! B2BUA session and unified configuration.
//!
//! Combines all B2BUA policy modules (topology hiding, media anchoring,
//! forking, transfer) into a single configuration struct, and provides
//! a lightweight session type that associates a config with a call.
//!
//! `B2buaConfig` is the single entry point for configuring a B2BUA instance.
//! `B2buaSession` is a config holder for a specific call — it does **not**
//! contain async actors or SIP message handling logic.

use serde::{Deserialize, Serialize};

use crate::call::CallId;
use crate::forking::ForkingConfig;
use crate::media_anchoring::MediaAnchoringConfig;

fn default_max_extension_digits() -> u8 {
    6
}
use crate::topology::TopologyHidingConfig;
use crate::transfer::TransferConfig;

/// RFC 4028 session timer enforcement configuration.
///
/// When enabled, the B2BUA forces session timers on all confirmed dialogs
/// even if neither endpoint negotiated them. The SBC acts as refresher and
/// periodically re-INVITEs/UPDATEs both legs.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SessionTimerConfig {
    /// Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`)
    /// even when neither side asked for them, so a call whose far end vanished
    /// is ended. Off in the plain defaults; on in the SBC's.
    #[setting(service, live = "calls")]
    #[serde(default)]
    pub enabled: bool,

    /// The session interval in seconds the node answers with when the caller
    /// asks for none or a longer one (90 to 86,400). Default: 1800.
    #[setting(service, live = "calls")]
    #[serde(default = "default_session_expires_secs")]
    pub session_expires_secs: u32,

    /// The shortest session interval accepted, in seconds (90 to 7200): a
    /// request asking for less is answered 422 with this as `Min-SE`. Default:
    /// 90.
    #[setting(service, live = "calls")]
    #[serde(default = "default_min_se_secs")]
    pub min_se_secs: u32,
}

fn default_session_expires_secs() -> u32 {
    1800
}

fn default_min_se_secs() -> u32 {
    90
}

impl Default for SessionTimerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            session_expires_secs: default_session_expires_secs(),
            min_se_secs: default_min_se_secs(),
        }
    }
}

impl SessionTimerConfig {
    /// Validate the session timer configuration.
    ///
    /// - `session_expires_secs` must be in 90..=86400
    /// - `min_se_secs` must be in 90..=7200
    /// - `session_expires_secs` must be >= `min_se_secs`
    pub fn validate(&self) -> Result<(), String> {
        if self.session_expires_secs < 90 || self.session_expires_secs > 86400 {
            return Err(format!(
                "session_expires_secs must be 90..=86400, got {}",
                self.session_expires_secs
            ));
        }
        if self.min_se_secs < 90 || self.min_se_secs > 7200 {
            return Err(format!(
                "min_se_secs must be 90..=7200, got {}",
                self.min_se_secs
            ));
        }
        if self.session_expires_secs < self.min_se_secs {
            return Err(format!(
                "session_expires_secs ({}) must be >= min_se_secs ({})",
                self.session_expires_secs, self.min_se_secs
            ));
        }
        Ok(())
    }
}

fn default_max_forwards() -> u8 {
    70
}

impl B2buaConfig {
    /// `max_forwards` leaves room for at least one hop: at 0 every leg the
    /// node starts would be refused 483 by the next.
    pub fn validate_max_forwards(&self) -> Result<(), String> {
        if self.max_forwards == 0 {
            return Err("b2bua.max_forwards must be at least 1".into());
        }
        Ok(())
    }
}

fn default_true() -> bool {
    true
}

/// Unified B2BUA configuration.
///
/// Aggregates all sub-configurations that control B2BUA behavior. Each
/// service type (SBC, PBX, Session Manager) customizes these via the
/// named constructors on each sub-config.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct B2buaConfig {
    /// What the B2BUA hides of the network behind it in the responses it
    /// relays.
    #[setting(section)]
    #[serde(default)]
    pub topology_hiding: TopologyHidingConfig,

    /// Whether media is relayed through this node.
    #[setting(section)]
    #[serde(default)]
    pub media_anchoring: MediaAnchoringConfig,

    /// How a call to several destinations rings them.
    #[setting(section)]
    #[serde(default)]
    pub forking: ForkingConfig,

    /// Which transfers (REFER) are allowed, how often, and whether the node
    /// carries them out itself.
    #[setting(section)]
    #[serde(default)]
    pub transfer: TransferConfig,

    /// The most Max-Forwards a leg this node starts carries (RFC 3261
    /// §8.1.1.6). A leg carries one fewer than its call arrived with, never
    /// more than this, and an INVITE that arrives with none left is answered
    /// 483 Too Many Hops, so a loop between nodes ends. At least 1;
    /// default 70.
    #[setting(service, live = "calls")]
    #[serde(default = "default_max_forwards")]
    pub max_forwards: u8,

    /// Whether to relay provisional (1xx) responses to the caller.
    #[setting(unused = "provisional responses are always relayed")]
    #[serde(default = "default_true")]
    pub relay_provisional_responses: bool,

    /// Whether to insert Record-Route headers.
    #[setting(unused = "Record-Route is added to a response whenever it lacks one")]
    #[serde(default = "default_true")]
    pub insert_record_route: bool,

    /// RFC 4028 session timers.
    #[setting(section)]
    #[serde(default)]
    pub session_timer: SessionTimerConfig,

    /// The longest dialed string, in digits, taken as an extension; a longer
    /// all-digit string is normalized to E.164 as a phone number. Default: 6.
    #[setting(service, live = "calls")]
    #[serde(default = "default_max_extension_digits")]
    pub max_extension_digits: u8,

    /// SIP URI of the voicemail server a call forwarded to voicemail is sent
    /// to, e.g. `sip:vm@voicemail.local`; only its host is used, with the
    /// mailbox as the user part. Unset, a call forwarded to voicemail cannot be
    /// placed.
    #[setting(platform, live, format = "uri")]
    #[serde(default)]
    pub voicemail_server_uri: Option<String>,

    /// SIP URI of the conference server a call to a meeting's room number is
    /// sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is
    /// reached only through cluster placement.
    #[setting(platform, live, format = "uri")]
    #[serde(default)]
    pub conference_server_uri: Option<String>,

    /// Participants one conference node hosts for a room before new joiners are
    /// placed on another node (cascaded mixing); read by the call manager with
    /// cluster membership. `0`, the default, keeps every room on one node.
    #[setting(service, live = "calls")]
    #[serde(default)]
    pub conference_node_capacity: usize,

    /// Percent of `conference_node_capacity` a webinar's stage node takes of
    /// its attendees before the rest go to edge nodes (`docs/WEBINARS.md`
    /// §2.7). Default: 50.
    #[setting(service, live = "calls")]
    #[serde(default = "default_webinar_stage_share")]
    pub conference_webinar_stage_share: u8,

    /// When a conference node drains, carry out the REFER it sends on a
    /// conference call: a new leg to the node it names, the caller re-INVITEd,
    /// the old leg dropped. Off, the REFER is refused 603 and the caller is
    /// hung up when the node finishes draining. On by default.
    #[setting(service, live = "calls")]
    #[serde(default = "default_true")]
    pub conference_migration: bool,

    /// The cloud's edge (its SBC) as a SIP URI, at a call manager of the
    /// cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a
    /// hybrid site serves is sent there. Unset, such a call is rung here, where
    /// nothing answers it.
    #[setting(platform, live, format = "uri")]
    #[serde(default)]
    pub cloud_edge_uri: Option<String>,
}

pub fn default_webinar_stage_share() -> u8 {
    50
}

impl Default for B2buaConfig {
    fn default() -> Self {
        Self {
            topology_hiding: TopologyHidingConfig::default(),
            media_anchoring: MediaAnchoringConfig::default(),
            forking: ForkingConfig::default(),
            transfer: TransferConfig::default(),
            max_forwards: 70,
            relay_provisional_responses: true,
            insert_record_route: true,
            session_timer: SessionTimerConfig::default(),
            max_extension_digits: default_max_extension_digits(),
            voicemail_server_uri: None,
            conference_server_uri: None,
            conference_node_capacity: 0,
            conference_webinar_stage_share: default_webinar_stage_share(),
            conference_migration: true,
            cloud_edge_uri: None,
        }
    }
}

/// A B2BUA session associated with a specific call.
///
/// This is a lightweight config holder — not an async actor. SIP message
/// handling remains in `handler.rs`; this struct captures the policy
/// configuration and minimal state for a call.
#[derive(Debug, Clone)]
pub struct B2buaSession {
    /// The call this session is associated with.
    pub call_id: CallId,

    /// Configuration for this session.
    pub config: B2buaConfig,

    /// Number of currently active B-legs.
    pub active_b_leg_count: usize,

    /// Whether the call has been established (200 OK exchanged).
    pub established: bool,
}

impl B2buaSession {
    /// Create a new session with default configuration.
    pub fn new(call_id: CallId) -> Self {
        Self {
            call_id,
            config: B2buaConfig::default(),
            active_b_leg_count: 0,
            established: false,
        }
    }

    /// Create a new session with custom configuration.
    pub fn with_config(call_id: CallId, config: B2buaConfig) -> Self {
        Self {
            call_id,
            config,
            active_b_leg_count: 0,
            established: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_b2bua_config_default() {
        let cfg = B2buaConfig::default();
        assert_eq!(cfg.max_forwards, 70);
        assert!(cfg.relay_provisional_responses);
        assert!(cfg.insert_record_route);
        // Sub-configs should also be at their defaults
        assert_eq!(cfg.topology_hiding, TopologyHidingConfig::default());
        assert_eq!(cfg.media_anchoring, MediaAnchoringConfig::default());
        assert_eq!(cfg.forking, ForkingConfig::default());
        assert_eq!(cfg.transfer, TransferConfig::default());
        assert_eq!(cfg.session_timer, SessionTimerConfig::default());
        assert!(!cfg.session_timer.enabled);
    }

    #[test]
    fn test_session_new() {
        let call_id = CallId::new();
        let session = B2buaSession::new(call_id);
        assert_eq!(session.call_id, call_id);
        assert_eq!(session.active_b_leg_count, 0);
        assert!(!session.established);
        assert_eq!(session.config, B2buaConfig::default());
    }

    #[test]
    fn test_session_with_config() {
        let call_id = CallId::new();
        let config = B2buaConfig {
            max_forwards: 50,
            relay_provisional_responses: false,
            insert_record_route: false,
            topology_hiding: TopologyHidingConfig::sbc_defaults(),
            media_anchoring: MediaAnchoringConfig::sbc_defaults(),
            forking: ForkingConfig::sbc_defaults(),
            transfer: TransferConfig::sbc_defaults(),
            session_timer: SessionTimerConfig::default(),
            max_extension_digits: 6,
            voicemail_server_uri: None,
            conference_server_uri: None,
            conference_node_capacity: 0,
            conference_webinar_stage_share: default_webinar_stage_share(),
            conference_migration: true,
            cloud_edge_uri: None,
        };
        let session = B2buaSession::with_config(call_id, config.clone());
        assert_eq!(session.call_id, call_id);
        assert_eq!(session.config, config);
        assert_eq!(session.active_b_leg_count, 0);
        assert!(!session.established);
    }

    #[test]
    fn test_session_state_mutation() {
        let mut session = B2buaSession::new(CallId::new());
        assert!(!session.established);
        assert_eq!(session.active_b_leg_count, 0);

        session.established = true;
        session.active_b_leg_count = 2;

        assert!(session.established);
        assert_eq!(session.active_b_leg_count, 2);
    }

    #[test]
    fn test_b2bua_config_serde_roundtrip() {
        let cfg = B2buaConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: B2buaConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_b2bua_config_custom_serde_roundtrip() {
        let cfg = B2buaConfig {
            max_forwards: 50,
            relay_provisional_responses: false,
            insert_record_route: false,
            topology_hiding: TopologyHidingConfig::sbc_defaults(),
            media_anchoring: MediaAnchoringConfig::sbc_defaults(),
            forking: ForkingConfig::pbx_parallel(),
            transfer: TransferConfig::sbc_defaults(),
            session_timer: SessionTimerConfig {
                enabled: true,
                session_expires_secs: 900,
                min_se_secs: 120,
            },
            max_extension_digits: 6,
            voicemail_server_uri: None,
            conference_server_uri: None,
            conference_node_capacity: 0,
            conference_webinar_stage_share: default_webinar_stage_share(),
            conference_migration: true,
            cloud_edge_uri: None,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: B2buaConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_session_timer_config_defaults() {
        let cfg = SessionTimerConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.session_expires_secs, 1800);
        assert_eq!(cfg.min_se_secs, 90);
    }

    #[test]
    fn test_session_timer_config_validate_valid() {
        let cfg = SessionTimerConfig::default();
        assert!(cfg.validate().is_ok());

        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 1800,
            min_se_secs: 90,
        };
        assert!(cfg.validate().is_ok());

        // Edge cases: minimum valid values
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 90,
            min_se_secs: 90,
        };
        assert!(cfg.validate().is_ok());

        // Edge cases: maximum valid values
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 86400,
            min_se_secs: 7200,
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_session_timer_config_validate_session_expires_out_of_range() {
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 89,
            min_se_secs: 90,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("session_expires_secs"));

        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 86401,
            min_se_secs: 90,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("session_expires_secs"));
    }

    #[test]
    fn test_session_timer_config_validate_min_se_out_of_range() {
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 1800,
            min_se_secs: 89,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("min_se_secs"));

        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 7201,
            min_se_secs: 7201,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("min_se_secs"));
    }

    #[test]
    fn test_session_timer_config_validate_expires_less_than_min_se() {
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 100,
            min_se_secs: 200,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("session_expires_secs"));
        assert!(err.contains("min_se_secs"));
    }

    #[test]
    fn test_session_timer_config_serde_roundtrip() {
        let cfg = SessionTimerConfig {
            enabled: true,
            session_expires_secs: 900,
            min_se_secs: 120,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SessionTimerConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_session_timer_config_serde_defaults() {
        // When fields are missing in JSON, serde defaults should apply
        let json = "{}";
        let cfg: SessionTimerConfig = serde_json::from_str(json).unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.session_expires_secs, 1800);
        assert_eq!(cfg.min_se_secs, 90);
    }

    // ============================================================================
    // Voicemail Server URI Tests
    // ============================================================================

    #[test]
    fn test_b2bua_config_voicemail_uri_default_none() {
        let cfg = B2buaConfig::default();
        assert!(cfg.voicemail_server_uri.is_none());
    }

    #[test]
    fn test_b2bua_config_voicemail_uri_serde() {
        // Serialize default, modify, deserialize
        let cfg = B2buaConfig {
            voicemail_server_uri: Some("sip:vm@192.168.1.50:5060".to_string()),
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: B2buaConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            deserialized.voicemail_server_uri.as_deref(),
            Some("sip:vm@192.168.1.50:5060")
        );
    }

    #[test]
    fn test_b2bua_config_voicemail_uri_serde_missing() {
        // Default config should serialize without voicemail_server_uri,
        // and deserialize back with it as None
        let cfg = B2buaConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: B2buaConfig = serde_json::from_str(&json).unwrap();
        assert!(deserialized.voicemail_server_uri.is_none());
    }
}
