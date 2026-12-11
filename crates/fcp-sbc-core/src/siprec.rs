//! SIPREC recording configuration for the SBC.
//!
//! The SBC's recording configuration (RFC 7866): the policy, local capture,
//! and the servers and selective rules. The servers and rules are the
//! platform's `siprec` table since C9d3
//! (`docs/CONFIGURATION_IN_DATABASE.md`), moved there at the SBC's first
//! start; their types are `fcp_core::siprec`'s, re-exported here.

use serde::{Deserialize, Serialize};

/// Recording policy: when to record calls.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum RecordingPolicy {
    /// No recording.
    #[default]
    None,

    /// Record all calls.
    All,

    /// Record calls matching selective recording rules.
    Selective,
}

pub use fcp_core::siprec::{RecordingServer, SelectiveRecordingRule};

/// SIPREC recording configuration.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct SiprecConfig {
    /// Which calls are recorded: `None` (the default), `All`, or `Selective` by
    /// `rules`.
    #[setting(
        service,
        restart = "the recorder and local capture are made at startup and handed to the call hooks", because = not_yet_live
    )]
    pub policy: RecordingPolicy,

    /// The SIPREC recording servers calls are sent to, by priority.
    #[setting(
        content = "the platform's `siprec` table: moved there at the SBC's first start (C9d3)"
    )]
    pub servers: Vec<RecordingServer>,

    /// Include call metadata in SIPREC sessions.
    #[setting(unused = "the SIPREC metadata is always sent")]
    pub include_metadata: bool,

    /// Which calls are recorded when `policy` is `Selective`: by caller,
    /// callee, trunk and direction.
    #[setting(
        content = "the platform's `siprec` table: moved there at the SBC's first start (C9d3)"
    )]
    #[serde(default)]
    pub rules: Vec<SelectiveRecordingRule>,

    /// Also record calls the policy selects to files on this node, through the
    /// media relay. Off by default.
    #[setting(
        service,
        restart = "the recorder and local capture are made at startup and handed to the call hooks", because = not_yet_live
    )]
    #[serde(default)]
    pub local_capture_enabled: bool,

    /// Where local recordings are written. Default: `./recordings`.
    #[setting(
        node,
        restart = "the recorder and local capture are made at startup and handed to the call hooks", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recording_dir")]
    pub recording_dir: String,

    /// Format of local recordings: `wav` (the default) or `opus`.
    #[setting(
        service,
        restart = "the recorder and local capture are made at startup and handed to the call hooks", because = not_yet_live
    )]
    #[serde(default = "default_recording_format")]
    pub recording_format: String,
}

fn default_recording_dir() -> String {
    "./recordings".to_string()
}

fn default_recording_format() -> String {
    "wav".to_string()
}

impl Default for SiprecConfig {
    fn default() -> Self {
        Self {
            policy: RecordingPolicy::None,
            servers: Vec::new(),
            include_metadata: true,
            rules: Vec::new(),
            local_capture_enabled: false,
            recording_dir: default_recording_dir(),
            recording_format: default_recording_format(),
        }
    }
}

impl SiprecConfig {
    /// These settings with the platform's stored servers and rules
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C9d3): every stored one, and of
    /// the file's those whose names no stored one of their kind has — the
    /// file's until they move, none once the import has taken them.
    pub fn with_stored(
        &self,
        servers: &[RecordingServer],
        rules: &[SelectiveRecordingRule],
    ) -> Self {
        let mut all_servers = servers.to_vec();
        for server in &self.servers {
            if !servers.iter().any(|s| s.name == server.name) {
                all_servers.push(server.clone());
            }
        }
        let mut all_rules = rules.to_vec();
        for rule in &self.rules {
            if !rules.iter().any(|r| r.name == rule.name) {
                all_rules.push(rule.clone());
            }
        }
        Self {
            servers: all_servers,
            rules: all_rules,
            ..self.clone()
        }
    }

    /// Validate the configuration.
    ///
    /// Returns `Err` if:
    /// - Any server URI does not start with "sip:" or "sips:"
    /// - Any server or rule name is empty or contains CR/LF
    /// - Any rule has an invalid `direction` value
    /// - Local capture is on with an unusable directory or format
    ///
    /// A policy with no enabled server, or `Selective` with no enabled
    /// rule, is not refused: the servers and rules are the platform's
    /// `siprec` table since C9d3, which the file need not repeat. The SBC
    /// says so in its log when it has none to record to.
    pub fn validate(&self) -> Result<(), String> {
        // Validate local capture fields
        if self.local_capture_enabled {
            if self.recording_dir.is_empty() {
                return Err("recording_dir must not be empty when local_capture_enabled".into());
            }
            if self.recording_dir.contains('\r') || self.recording_dir.contains('\n') {
                return Err("recording_dir must not contain CR/LF characters".into());
            }
            if self.recording_format.contains('\r') || self.recording_format.contains('\n') {
                return Err("recording_format must not contain CR/LF characters".into());
            }
            if self.recording_format != "wav" && self.recording_format != "opus" {
                return Err(format!(
                    "recording_format must be \"wav\" or \"opus\", got \"{}\"",
                    self.recording_format
                ));
            }
        }
        for (i, server) in self.servers.iter().enumerate() {
            server.validate(&format!("servers[{i}]"))?;
        }
        for (i, rule) in self.rules.iter().enumerate() {
            rule.validate(&format!("rules[{i}]"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_server() -> Vec<RecordingServer> {
        vec![RecordingServer {
            name: "recorder-1".into(),
            uri: "sip:recorder@example.com".into(),
            enabled: true,
            priority: 1,
        }]
    }

    fn one_rule() -> SelectiveRecordingRule {
        SelectiveRecordingRule {
            name: "record-all-inbound".into(),
            enabled: true,
            caller_pattern: None,
            callee_pattern: None,
            trunk_names: None,
            direction: Some("inbound".into()),
        }
    }

    #[test]
    fn test_default() {
        let cfg = SiprecConfig::default();
        assert_eq!(cfg.policy, RecordingPolicy::None);
        assert!(cfg.servers.is_empty());
        assert!(cfg.include_metadata);
        assert!(cfg.rules.is_empty());
        assert!(!cfg.local_capture_enabled);
        assert_eq!(cfg.recording_dir, "./recordings");
        assert_eq!(cfg.recording_format, "wav");
    }

    #[test]
    fn test_validate_valid_none() {
        assert!(SiprecConfig::default().validate().is_ok());
    }

    #[test]
    fn test_validate_valid_all() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: one_server(),
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_valid_sips_uri() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![RecordingServer {
                name: "recorder-1".into(),
                uri: "sips:recorder@example.com".into(),
                enabled: true,
                priority: 1,
            }],
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_no_enabled_server_is_not_refused() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![RecordingServer {
                name: "recorder-1".into(),
                uri: "sip:recorder@example.com".into(),
                enabled: false,
                priority: 1,
            }],
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        // The servers may be the platform's table's (C9d3).
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_no_servers_is_not_refused() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: Vec::new(),
            include_metadata: true,
            rules: vec![one_rule()],
            ..Default::default()
        };
        // The servers may be the platform's table's (C9d3).
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_invalid_uri() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            servers: vec![RecordingServer {
                name: "recorder-1".into(),
                uri: "http://example.com".into(),
                enabled: true,
                priority: 1,
            }],
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("sip:"));
    }

    #[test]
    fn test_validate_empty_server_name() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            servers: vec![RecordingServer {
                name: String::new(),
                uri: "sip:recorder@example.com".into(),
                enabled: true,
                priority: 1,
            }],
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("name"));
    }

    #[test]
    fn test_validate_crlf_server_name() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            servers: vec![RecordingServer {
                name: "bad\r\nname".into(),
                uri: "sip:recorder@example.com".into(),
                enabled: true,
                priority: 1,
            }],
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("CR/LF"));
    }

    #[test]
    fn test_validate_none_policy_skips_server_count() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            servers: Vec::new(),
            include_metadata: true,
            rules: vec![],
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_serde_roundtrip() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: one_server(),
            include_metadata: false,
            rules: vec![],
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SiprecConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    // --- Selective recording rule validation ---

    #[test]
    fn test_validate_selective_without_rules_is_not_refused() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![], // no rules
            ..Default::default()
        };
        // The rules may be the platform's table's (C9d3).
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_selective_with_rule() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![one_rule()],
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_selective_disabled_rules_is_not_refused() {
        let mut rule = one_rule();
        rule.enabled = false;
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![rule],
            ..Default::default()
        };
        // The rules may be the platform's table's (C9d3).
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_invalid_rule_direction() {
        let mut rule = one_rule();
        rule.direction = Some("bidirectional".into()); // invalid
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: one_server(),
            include_metadata: true,
            rules: vec![rule],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("direction"));
        assert!(err.contains("bidirectional"));
    }

    #[test]
    fn test_serde_roundtrip_with_rules() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![SelectiveRecordingRule {
                name: "record-sales".into(),
                enabled: true,
                caller_pattern: Some("^\\+1".into()),
                callee_pattern: None,
                trunk_names: Some(vec!["carrier-a".into()]),
                direction: Some("inbound".into()),
            }],
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SiprecConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    // --- Local capture config tests ---

    #[test]
    fn test_siprec_config_local_capture_default() {
        let cfg = SiprecConfig::default();
        assert!(!cfg.local_capture_enabled);
        assert_eq!(cfg.recording_dir, "./recordings");
        assert_eq!(cfg.recording_format, "wav");
    }

    #[test]
    fn test_siprec_config_local_only_valid() {
        // policy=All + local_capture_enabled + no servers should be valid
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![],
            include_metadata: true,
            rules: vec![],
            local_capture_enabled: true,
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_siprec_config_local_and_server_valid() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: one_server(),
            include_metadata: true,
            rules: vec![],
            local_capture_enabled: true,
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_siprec_config_no_server_no_local_is_not_refused() {
        // policy=All, no servers, local_capture_enabled=false
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![],
            include_metadata: true,
            rules: vec![],
            local_capture_enabled: false,
            ..Default::default()
        };
        // The servers may be the platform's table's (C9d3).
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_siprec_config_local_capture_invalid_format() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            local_capture_enabled: true,
            recording_format: "mp3".into(),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("recording_format"));
        assert!(err.contains("mp3"));
    }

    #[test]
    fn test_siprec_config_local_capture_empty_dir() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            local_capture_enabled: true,
            recording_dir: "".into(),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("recording_dir"));
    }

    #[test]
    fn test_siprec_config_local_capture_crlf_dir() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::None,
            local_capture_enabled: true,
            recording_dir: "/tmp/bad\r\npath".into(),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("CR/LF"));
    }

    #[test]
    fn test_serde_roundtrip_with_local_capture() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: one_server(),
            include_metadata: true,
            rules: vec![],
            local_capture_enabled: true,
            recording_dir: "/var/recordings".into(),
            recording_format: "opus".into(),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SiprecConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_serde_local_capture_defaults_when_absent() {
        // Deserialize JSON without local_capture fields — should get defaults
        let json = r#"{"policy":"All","servers":[],"include_metadata":true,"rules":[]}"#;
        let cfg: SiprecConfig = serde_json::from_str(json).unwrap();
        assert!(!cfg.local_capture_enabled);
        assert_eq!(cfg.recording_dir, "./recordings");
        assert_eq!(cfg.recording_format, "wav");
    }

    #[test]
    fn stored_servers_and_rules_stand_beside_the_files_of_other_names() {
        let mut file_server = one_server()[0].clone();
        file_server.uri = "sip:file@example.com".into();
        let other = RecordingServer {
            name: "recorder-2".into(),
            uri: "sip:two@example.com".into(),
            enabled: true,
            priority: 2,
        };
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![file_server, other.clone()],
            rules: vec![one_rule()],
            ..Default::default()
        };
        let stored = one_server();
        let merged = cfg.with_stored(&stored, &[]);
        assert_eq!(merged.servers, vec![stored[0].clone(), other]);
        assert_eq!(merged.rules, vec![one_rule()]);
        assert_eq!(merged.policy, RecordingPolicy::All);
    }
}
