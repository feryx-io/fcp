//! NAT traversal configuration for the SBC.
//!
//! Controls the media relay's port range and SDP rewriting.

use serde::{Deserialize, Serialize};

/// NAT traversal configuration.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct NatConfig {
    /// Relay media through this SBC (with `rewrite_sdp`) and write
    /// `external_ip` into SDP. On by default.
    #[setting(service, live = "calls")]
    pub enabled: bool,

    /// The public address written into SDP when `enabled`. Unset or empty, the
    /// address the node finds for itself. Taken by new calls, and by NAT
    /// turned on while the node runs.
    #[setting(node, live = "calls")]
    pub external_ip: Option<String>,

    /// First UDP port of the media relay's range. Default: 10000.
    #[setting(node, live = "calls")]
    pub rtp_port_start: u16,

    /// Last UDP port of the media relay's range, inclusive. Default: 20000.
    #[setting(node, live = "calls")]
    pub rtp_port_end: u16,

    /// Rewrite SDP to send media through this SBC; needs `enabled`. Off, media
    /// flows between the endpoints. On by default.
    #[setting(service, live = "calls")]
    pub rewrite_sdp: bool,

    /// Convert between codecs when the two legs share none, in the relay. Off
    /// by default.
    #[setting(service, live = "calls")]
    #[serde(default)]
    pub enable_transcoding: bool,

    /// Detect and relay DTMF (RFC 2833 and in-band) in the relay. Off by
    /// default.
    #[setting(service, live = "calls")]
    #[serde(default)]
    pub enable_dtmf: bool,
}

impl Default for NatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            external_ip: None,
            rtp_port_start: 10000,
            rtp_port_end: 20000,
            rewrite_sdp: true,
            enable_transcoding: false,
            enable_dtmf: false,
        }
    }
}

impl NatConfig {
    /// Validate the configuration.
    ///
    /// Returns `Err` if:
    /// - `rtp_port_end` <= `rtp_port_start`
    /// - Port range start is below 1024
    /// - Port range contains fewer than 100 ports
    /// - `external_ip` is set but empty or contains CR/LF
    pub fn validate(&self) -> Result<(), String> {
        if self.rtp_port_end <= self.rtp_port_start {
            return Err("rtp_port_end must be greater than rtp_port_start".into());
        }
        if self.rtp_port_start < 1024 {
            return Err("rtp_port_start must be at least 1024".into());
        }
        let range = (self.rtp_port_end as u32) - (self.rtp_port_start as u32);
        if range < 100 {
            return Err("RTP port range must contain at least 100 ports".into());
        }
        if let Some(ref ip) = self.external_ip {
            if ip.is_empty() {
                return Err("external_ip must not be empty when set".into());
            }
            if ip.contains('\r') || ip.contains('\n') {
                return Err("external_ip must not contain CR/LF characters".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default() {
        let cfg = NatConfig::default();
        assert!(cfg.enabled);
        assert!(cfg.external_ip.is_none());
        assert_eq!(cfg.rtp_port_start, 10000);
        assert_eq!(cfg.rtp_port_end, 20000);
        assert!(cfg.rewrite_sdp);
        assert!(!cfg.enable_transcoding);
        assert!(!cfg.enable_dtmf);
    }

    #[test]
    fn test_validate_valid() {
        assert!(NatConfig::default().validate().is_ok());
    }

    #[test]
    fn test_validate_port_range_inverted() {
        let cfg = NatConfig {
            rtp_port_start: 20000,
            rtp_port_end: 10000,
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("rtp_port_end"));
    }

    #[test]
    fn test_validate_port_range_equal() {
        let cfg = NatConfig {
            rtp_port_start: 10000,
            rtp_port_end: 10000,
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("rtp_port_end"));
    }

    #[test]
    fn test_validate_port_below_1024() {
        let cfg = NatConfig {
            rtp_port_start: 1023,
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("1024"));
    }

    #[test]
    fn test_validate_port_range_too_small() {
        let cfg = NatConfig {
            rtp_port_start: 10000,
            rtp_port_end: 10099, // only 99 ports
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("100 ports"));
    }

    #[test]
    fn test_validate_empty_external_ip() {
        let cfg = NatConfig {
            external_ip: Some(String::new()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("external_ip"));
    }

    #[test]
    fn test_validate_crlf_external_ip() {
        let cfg = NatConfig {
            external_ip: Some("bad\r\nip".into()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("CR/LF"));
    }

    #[test]
    fn test_validate_boundary_values() {
        let mut cfg = NatConfig {
            rtp_port_start: 10000,
            rtp_port_end: 10100,
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());

        // Port start at 1024 is valid
        cfg.rtp_port_start = 1024;
        cfg.rtp_port_end = 1200;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_serde_roundtrip() {
        let cfg = NatConfig {
            external_ip: Some("203.0.113.1".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: NatConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_default_media_flags_false() {
        let cfg = NatConfig::default();
        assert!(
            !cfg.enable_transcoding,
            "enable_transcoding must default to false"
        );
        assert!(!cfg.enable_dtmf, "enable_dtmf must default to false");
    }

    #[test]
    fn test_serde_roundtrip_media_flags() {
        let cfg = NatConfig {
            enable_transcoding: true,
            enable_dtmf: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: NatConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
        assert!(deserialized.enable_transcoding);
        assert!(deserialized.enable_dtmf);
    }
}
