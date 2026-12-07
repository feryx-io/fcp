//! SIPREC recording configuration for the SBC.
//!
//! Provides a stub configuration for SIP-based media recording (RFC 7866).
//! The v1 implementation supports policy selection and server definitions
//! but does not contain recording runtime logic.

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

/// A selective recording rule that matches calls by caller/callee pattern,
/// trunk name, and/or call direction.
///
/// When policy is `Selective`, a call is recorded if it matches at least
/// one enabled rule. All non-`None` fields must match (AND logic within
/// a rule); any rule matching is sufficient (OR logic across rules).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectiveRecordingRule {
    /// Rule name (for display/logging).
    pub name: String,

    /// Whether this rule is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Regex pattern matched against the caller URI (From).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_pattern: Option<String>,

    /// Regex pattern matched against the callee URI (To).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee_pattern: Option<String>,

    /// Trunk names that this rule applies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk_names: Option<Vec<String>>,

    /// Call direction filter: "inbound" or "outbound".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

fn default_true() -> bool {
    true
}

/// A SIPREC recording server definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingServer {
    /// Server name (for display/logging).
    pub name: String,

    /// SIP URI of the recording server (e.g. "sip:recorder@example.com").
    pub uri: String,

    /// Whether this server is enabled.
    pub enabled: bool,

    /// Selection priority (lower = higher priority).
    pub priority: u32,
}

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
        restart = "the recorder and local capture are made at startup and handed to the call hooks"
    )]
    pub policy: RecordingPolicy,

    /// The SIPREC recording servers calls are sent to, by priority.
    #[setting(content = "a `siprec` table (§2.9, C9)")]
    pub servers: Vec<RecordingServer>,

    /// Include call metadata in SIPREC sessions.
    #[setting(unused = "the SIPREC metadata is always sent")]
    pub include_metadata: bool,

    /// Which calls are recorded when `policy` is `Selective`: by caller,
    /// callee, trunk and direction.
    #[setting(content = "a `siprec` table (§2.9, C9)")]
    #[serde(default)]
    pub rules: Vec<SelectiveRecordingRule>,

    /// Also record calls the policy selects to files on this node, through the
    /// media relay. Off by default.
    #[setting(
        service,
        restart = "the recorder and local capture are made at startup and handed to the call hooks"
    )]
    #[serde(default)]
    pub local_capture_enabled: bool,

    /// Where local recordings are written. Default: `./recordings`.
    #[setting(
        node,
        restart = "the recorder and local capture are made at startup and handed to the call hooks",
        format = "path"
    )]
    #[serde(default = "default_recording_dir")]
    pub recording_dir: String,

    /// Format of local recordings: `wav` (the default) or `opus`.
    #[setting(
        service,
        restart = "the recorder and local capture are made at startup and handed to the call hooks"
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
    /// Validate the configuration.
    ///
    /// Returns `Err` if:
    /// - Policy is not `None` but no enabled servers are configured
    /// - Any server URI does not start with "sip:" or "sips:"
    /// - Any server name is empty or contains CR/LF
    /// - Policy is `Selective` but no enabled rules are configured
    /// - Any rule has an invalid `direction` value
    pub fn validate(&self) -> Result<(), String> {
        if self.policy != RecordingPolicy::None {
            let has_enabled_server = self.servers.iter().any(|s| s.enabled);
            if !has_enabled_server && !self.local_capture_enabled {
                return Err(
                    "at least one enabled recording server or local_capture_enabled is required when policy is not None"
                        .into(),
                );
            }
        }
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
            if server.name.is_empty() {
                return Err(format!("servers[{i}]: name must not be empty"));
            }
            if server.name.contains('\r') || server.name.contains('\n') {
                return Err(format!(
                    "servers[{i}]: name must not contain CR/LF characters"
                ));
            }
            if !server.uri.starts_with("sip:") && !server.uri.starts_with("sips:") {
                return Err(format!(
                    "servers[{i}]: uri must start with \"sip:\" or \"sips:\""
                ));
            }
        }
        // Selective policy requires at least one enabled rule
        if self.policy == RecordingPolicy::Selective {
            let has_enabled_rule = self.rules.iter().any(|r| r.enabled);
            if !has_enabled_rule {
                return Err(
                    "at least one enabled rule is required when policy is Selective".into(),
                );
            }
        }
        // Validate rule direction values
        for (i, rule) in self.rules.iter().enumerate() {
            if let Some(ref dir) = rule.direction {
                if dir != "inbound" && dir != "outbound" {
                    return Err(format!(
                        "rules[{i}]: direction must be \"inbound\" or \"outbound\", got \"{dir}\""
                    ));
                }
            }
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
    fn test_validate_no_enabled_server() {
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
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("enabled recording server"));
    }

    #[test]
    fn test_validate_no_servers() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: Vec::new(),
            include_metadata: true,
            rules: vec![one_rule()],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("enabled recording server"));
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
    fn test_validate_selective_requires_rules() {
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![], // no rules
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("enabled rule"));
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
    fn test_validate_selective_disabled_rules_not_counted() {
        let mut rule = one_rule();
        rule.enabled = false;
        let cfg = SiprecConfig {
            policy: RecordingPolicy::Selective,
            servers: one_server(),
            include_metadata: true,
            rules: vec![rule],
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("enabled rule"));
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
    fn test_siprec_config_no_server_no_local_invalid() {
        // policy=All, no servers, local_capture_enabled=false → error
        let cfg = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![],
            include_metadata: true,
            rules: vec![],
            local_capture_enabled: false,
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("enabled recording server"));
        assert!(err.contains("local_capture_enabled"));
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
}
