//! Sign-in security (`docs/SIGN_IN_SECURITY.md`): the limits on SIP
//! authentication failures, the blocks they make, and the allow and deny
//! rules — shared by the node that blocks (`fcp_sip::auth_block`), the
//! loop that keeps nodes in step through Redis (`fcp_cluster::auth_blocks`)
//! and the admin.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::SystemTime;

/// The shortest and longest window failures may be counted over.
pub const WINDOW_SECS: std::ops::RangeInclusive<u64> = 10..=3600;
/// The shortest and longest block.
pub const BLOCK_SECS: std::ops::RangeInclusive<u64> = 60..=86_400;

/// How a node blocks a source that keeps failing SIP authentication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SipBlockSettings {
    /// Off: nothing is counted or blocked (deny rules still refuse).
    pub enabled: bool,
    /// Failures from one source within `window_secs` that block it.
    pub max_failures: u32,
    pub window_secs: u64,
    pub block_secs: u64,
    /// A block made on any node applies on every node.
    pub cluster_wide: bool,
}

impl Default for SipBlockSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_failures: 20,
            window_secs: 60,
            block_secs: 900,
            cluster_wide: true,
        }
    }
}

impl SipBlockSettings {
    /// From a node's TOML: `max_auth_failures_per_source` (0 is off) and
    /// `auth_block_secs`, the minute window they always meant.
    pub fn from_toml(max_failures: u32, block_secs: u64) -> Self {
        Self {
            enabled: max_failures > 0,
            max_failures: max_failures.max(1),
            window_secs: 60,
            block_secs: block_secs.clamp(1, *BLOCK_SECS.end()),
            cluster_wide: true,
        }
    }

    /// Whether the settings are ones a node can use.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_failures == 0 || self.max_failures > 10_000 {
            return Err("max_failures is 1 to 10000".into());
        }
        if !WINDOW_SECS.contains(&self.window_secs) {
            return Err(format!(
                "window_secs is {} to {}",
                WINDOW_SECS.start(),
                WINDOW_SECS.end()
            ));
        }
        if !BLOCK_SECS.contains(&self.block_secs) {
            return Err(format!(
                "block_secs is {} to {}",
                BLOCK_SECS.start(),
                BLOCK_SECS.end()
            ));
        }
        Ok(())
    }
}

/// What an allow or deny rule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum RuleAction {
    /// Never counted, blocked or rate-limited: an office's NAT address.
    Allow,
    /// Refused at the transport, always.
    Deny,
}

/// An allow or deny rule on an address or a network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRule {
    pub network: ipnetwork::IpNetwork,
    pub action: RuleAction,
    /// After this (unix seconds) the rule no longer applies; `None` is
    /// permanent.
    #[serde(default)]
    pub expires_at: Option<u64>,
}

impl SourceRule {
    /// Whether the rule applies to `ip` at `now`.
    pub fn matches(&self, ip: IpAddr, now: SystemTime) -> bool {
        self.expires_at.is_none_or(|end| unix(now) < end) && self.network.contains(ip)
    }
}

/// A block one node made, as every node and the admin hear of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRecord {
    pub source: IpAddr,
    /// The node that blocked it (its service id), filled in by the loop.
    #[serde(default)]
    pub node: String,
    pub failures: u32,
    /// The distinct usernames tried in the window, most recent last.
    #[serde(default)]
    pub usernames: Vec<String>,
    #[serde(default)]
    pub realm: Option<String>,
    /// When it was made and when it ends, unix seconds.
    pub at: u64,
    pub until: u64,
}

/// Unix seconds of `t` (the epoch for anything before it).
pub fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What the Redis loop asks of a node's block table.
pub trait AuthBlockControl: Send + Sync {
    /// New limits, keeping the blocks and counts there are.
    fn configure(&self, settings: &SipBlockSettings);
    /// The blocks this node made since it was last asked.
    fn take_new_blocks(&self) -> Vec<BlockRecord>;
    /// The blocks every node made, still running: each source is refused
    /// until its time.
    fn set_shared(&self, blocked: &[(IpAddr, u64)]);
    /// Lift a block early, and forget the source's count.
    fn unblock(&self, source: IpAddr);
    /// The allow and deny rules in force, replacing those before.
    fn set_rules(&self, rules: &[SourceRule]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_checked_and_read_from_toml() {
        assert!(SipBlockSettings::default().validate().is_ok());
        let off = SipBlockSettings::from_toml(0, 900);
        assert!(!off.enabled && off.validate().is_ok());
        let short = SipBlockSettings {
            window_secs: 5,
            ..SipBlockSettings::default()
        };
        assert!(short.validate().is_err());
        let long = SipBlockSettings {
            block_secs: 90_000,
            ..SipBlockSettings::default()
        };
        assert!(long.validate().is_err());
    }

    #[test]
    fn a_rule_matches_its_network_until_it_expires() {
        let now = SystemTime::now();
        let rule = SourceRule {
            network: "203.0.113.0/24".parse().unwrap(),
            action: RuleAction::Allow,
            expires_at: Some(unix(now) + 60),
        };
        assert!(rule.matches("203.0.113.9".parse().unwrap(), now));
        assert!(!rule.matches("198.51.100.9".parse().unwrap(), now));
        assert!(!rule.matches(
            "203.0.113.9".parse().unwrap(),
            now + std::time::Duration::from_secs(61)
        ));
    }
}
