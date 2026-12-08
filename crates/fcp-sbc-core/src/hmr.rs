//! Header Manipulation Rules (HMR) configuration for the SBC.
//!
//! Provides Oracle-style SIP header manipulation rules supporting ingress
//! (inbound), egress (outbound), or both directions. Rules can add, remove,
//! replace, or regex-modify SIP headers and the Request-URI.
//!
//! Rules are scoped globally or per-trunk, ordered by priority, and filtered
//! by direction, message type, and SIP method.
//!
//! This module contains only configuration types — regex patterns are stored
//! as strings and compiled at runtime in the `fcp-sbc` crate.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub use fcp_core::header_rules::{
    HmrAction, HmrActionType, HmrCondition, HmrDirection, HmrMessageType, HmrRule,
};

/// Top-level header manipulation configuration.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeaderManipulationConfig {
    /// Apply the header manipulation rules. Off by default.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,
    /// The rules: which messages each matches, and what it adds, replaces,
    /// rewrites or removes.
    #[setting(
        content = "the platform's `header_rules` table, named by trunks: moved there at the node's first start (C9d)"
    )]
    #[serde(default)]
    pub rules: Vec<HmrRule>,
}

impl HeaderManipulationConfig {
    /// Validate the HMR configuration.
    ///
    /// Checks:
    /// - Rule names non-empty, no CRLF, unique
    /// - Actions have required fields (Add/Replace require `value`, Modify requires `pattern` + `value`)
    /// - Header names non-empty, no CRLF
    /// - Priority <= 10000
    /// - At least one action per rule
    pub fn validate(&self) -> Result<(), String> {
        let mut seen_names = HashSet::new();
        for (i, rule) in self.rules.iter().enumerate() {
            rule.validate(&format!("header_manipulation.rules[{i}]"))?;
            if !seen_names.insert(&rule.name) {
                return Err(format!(
                    "header_manipulation.rules[{i}]: duplicate rule name {:?}",
                    rule.name
                ));
            }
        }
        Ok(())
    }

    /// These settings with the platform's stored rules
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C9d): every stored rule, and of
    /// the file's those whose names no stored rule has — the file's until
    /// they move, none once the import has taken them.
    pub fn with_stored(&self, stored: &[HmrRule]) -> Self {
        let mut rules = stored.to_vec();
        for rule in &self.rules {
            if !stored.iter().any(|s| s.name == rule.name) {
                rules.push(rule.clone());
            }
        }
        Self {
            enabled: self.enabled,
            rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_rule() -> HmrRule {
        HmrRule {
            name: "test-rule".into(),
            priority: 100,
            enabled: true,
            direction: HmrDirection::Both,
            message_type: HmrMessageType::Any,
            methods: vec![],
            conditions: vec![],
            actions: vec![HmrAction {
                action_type: HmrActionType::Add,
                header_name: "X-Test".into(),
                value: Some("value".into()),
                pattern: None,
            }],
        }
    }

    fn valid_config() -> HeaderManipulationConfig {
        HeaderManipulationConfig {
            enabled: true,
            rules: vec![valid_rule()],
        }
    }

    #[test]
    fn test_default() {
        let cfg = HeaderManipulationConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.rules.is_empty());
    }

    #[test]
    fn the_stored_rules_take_the_place_of_the_files_of_their_name() {
        let mut stored = valid_rule();
        stored.priority = 5;
        let mut other = valid_rule();
        other.name = "file-only".into();
        let cfg = HeaderManipulationConfig {
            enabled: true,
            rules: vec![valid_rule(), other],
        };
        let merged = cfg.with_stored(&[stored.clone()]);
        assert!(merged.enabled);
        assert_eq!(merged.rules.len(), 2);
        assert_eq!(merged.rules[0], stored);
        assert_eq!(merged.rules[1].name, "file-only");
        assert!(merged.validate().is_ok());
    }

    #[test]
    fn test_validate_valid() {
        assert!(valid_config().validate().is_ok());
    }

    #[test]
    fn test_validate_empty_rule_name() {
        let mut cfg = valid_config();
        cfg.rules[0].name = String::new();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("name must not be empty"));
    }

    #[test]
    fn test_validate_crlf_rule_name() {
        let mut cfg = valid_config();
        cfg.rules[0].name = "bad\r\nname".into();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("CR/LF"));
    }

    #[test]
    fn test_validate_add_missing_value() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0].value = None;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("requires value"));
    }

    #[test]
    fn test_validate_replace_missing_value() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0].action_type = HmrActionType::Replace;
        cfg.rules[0].actions[0].value = None;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("requires value"));
    }

    #[test]
    fn test_validate_modify_missing_pattern() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0] = HmrAction {
            action_type: HmrActionType::Modify,
            header_name: "Via".into(),
            value: Some("replacement".into()),
            pattern: None,
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("Modify requires pattern"));
    }

    #[test]
    fn test_validate_modify_missing_value() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0] = HmrAction {
            action_type: HmrActionType::Modify,
            header_name: "Via".into(),
            value: None,
            pattern: Some(".*".into()),
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("Modify requires value"));
    }

    #[test]
    fn test_validate_duplicate_names() {
        let mut cfg = valid_config();
        let mut rule2 = valid_rule();
        rule2.name = "test-rule".into(); // same name
        cfg.rules.push(rule2);
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("duplicate rule name"));
    }

    #[test]
    fn test_validate_empty_actions() {
        let mut cfg = valid_config();
        cfg.rules[0].actions.clear();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("must have at least one action"));
    }

    #[test]
    fn test_validate_empty_header_name_in_action() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0].header_name = String::new();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("header_name must not be empty"));
    }

    #[test]
    fn test_validate_crlf_header_name_in_action() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0].header_name = "Bad\nHeader".into();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("header_name must not contain CR/LF"));
    }

    #[test]
    fn test_validate_priority_too_high() {
        let mut cfg = valid_config();
        cfg.rules[0].priority = 10001;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("priority must not exceed 10000"));
    }

    #[test]
    fn test_validate_empty_condition_header_name() {
        let mut cfg = valid_config();
        cfg.rules[0].conditions.push(HmrCondition {
            header_name: String::new(),
            pattern: ".*".into(),
            negate: false,
        });
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("header_name must not be empty"));
    }

    #[test]
    fn test_validate_empty_condition_pattern() {
        let mut cfg = valid_config();
        cfg.rules[0].conditions.push(HmrCondition {
            header_name: "Via".into(),
            pattern: String::new(),
            negate: false,
        });
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("pattern must not be empty"));
    }

    #[test]
    fn test_validate_remove_no_value_ok() {
        let mut cfg = valid_config();
        cfg.rules[0].actions[0] = HmrAction {
            action_type: HmrActionType::Remove,
            header_name: "X-Internal".into(),
            value: None,
            pattern: None,
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_serde_roundtrip() {
        let cfg = HeaderManipulationConfig {
            enabled: true,
            rules: vec![
                HmrRule {
                    name: "strip-internal".into(),
                    priority: 10,
                    enabled: true,
                    direction: HmrDirection::Egress,
                    message_type: HmrMessageType::Any,
                    methods: vec![],
                    conditions: vec![],
                    actions: vec![HmrAction {
                        action_type: HmrActionType::Remove,
                        header_name: "X-Internal".into(),
                        value: None,
                        pattern: None,
                    }],
                },
                HmrRule {
                    name: "rewrite-uri".into(),
                    priority: 20,
                    enabled: true,
                    direction: HmrDirection::Ingress,
                    message_type: HmrMessageType::Request,
                    methods: vec!["INVITE".into()],
                    conditions: vec![HmrCondition {
                        header_name: "$request-uri".into(),
                        pattern: "sip:(.+)@old.com".into(),
                        negate: false,
                    }],
                    actions: vec![HmrAction {
                        action_type: HmrActionType::Modify,
                        header_name: "$request-uri".into(),
                        value: Some("sip:$1@new.com".into()),
                        pattern: Some("sip:(.+)@old.com".into()),
                    }],
                },
            ],
        };

        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: HeaderManipulationConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_serde_defaults() {
        // Minimal JSON with only required fields
        let json = r#"{
            "enabled": true,
            "rules": [{
                "name": "test",
                "actions": [{
                    "action_type": "Remove",
                    "header_name": "X-Test"
                }]
            }]
        }"#;
        let cfg: HeaderManipulationConfig = serde_json::from_str(json).unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.rules[0].priority, 100); // default
        assert!(cfg.rules[0].enabled); // default true
        assert_eq!(cfg.rules[0].direction, HmrDirection::Both); // default
        assert_eq!(cfg.rules[0].message_type, HmrMessageType::Any); // default
        assert!(cfg.rules[0].methods.is_empty()); // default
        assert!(cfg.rules[0].conditions.is_empty()); // default
    }

    #[test]
    fn test_direction_variants() {
        assert_eq!(HmrDirection::default(), HmrDirection::Both);
    }

    #[test]
    fn test_message_type_variants() {
        assert_eq!(HmrMessageType::default(), HmrMessageType::Any);
    }
}
