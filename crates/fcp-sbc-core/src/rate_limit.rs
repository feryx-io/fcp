//! Per-IP and per-method rate limiting policy configuration for the SBC.
//!
//! Defines rate limit entries, method-specific limits (INVITE, REGISTER,
//! OPTIONS, auth attempts), and an aggregate policy config.

use serde::{Deserialize, Serialize};

/// A single rate limit entry.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RateLimitEntry {
    /// Whether this limit is applied.
    #[setting(service, live)]
    pub enabled: bool,

    /// Requests one source address may send in `window_secs`; over it, it is
    /// answered 429.
    #[setting(service, live)]
    pub max_requests: u32,

    /// The window `max_requests` is counted over, in seconds (1 to 86,400).
    #[setting(service, live)]
    pub window_secs: u64,

    /// Requests allowed above the steady rate before throttling starts (at most
    /// 10,000). Unset, no burst.
    #[setting(service, live)]
    pub burst_capacity: Option<u32>,
}

impl RateLimitEntry {
    /// Validate this entry.
    ///
    /// Returns `Err` if enabled and:
    /// - `max_requests` is zero or exceeds 1,000,000
    /// - `window_secs` is zero or exceeds 86,400
    /// - `burst_capacity` exceeds 10,000
    pub fn validate(&self, context: &str) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if self.max_requests == 0 {
            return Err(format!(
                "{context}: max_requests must be greater than zero when enabled"
            ));
        }
        if self.max_requests > 1_000_000 {
            return Err(format!("{context}: max_requests must not exceed 1,000,000"));
        }
        if self.window_secs == 0 {
            return Err(format!(
                "{context}: window_secs must be greater than zero when enabled"
            ));
        }
        if self.window_secs > 86_400 {
            return Err(format!("{context}: window_secs must not exceed 86,400"));
        }
        if let Some(burst) = self.burst_capacity {
            if burst > 10_000 {
                return Err(format!("{context}: burst_capacity must not exceed 10,000"));
            }
        }
        Ok(())
    }
}

/// Per-method rate limits applied per source IP.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MethodRateLimits {
    /// INVITEs from one source address.
    #[setting(section)]
    #[serde(default = "default_invite", deserialize_with = "invite_over_default")]
    pub invite: RateLimitEntry,

    /// REGISTERs from one source address.
    #[setting(section)]
    #[serde(
        default = "default_register",
        deserialize_with = "register_over_default"
    )]
    pub register: RateLimitEntry,

    /// Every SIP message from one source address, whatever its method, despite
    /// the name: it is the SBC's general per-address gate, checked before the
    /// INVITE and REGISTER limits.
    #[setting(section)]
    #[serde(default = "default_options", deserialize_with = "options_over_default")]
    pub options: RateLimitEntry,

    /// Failed authentication retries from one source address.
    #[setting(
        unused = "failed authentication is limited by `security.max_auth_failures_per_source`"
    )]
    #[serde(
        default = "default_auth_attempts",
        deserialize_with = "auth_attempts_over_default"
    )]
    pub auth_attempts: RateLimitEntry,
}

/// A method's entry as written: each key it leaves out is that method's
/// default, not the table's (`docs/CONFIGURATION_IN_DATABASE.md` §2.10) —
/// the settings store writes the keys that differ from the default alone.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenEntry {
    enabled: Option<bool>,
    max_requests: Option<u32>,
    window_secs: Option<u64>,
    #[serde(default, deserialize_with = "written")]
    burst_capacity: Option<Option<u32>>,
}

/// A key written, even as `null`, is `Some`.
fn written<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

fn over_default<'de, D>(d: D, default: RateLimitEntry) -> Result<RateLimitEntry, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let w = WrittenEntry::deserialize(d)?;
    Ok(RateLimitEntry {
        enabled: w.enabled.unwrap_or(default.enabled),
        max_requests: w.max_requests.unwrap_or(default.max_requests),
        window_secs: w.window_secs.unwrap_or(default.window_secs),
        burst_capacity: w.burst_capacity.unwrap_or(default.burst_capacity),
    })
}

fn default_invite() -> RateLimitEntry {
    RateLimitEntry {
        enabled: true,
        max_requests: 30,
        window_secs: 60,
        burst_capacity: Some(10),
    }
}
fn default_register() -> RateLimitEntry {
    RateLimitEntry {
        enabled: true,
        max_requests: 60,
        window_secs: 3600,
        burst_capacity: Some(10),
    }
}
fn default_options() -> RateLimitEntry {
    RateLimitEntry {
        enabled: true,
        max_requests: 60,
        window_secs: 60,
        burst_capacity: Some(20),
    }
}
fn default_auth_attempts() -> RateLimitEntry {
    RateLimitEntry {
        enabled: true,
        max_requests: 10,
        window_secs: 300,
        burst_capacity: Some(3),
    }
}
fn invite_over_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<RateLimitEntry, D::Error> {
    over_default(d, default_invite())
}
fn register_over_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<RateLimitEntry, D::Error> {
    over_default(d, default_register())
}
fn options_over_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<RateLimitEntry, D::Error> {
    over_default(d, default_options())
}
fn auth_attempts_over_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<RateLimitEntry, D::Error> {
    over_default(d, default_auth_attempts())
}

impl Default for MethodRateLimits {
    fn default() -> Self {
        Self {
            invite: default_invite(),
            register: default_register(),
            options: default_options(),
            auth_attempts: default_auth_attempts(),
        }
    }
}

impl MethodRateLimits {
    /// Validate all method entries.
    pub fn validate(&self, prefix: &str) -> Result<(), String> {
        self.invite.validate(&format!("{prefix}.invite"))?;
        self.register.validate(&format!("{prefix}.register"))?;
        self.options.validate(&format!("{prefix}.options"))?;
        self.auth_attempts
            .validate(&format!("{prefix}.auth_attempts"))?;
        Ok(())
    }
}

/// Aggregate rate limiting policy configuration.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct RateLimitPolicyConfig {
    /// Apply the per-address limits under `per_ip`. Off, nothing is rate
    /// limited here (`security.max_messages_per_source` still applies).
    #[setting(service, live)]
    pub enabled: bool,

    /// Limits per source address, by kind of request.
    #[setting(section)]
    pub per_ip: MethodRateLimits,

    /// An aggregate limit across all sources.
    #[setting(
        unused = "no aggregate limiter is built; `admission.max_cps` caps calls across sources"
    )]
    pub global: RateLimitEntry,

    /// Seconds after which an address that has sent nothing is forgotten by the
    /// limiters.
    #[setting(service, live)]
    pub idle_cleanup_secs: u64,
}

impl Default for RateLimitPolicyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            per_ip: MethodRateLimits::default(),
            global: RateLimitEntry {
                enabled: true,
                max_requests: 10_000,
                window_secs: 60,
                burst_capacity: None,
            },
            idle_cleanup_secs: 300,
        }
    }
}

impl RateLimitPolicyConfig {
    /// Validate the configuration.
    ///
    /// Returns `Err` if any enabled entry fails validation.
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        self.per_ip.validate("per_ip")?;
        self.global.validate("global")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default() {
        let cfg = RateLimitPolicyConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.per_ip.invite.max_requests, 30);
        assert_eq!(cfg.per_ip.invite.window_secs, 60);
        assert_eq!(cfg.per_ip.invite.burst_capacity, Some(10));
        assert_eq!(cfg.per_ip.register.max_requests, 60);
        assert_eq!(cfg.per_ip.register.window_secs, 3600);
        assert_eq!(cfg.per_ip.options.max_requests, 60);
        assert_eq!(cfg.per_ip.options.window_secs, 60);
        assert_eq!(cfg.per_ip.auth_attempts.max_requests, 10);
        assert_eq!(cfg.per_ip.auth_attempts.window_secs, 300);
        assert_eq!(cfg.per_ip.auth_attempts.burst_capacity, Some(3));
        assert_eq!(cfg.global.max_requests, 10_000);
        assert_eq!(cfg.global.window_secs, 60);
        assert_eq!(cfg.idle_cleanup_secs, 300);
    }

    #[test]
    fn test_validate_valid() {
        assert!(RateLimitPolicyConfig::default().validate().is_ok());
    }

    #[test]
    fn test_validate_disabled_skips() {
        let cfg = RateLimitPolicyConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_zero_max_requests() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.per_ip.invite.max_requests = 0;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("max_requests"));
        assert!(err.contains("invite"));
    }

    #[test]
    fn test_validate_excessive_max_requests() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.global.max_requests = 1_000_001;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("max_requests"));
    }

    #[test]
    fn test_validate_zero_window() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.per_ip.register.window_secs = 0;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("window_secs"));
    }

    #[test]
    fn test_validate_excessive_window() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.per_ip.options.window_secs = 86_401;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("window_secs"));
    }

    #[test]
    fn test_validate_excessive_burst() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.per_ip.auth_attempts.burst_capacity = Some(10_001);
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("burst_capacity"));
    }

    #[test]
    fn test_validate_disabled_entry_skips() {
        let mut cfg = RateLimitPolicyConfig::default();
        cfg.per_ip.invite.enabled = false;
        cfg.per_ip.invite.max_requests = 0; // would be invalid if enabled
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_boundary_values() {
        let mut cfg = RateLimitPolicyConfig::default();

        cfg.global.max_requests = 1_000_000;
        assert!(cfg.validate().is_ok());

        cfg.global.window_secs = 86_400;
        assert!(cfg.validate().is_ok());

        cfg.per_ip.invite.burst_capacity = Some(10_000);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_serde_roundtrip() {
        let cfg = RateLimitPolicyConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: RateLimitPolicyConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }
}
