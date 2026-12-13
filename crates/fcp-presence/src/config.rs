//! Configuration for the presence service.

use serde::{Deserialize, Serialize};

/// `[presence]`: SUBSCRIBE, PUBLISH and NOTIFY for presence and BLF.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresenceConfig {
    /// Run the presence service on this node: SUBSCRIBE and PUBLISH are
    /// answered and watchers notified. Off by default.
    #[setting(service, live = "requests")]
    #[serde(default)]
    pub enabled: bool,

    /// Seconds a subscription lasts when the SUBSCRIBE names no expiry.
    /// Default: 3600.
    #[setting(service, live)]
    #[serde(default = "default_subscription_expiry")]
    pub default_subscription_expiry_secs: u32,

    /// Subscriptions the node holds at most, every presentity's together:
    /// past it a new one is answered 503 with Retry-After. Zero is no
    /// limit. Default: 0.
    #[setting(service, live)]
    #[serde(default)]
    pub max_subscriptions: usize,

    /// Watchers one presentity may have; zero is no limit. Default: 100.
    #[setting(service, live)]
    #[serde(default = "default_max_watchers")]
    pub max_watchers_per_presentity: usize,

    /// Presentities the node tracks at once; past it a new one is refused.
    /// Default: 10000.
    #[setting(service, live)]
    #[serde(default = "default_max_presentities")]
    pub max_presentities: usize,

    /// Show a person as on the phone while they are in a call. Default:
    /// on.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub auto_phone_state: bool,

    /// The longest a PUBLISH lasts, in seconds; a device asking for more
    /// gets this. Default: 3600.
    #[setting(service, live)]
    #[serde(default = "default_max_publish_expiry")]
    pub max_publish_expiry_secs: u32,

    /// Seconds between sweeps of expired watchers and publications.
    /// Default: 60.
    #[setting(service, live)]
    #[serde(default = "default_cleanup_interval")]
    pub cleanup_interval_secs: u64,

    /// Milliseconds a NOTIFY waits after a change, so changes close
    /// together go as one. Default: 50.
    #[setting(service, live)]
    #[serde(default = "default_notify_delay")]
    pub notify_delay_ms: u64,

    /// The shortest subscription granted, in seconds; a SUBSCRIBE asking
    /// for less gets this. Default: 60.
    #[setting(service, live)]
    #[serde(default = "default_min_subscription_expiry")]
    pub min_subscription_expiry_secs: u32,

    /// The longest subscription granted, in seconds; a SUBSCRIBE asking
    /// for more gets this. Default: 86400.
    #[setting(service, live)]
    #[serde(default = "default_max_subscription_expiry")]
    pub max_subscription_expiry_secs: u32,

    /// The shortest a PUBLISH lasts, in seconds; a device asking for less
    /// gets this. Default: 60.
    #[setting(service, live)]
    #[serde(default = "default_min_publish_expiry")]
    pub min_publish_expiry_secs: u32,

    /// Answer subscriptions to the watcher-info event package
    /// (`presence.winfo`, RFC 3857). Default: off.
    #[setting(service, live)]
    #[serde(default)]
    pub winfo_enabled: bool,

    /// Compose one presence from all of a person's devices' publications.
    /// Default: off.
    #[setting(service, live)]
    #[serde(default)]
    pub composition_enabled: bool,

    /// Times a NOTIFY that failed is sent again. Default: 3.
    #[setting(service, live)]
    #[serde(default = "default_max_notify_retries")]
    pub max_notify_retries: u32,

    /// Milliseconds before a failed NOTIFY's first retry, doubled each
    /// time. Default: 1000.
    #[setting(service, live)]
    #[serde(default = "default_notify_retry_base_delay_ms")]
    pub notify_retry_base_delay_ms: u64,

    /// The longest wait between NOTIFY retries, in milliseconds. Default:
    /// 30000.
    #[setting(service, live)]
    #[serde(default = "default_notify_retry_max_delay_ms")]
    pub notify_retry_max_delay_ms: u64,

    /// SUBSCRIBEs a minute one source address may send. Default: 20.
    #[setting(service, live)]
    #[serde(default = "default_subscribe_rate_limit_per_ip")]
    pub subscribe_rate_limit_per_ip: u32,

    /// SUBSCRIBEs a minute for one presentity, from every watcher together.
    /// Default: 50.
    #[setting(service, live)]
    #[serde(default = "default_subscribe_rate_limit_per_aor")]
    pub subscribe_rate_limit_per_aor: u32,

    /// PUBLISHes a minute one source address may send. Default: 30.
    #[setting(service, live)]
    #[serde(default = "default_publish_rate_limit_per_ip")]
    pub publish_rate_limit_per_ip: u32,

    /// PUBLISHes a minute for one presentity, from every source together.
    /// Default: 60.
    #[setting(service, live)]
    #[serde(default = "default_publish_rate_limit_per_aor")]
    pub publish_rate_limit_per_aor: u32,

    /// Percent of a publication's lifetime after which an expiry warning
    /// event is raised. Default: 80.
    #[setting(service, live)]
    #[serde(default = "default_publish_expiry_warn_threshold_pct")]
    pub publish_expiry_warn_threshold_pct: u8,

    /// Presence across domains; never read.
    #[setting(
        unused = "nothing subscribes to a remote domain: the federation manager is built and never given a subscription"
    )]
    #[serde(default)]
    pub federation: crate::federation::FederationConfig,
}

fn default_subscription_expiry() -> u32 {
    3600
}

fn default_max_watchers() -> usize {
    100
}

fn default_max_presentities() -> usize {
    10000
}

fn default_true() -> bool {
    true
}

fn default_max_publish_expiry() -> u32 {
    3600
}

fn default_cleanup_interval() -> u64 {
    60
}

fn default_notify_delay() -> u64 {
    50
}

fn default_min_subscription_expiry() -> u32 {
    60
}

fn default_max_subscription_expiry() -> u32 {
    86400
}

fn default_min_publish_expiry() -> u32 {
    60
}

fn default_max_notify_retries() -> u32 {
    3
}

fn default_notify_retry_base_delay_ms() -> u64 {
    1000
}

fn default_notify_retry_max_delay_ms() -> u64 {
    30000
}

fn default_subscribe_rate_limit_per_ip() -> u32 {
    20
}

fn default_subscribe_rate_limit_per_aor() -> u32 {
    50
}

fn default_publish_rate_limit_per_ip() -> u32 {
    30
}

fn default_publish_rate_limit_per_aor() -> u32 {
    60
}

fn default_publish_expiry_warn_threshold_pct() -> u8 {
    80
}

impl PresenceConfig {
    /// Validate configuration constraints and auto-correct invalid values.
    ///
    /// Returns a list of warning messages for any corrections made.
    /// This is fail-open: invalid values are corrected rather than rejected.
    pub fn validate(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();

        // Subscription expiry ordering
        if self.min_subscription_expiry_secs > self.max_subscription_expiry_secs {
            warnings.push(format!(
                "min_subscription_expiry ({}) > max_subscription_expiry ({}), swapping",
                self.min_subscription_expiry_secs, self.max_subscription_expiry_secs
            ));
            std::mem::swap(
                &mut self.min_subscription_expiry_secs,
                &mut self.max_subscription_expiry_secs,
            );
        }

        // Clamp default subscription expiry to [min, max]
        let clamped = self.default_subscription_expiry_secs.clamp(
            self.min_subscription_expiry_secs,
            self.max_subscription_expiry_secs,
        );
        if clamped != self.default_subscription_expiry_secs {
            warnings.push(format!(
                "default_subscription_expiry ({}) outside [{}, {}], clamped to {}",
                self.default_subscription_expiry_secs,
                self.min_subscription_expiry_secs,
                self.max_subscription_expiry_secs,
                clamped,
            ));
            self.default_subscription_expiry_secs = clamped;
        }

        // PUBLISH expiry ordering
        if self.min_publish_expiry_secs > self.max_publish_expiry_secs {
            warnings.push(format!(
                "min_publish_expiry ({}) > max_publish_expiry ({}), swapping",
                self.min_publish_expiry_secs, self.max_publish_expiry_secs
            ));
            std::mem::swap(
                &mut self.min_publish_expiry_secs,
                &mut self.max_publish_expiry_secs,
            );
        }

        // Rate limits must be > 0
        for (name, val) in [
            (
                "subscribe_rate_limit_per_ip",
                &mut self.subscribe_rate_limit_per_ip,
            ),
            (
                "subscribe_rate_limit_per_aor",
                &mut self.subscribe_rate_limit_per_aor,
            ),
            (
                "publish_rate_limit_per_ip",
                &mut self.publish_rate_limit_per_ip,
            ),
            (
                "publish_rate_limit_per_aor",
                &mut self.publish_rate_limit_per_aor,
            ),
        ] {
            if *val == 0 {
                warnings.push(format!("{name} is 0, setting to 1"));
                *val = 1;
            }
        }

        // Retry backoff ordering
        if self.notify_retry_base_delay_ms > self.notify_retry_max_delay_ms {
            warnings.push(format!(
                "notify_retry_base_delay_ms ({}) > notify_retry_max_delay_ms ({}), swapping",
                self.notify_retry_base_delay_ms, self.notify_retry_max_delay_ms
            ));
            std::mem::swap(
                &mut self.notify_retry_base_delay_ms,
                &mut self.notify_retry_max_delay_ms,
            );
        }

        // Max presentities must be > 0
        if self.max_presentities == 0 {
            warnings.push("max_presentities is 0, setting to 1".to_string());
            self.max_presentities = 1;
        }

        warnings
    }
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_subscription_expiry_secs: default_subscription_expiry(),
            max_subscriptions: 0,
            max_watchers_per_presentity: default_max_watchers(),
            max_presentities: default_max_presentities(),
            auto_phone_state: default_true(),
            max_publish_expiry_secs: default_max_publish_expiry(),
            cleanup_interval_secs: default_cleanup_interval(),
            notify_delay_ms: default_notify_delay(),
            min_subscription_expiry_secs: default_min_subscription_expiry(),
            max_subscription_expiry_secs: default_max_subscription_expiry(),
            min_publish_expiry_secs: default_min_publish_expiry(),
            winfo_enabled: false,
            composition_enabled: false,
            max_notify_retries: default_max_notify_retries(),
            notify_retry_base_delay_ms: default_notify_retry_base_delay_ms(),
            notify_retry_max_delay_ms: default_notify_retry_max_delay_ms(),
            subscribe_rate_limit_per_ip: default_subscribe_rate_limit_per_ip(),
            subscribe_rate_limit_per_aor: default_subscribe_rate_limit_per_aor(),
            publish_rate_limit_per_ip: default_publish_rate_limit_per_ip(),
            publish_rate_limit_per_aor: default_publish_rate_limit_per_aor(),
            publish_expiry_warn_threshold_pct: default_publish_expiry_warn_threshold_pct(),
            federation: crate::federation::FederationConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_swaps_inverted_subscription_expiry() {
        let mut config = PresenceConfig {
            min_subscription_expiry_secs: 7200,
            max_subscription_expiry_secs: 3600,
            default_subscription_expiry_secs: 5000,
            ..Default::default()
        };
        let warnings = config.validate();
        assert!(!warnings.is_empty());
        assert_eq!(config.min_subscription_expiry_secs, 3600);
        assert_eq!(config.max_subscription_expiry_secs, 7200);
    }

    #[test]
    fn test_validate_swaps_inverted_publish_expiry() {
        let mut config = PresenceConfig {
            min_publish_expiry_secs: 7200,
            max_publish_expiry_secs: 3600,
            ..Default::default()
        };
        let warnings = config.validate();
        assert!(warnings.iter().any(|w| w.contains("min_publish_expiry")));
        assert_eq!(config.min_publish_expiry_secs, 3600);
        assert_eq!(config.max_publish_expiry_secs, 7200);
    }

    #[test]
    fn test_validate_clamps_default_expiry_to_range() {
        let mut config = PresenceConfig {
            min_subscription_expiry_secs: 100,
            max_subscription_expiry_secs: 200,
            default_subscription_expiry_secs: 3600,
            ..Default::default()
        };
        let warnings = config.validate();
        assert!(warnings
            .iter()
            .any(|w| w.contains("default_subscription_expiry")));
        assert_eq!(config.default_subscription_expiry_secs, 200);

        // Below min
        let mut config2 = PresenceConfig {
            min_subscription_expiry_secs: 500,
            max_subscription_expiry_secs: 1000,
            default_subscription_expiry_secs: 100,
            ..Default::default()
        };
        config2.validate();
        assert_eq!(config2.default_subscription_expiry_secs, 500);
    }

    #[test]
    fn test_validate_fixes_zero_rate_limits() {
        let mut config = PresenceConfig {
            subscribe_rate_limit_per_ip: 0,
            subscribe_rate_limit_per_aor: 0,
            publish_rate_limit_per_ip: 0,
            publish_rate_limit_per_aor: 0,
            ..Default::default()
        };
        let warnings = config.validate();
        assert_eq!(warnings.len(), 4);
        assert_eq!(config.subscribe_rate_limit_per_ip, 1);
        assert_eq!(config.subscribe_rate_limit_per_aor, 1);
        assert_eq!(config.publish_rate_limit_per_ip, 1);
        assert_eq!(config.publish_rate_limit_per_aor, 1);
    }

    #[test]
    fn test_validate_swaps_inverted_retry_delays() {
        let mut config = PresenceConfig {
            notify_retry_base_delay_ms: 30000,
            notify_retry_max_delay_ms: 1000,
            ..Default::default()
        };
        let warnings = config.validate();
        assert!(warnings
            .iter()
            .any(|w| w.contains("notify_retry_base_delay_ms")));
        assert_eq!(config.notify_retry_base_delay_ms, 1000);
        assert_eq!(config.notify_retry_max_delay_ms, 30000);
    }

    #[test]
    fn test_validate_fixes_zero_max_presentities() {
        let mut config = PresenceConfig {
            max_presentities: 0,
            ..Default::default()
        };
        let warnings = config.validate();
        assert!(warnings.iter().any(|w| w.contains("max_presentities")));
        assert_eq!(config.max_presentities, 1);
    }

    #[test]
    fn test_validate_valid_config_no_warnings() {
        let mut config = PresenceConfig::default();
        let warnings = config.validate();
        assert!(
            warnings.is_empty(),
            "Default config should have no warnings: {:?}",
            warnings
        );
    }
}
