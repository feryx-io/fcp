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
    pub invite: RateLimitEntry,

    /// REGISTERs from one source address.
    #[setting(section)]
    pub register: RateLimitEntry,

    /// Every SIP message from one source address, whatever its method, despite
    /// the name: it is the SBC's general per-address gate, checked before the
    /// INVITE and REGISTER limits.
    #[setting(section)]
    pub options: RateLimitEntry,

    /// Failed authentication retries from one source address.
    #[setting(
        unused = "failed authentication is limited by `security.max_auth_failures_per_source`"
    )]
    pub auth_attempts: RateLimitEntry,
}

impl Default for MethodRateLimits {
    fn default() -> Self {
        Self {
            invite: RateLimitEntry {
                enabled: true,
                max_requests: 30,
                window_secs: 60,
                burst_capacity: Some(10),
            },
            register: RateLimitEntry {
                enabled: true,
                max_requests: 60,
                window_secs: 3600,
                burst_capacity: Some(10),
            },
            options: RateLimitEntry {
                enabled: true,
                max_requests: 60,
                window_secs: 60,
                burst_capacity: Some(20),
            },
            auth_attempts: RateLimitEntry {
                enabled: true,
                max_requests: 10,
                window_secs: 300,
                burst_capacity: Some(3),
            },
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
