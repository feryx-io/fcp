//! Header manipulation rules (`docs/CONFIGURATION_IN_DATABASE.md` C9d): the
//! platform's rules that add, remove, replace or rewrite SIP headers and the
//! Request-URI, named by trunks. Kept in the `header_rules` table, read by
//! every node that runs them (the SBC and the call manager); the engine that
//! compiles and runs them is `fcp_sbc_core::hmr_engine`.
//!
//! The rule types were `fcp_sbc_core::hmr`'s, which re-exports them.

use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// The highest priority a rule may have (lower runs first).
pub const MAX_PRIORITY: u32 = 10_000;

/// Direction when this rule applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum HmrDirection {
    /// Apply only to inbound (received) messages.
    Ingress,
    /// Apply only to outbound (sent) messages.
    Egress,
    /// Apply to both inbound and outbound messages.
    #[default]
    Both,
}

/// Which message types this rule applies to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum HmrMessageType {
    /// Apply only to SIP requests.
    Request,
    /// Apply only to SIP responses.
    Response,
    /// Apply to both requests and responses.
    #[default]
    Any,
}

/// Condition that must match for a rule to fire (all conditions are ANDed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HmrCondition {
    /// Header to check. Special values: `$request-uri`, `$method`, `$status-code`.
    pub header_name: String,
    /// Regex pattern to match against the header value.
    pub pattern: String,
    /// If true, the condition passes when the pattern does NOT match.
    #[serde(default)]
    pub negate: bool,
}

/// Type of manipulation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum HmrActionType {
    /// Add a header (appends even if header already exists).
    Add,
    /// Remove all instances of the named header.
    Remove,
    /// Replace the first instance of the named header's value.
    Replace,
    /// Regex find/replace within the header value (requires `pattern` + `value`).
    Modify,
}

/// A single manipulation action within a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HmrAction {
    /// The type of manipulation to perform.
    pub action_type: HmrActionType,
    /// Target header name. Special values: `$request-uri`.
    pub header_name: String,
    /// New value (for Add/Replace) or replacement string (for Modify, supports `$1` captures).
    #[serde(default)]
    pub value: Option<String>,
    /// Regex pattern for Modify action (find portion).
    #[serde(default)]
    pub pattern: Option<String>,
}

fn default_priority() -> u32 {
    100
}

fn default_enabled() -> bool {
    true
}

/// A named header manipulation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct HmrRule {
    /// Unique rule name.
    pub name: String,
    /// Lower priority = runs first. Default: 100.
    #[serde(default = "default_priority")]
    pub priority: u32,
    /// Whether this rule is active. Default: true.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Direction filter.
    #[serde(default)]
    pub direction: HmrDirection,
    /// Message type filter.
    #[serde(default)]
    pub message_type: HmrMessageType,
    /// SIP methods this rule applies to (empty = all). E.g. `["INVITE", "REGISTER"]`.
    #[serde(default)]
    pub methods: Vec<String>,
    /// All conditions must match for the rule to fire (AND logic).
    #[serde(default)]
    pub conditions: Vec<HmrCondition>,
    /// Actions executed in order when the rule fires.
    pub actions: Vec<HmrAction>,
}

/// A rule as kept: the rule, and its row's id and times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredHeaderRule {
    /// `hdr-<uuid>`.
    pub id: String,
    pub rule: HmrRule,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl StoredHeaderRule {
    pub fn new(rule: HmrRule) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("hdr-{}", uuid::Uuid::new_v4()),
            rule,
            created_at: now,
            updated_at: now,
        }
    }
}

fn crlf(s: &str) -> bool {
    s.contains(['\r', '\n'])
}

impl HmrRule {
    /// Check one rule (what does not need a regex engine: the patterns are
    /// compiled where the rule runs, and by the API before it keeps one).
    /// `context` names it in the message.
    pub fn validate(&self, context: &str) -> Result<(), String> {
        let name = &self.name;
        if name.trim().is_empty() {
            return Err(format!("{context}: name must not be empty"));
        }
        if crlf(name) {
            return Err(format!("{context}: name {name:?} must not contain CR/LF"));
        }
        if self.priority > MAX_PRIORITY {
            return Err(format!(
                "{context} {name:?}: priority must not exceed {MAX_PRIORITY}"
            ));
        }
        if self.actions.is_empty() {
            return Err(format!("{context} {name:?}: must have at least one action"));
        }
        for (j, action) in self.actions.iter().enumerate() {
            if action.header_name.is_empty() {
                return Err(format!(
                    "{context} {name:?} actions[{j}]: header_name must not be empty"
                ));
            }
            if crlf(&action.header_name) {
                return Err(format!(
                    "{context} {name:?} actions[{j}]: header_name must not contain CR/LF"
                ));
            }
            if action.value.as_deref().is_some_and(crlf) {
                return Err(format!(
                    "{context} {name:?} actions[{j}]: value must not contain CR/LF"
                ));
            }
            match action.action_type {
                HmrActionType::Add | HmrActionType::Replace => {
                    if action.value.is_none() {
                        return Err(format!(
                            "{context} {name:?} actions[{j}]: {:?} requires value",
                            action.action_type
                        ));
                    }
                }
                HmrActionType::Modify => {
                    if action.pattern.is_none() {
                        return Err(format!(
                            "{context} {name:?} actions[{j}]: Modify requires pattern"
                        ));
                    }
                    if action.value.is_none() {
                        return Err(format!(
                            "{context} {name:?} actions[{j}]: Modify requires value"
                        ));
                    }
                }
                HmrActionType::Remove => {}
            }
        }
        for (j, cond) in self.conditions.iter().enumerate() {
            if cond.header_name.is_empty() {
                return Err(format!(
                    "{context} {name:?} conditions[{j}]: header_name must not be empty"
                ));
            }
            if cond.pattern.is_empty() {
                return Err(format!(
                    "{context} {name:?} conditions[{j}]: pattern must not be empty"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> HmrRule {
        HmrRule {
            name: "strip-server".into(),
            priority: 100,
            enabled: true,
            direction: HmrDirection::Egress,
            message_type: HmrMessageType::Any,
            methods: vec![],
            conditions: vec![],
            actions: vec![HmrAction {
                action_type: HmrActionType::Remove,
                header_name: "Server".into(),
                value: None,
                pattern: None,
            }],
        }
    }

    #[test]
    fn a_rule_is_checked_and_reads_as_the_file_wrote_it() {
        assert!(rule().validate("r").is_ok());
        let mut r = rule();
        r.actions.clear();
        assert!(r.validate("r").is_err());
        let mut r = rule();
        r.actions[0].action_type = HmrActionType::Add;
        assert!(r.validate("r").unwrap_err().contains("requires value"));
        let mut r = rule();
        r.priority = MAX_PRIORITY + 1;
        assert!(r.validate("r").is_err());
        let read: HmrRule = serde_json::from_value(serde_json::json!({
            "name": "x", "direction": "Egress",
            "actions": [{"action_type": "Remove", "header_name": "Server"}]
        }))
        .unwrap();
        assert_eq!((read.priority, read.enabled), (100, true));
        assert_eq!(read.message_type, HmrMessageType::Any);
    }
}
