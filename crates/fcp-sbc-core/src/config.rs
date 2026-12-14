//! Aggregate SBC configuration.
//!
//! `SbcConfig` combines the B2BUA config with all SBC-specific sub-configs
//! (admission, rate limiting, security, trunks, NAT, SIPREC, metrics)
//! into a single top-level struct.

use std::collections::HashSet;
use std::net::SocketAddr;

use fcp_b2bua_core::forking::ForkingConfig;
use fcp_b2bua_core::media_anchoring::{MediaAnchoringConfig, MediaAnchoringMode};
use fcp_b2bua_core::session::{B2buaConfig, SessionTimerConfig};
use fcp_b2bua_core::topology::{TopologyHidingConfig, TopologyHidingMode};
use fcp_b2bua_core::transfer::TransferConfig;
use fcp_core::transport::TransportType;
use fcp_core::TenantId;
use serde::{Deserialize, Serialize};

use crate::admission::AdmissionConfig;
use crate::hmr::HeaderManipulationConfig;
use crate::lcr::LcrConfig;
use crate::metrics::SbcMetricsConfig;
use crate::nat::NatConfig;
use crate::rate_limit::RateLimitPolicyConfig;
use crate::security::SecurityConfig;
use crate::siprec::SiprecConfig;
use crate::stir_shaken::StirShakenConfig;
use crate::trunk::TrunkConfig;

/// Optional storage configuration for CDR persistence.
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbcStorageConfig {
    /// Use the database: CDRs are stored or shipped, and trunks and the shared
    /// sections are read from it. Off (the default), the SBC runs on its file
    /// alone and keeps no records.
    #[setting(bootstrap)]
    #[serde(default)]
    pub enabled: bool,

    /// The PostgreSQL database, when `enabled`. Default:
    /// `postgresql://localhost/fcp`.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "default_storage_database_url")]
    pub database_url: String,

    /// The CDR pipeline's node side: where records are spooled and where they
    /// ship (`docs/CDR_PIPELINE.md`).
    #[setting(section)]
    #[serde(default)]
    pub cdr: fcp_cdr::NodeConfig,

    /// A streaming read replica (hot standby) that configuration reads are
    /// served from while it is healthy; writes always go to `database_url`.
    /// Unset, every read goes to the primary (`docs/MULTI_REGION.md`).
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub read_replica_url: Option<String>,

    /// Replication lag in seconds beyond which reads go back to the primary;
    /// also the read-after-write window. Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_max_replica_lag_secs")]
    pub max_replica_lag_secs: u64,
}

fn default_max_replica_lag_secs() -> u64 {
    5
}

fn default_storage_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}

impl Default for SbcStorageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            database_url: default_storage_database_url(),
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            cdr: fcp_cdr::NodeConfig::default(),
        }
    }
}

/// Emergency calling at the SBC (`docs/E911_BLOCK_2.md` §6.2).
#[fcp_settings_macros::section]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct E911Config {
    /// Edges whose `X-FCP-Caller-*` and `X-FCP-Client-Address` headers are
    /// believed: addresses or CIDR ranges. Empty, none are.
    #[setting(service, live)]
    pub trusted_edges: Vec<String>,

    /// Tell the next hop (the call manager) where each caller is, as
    /// `X-FCP-Client-Address`. An SBC that fronts phones should: without it the
    /// call manager sees only the SBC's own address, and a device that moves
    /// cannot be placed by network. Off by default.
    #[setting(service, live)]
    pub vouch_client_address: bool,
}

/// Top-level SBC configuration.
///
/// Aggregates the B2BUA config (from `fcp-b2bua-core`) with all SBC-specific
/// sub-configurations. The default uses SBC-tuned B2BUA settings (full
/// topology hiding, always anchor media, single forking, SBC transfer
/// defaults).
#[fcp_settings_macros::section]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct SbcConfig {
    /// How calls are bridged: topology hiding, media anchoring, forking,
    /// transfer and session timers. The SBC's own defaults (full hiding,
    /// media always anchored, session timers on) apply only when the table
    /// is absent: a file that writes `[core.b2bua]` gets the plain B2BUA
    /// default for every key it leaves out.
    #[setting(section)]
    pub b2bua: B2buaConfig,

    /// Call admission: how many calls, calls a second and registrations this
    /// node takes, and what it answers when full.
    #[setting(section)]
    pub admission: AdmissionConfig,

    /// Per-source rate limits on SIP requests, answered 429 when exceeded.
    #[setting(section)]
    pub rate_limit: RateLimitPolicyConfig,

    /// What the SBC refuses at its SIP ports: oversized and malformed messages,
    /// floods from one address, repeated failed authentication.
    #[setting(section)]
    pub security: SecurityConfig,

    /// The carriers' trunks this SBC routes to and takes calls from.
    #[setting(
        content = "the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a)"
    )]
    pub trunks: Vec<TrunkConfig>,

    /// Media relay and NAT: the RTP port range, the public address written into
    /// SDP, transcoding and DTMF.
    #[setting(section)]
    pub nat: NatConfig,

    /// Call recording: SIPREC to recording servers, and local capture to files.
    #[setting(section)]
    pub siprec: SiprecConfig,

    /// Operational metrics: snapshot interval and per-trunk quality tracking.
    #[setting(section)]
    pub metrics: SbcMetricsConfig,

    /// The SBC's SIP domain: the realm sites' links register under and the
    /// domain the registrar serves. Required; the configuration is reported
    /// invalid when empty.
    #[setting(service, live)]
    pub external_domain: String,

    /// The transports this SBC serves. `Udp` and `Tcp` are served on
    /// `--bind` only when listed, so an edge for TLS and secure WebSocket
    /// alone leaves them out and its plaintext port is closed. `Tls`, `Ws`
    /// and `Wss` are served on `tls_bind`, `ws_bind` and `wss_bind`, and
    /// listing one whose bind is unset is refused. Without `Udp` the SBC
    /// does no UDP at all, toward trunks either; without `Tcp` it still
    /// opens TCP connections toward trunks, and only listens for none.
    #[setting(
        node,
        restart = "the UDP and TCP listeners are bound at startup",
        because = socket
    )]
    pub transports: Vec<TransportType>,

    /// Least-cost routing across trunks by destination prefix.
    #[setting(section)]
    #[serde(default)]
    pub lcr: LcrConfig,

    /// Header manipulation rules applied to SIP messages to and from trunks.
    #[setting(section)]
    #[serde(default)]
    pub header_manipulation: HeaderManipulationConfig,

    /// Emergency calling at the SBC (`docs/E911_BLOCK_2.md` §6.2): which edges'
    /// location headers are believed, and whether to vouch for callers'
    /// addresses.
    #[setting(section)]
    #[serde(default)]
    pub e911: E911Config,

    /// The database: CDR persistence, trunks and the sections shared through
    /// the configuration store.
    #[setting(section)]
    #[serde(default)]
    pub storage: SbcStorageConfig,

    /// STIR/SHAKEN: verifying callers' Identity headers on inbound calls and
    /// signing outbound ones (RFC 8224/8225/8588).
    #[setting(section)]
    #[serde(default)]
    pub stir_shaken: StirShakenConfig,

    /// Address SIP over TLS listens on, e.g. `0.0.0.0:5061`. Unset, no TLS
    /// listener. `--tls-bind` wins over it.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_bind: Option<String>,

    /// PEM certificate chain the TLS and WSS listeners present. `--tls-cert`
    /// wins over it.
    #[setting(node, live = "connections", format = "path")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_cert: Option<String>,

    /// PEM private key for `tls_cert`. `--tls-key` wins over it.
    #[setting(node, live = "connections", format = "path")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_key: Option<String>,

    /// Address SIP over WebSocket listens on, e.g. `0.0.0.0:5080`. Unset, no WS
    /// listener. `--ws-bind` wins over it.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws_bind: Option<String>,

    /// Address SIP over secure WebSocket listens on, e.g. `0.0.0.0:5081`; needs
    /// `tls_cert` and `tls_key`. Unset, no WSS listener. `--wss-bind` wins over
    /// it.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wss_bind: Option<String>,

    /// The tenant a call or registration is taken to be in when it cannot be
    /// resolved to a named one. Default: the nil tenant.
    #[setting(
        platform,
        restart = "where unresolved calls and registrations are filed: what is already under it stays there", because = store
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: TenantId,
}

fn default_tenant_id() -> TenantId {
    TenantId::nil()
}

impl Default for SbcConfig {
    fn default() -> Self {
        Self {
            b2bua: B2buaConfig {
                topology_hiding: TopologyHidingConfig {
                    mode: TopologyHidingMode::Full,
                    hide_via: true,
                    hide_record_route: true,
                    hide_contact: true,
                    local_domain: None,
                    hide_user_agent: true,
                    custom_user_agent: None,
                },
                media_anchoring: MediaAnchoringConfig {
                    mode: MediaAnchoringMode::Always,
                    anchor_for_nat: true,
                    anchor_for_recording: true,
                    anchor_for_dtmf: true,
                    anchor_for_transcoding: true,
                    rewrite_sdp_connection: true,
                },
                forking: ForkingConfig::sbc_defaults(),
                transfer: TransferConfig::sbc_defaults(),
                max_forwards: 70,
                relay_provisional_responses: true,
                insert_record_route: true,
                session_timer: SessionTimerConfig {
                    enabled: true,
                    session_expires_secs: 1800,
                    min_se_secs: 90,
                },
                max_extension_digits: 6,
                voicemail_server_uri: None,
                conference_server_uri: None,
                conference_node_capacity: 0,
                conference_webinar_stage_share:
                    fcp_b2bua_core::session::default_webinar_stage_share(),
                conference_migration: true,
                cloud_edge_uri: None,
            },
            admission: AdmissionConfig::default(),
            rate_limit: RateLimitPolicyConfig::default(),
            security: SecurityConfig::default(),
            trunks: Vec::new(),
            nat: NatConfig::default(),
            siprec: SiprecConfig::default(),
            metrics: SbcMetricsConfig::default(),
            lcr: LcrConfig::default(),
            external_domain: String::new(),
            transports: vec![TransportType::Udp, TransportType::Tcp],
            header_manipulation: HeaderManipulationConfig::default(),
            e911: E911Config::default(),
            stir_shaken: StirShakenConfig::default(),
            storage: SbcStorageConfig::default(),
            tls_bind: None,
            tls_cert: None,
            tls_key: None,
            ws_bind: None,
            wss_bind: None,
            default_tenant_id: default_tenant_id(),
        }
    }
}

impl SbcConfig {
    /// Validate the full SBC configuration.
    ///
    /// Delegates to all sub-config `validate()` methods and additionally
    /// checks:
    /// - `external_domain` is non-empty and contains no CR/LF
    /// - `transports` is non-empty
    /// - Trunk names are unique
    pub fn validate(&self) -> Result<(), String> {
        // B2BUA sub-configs
        self.b2bua.topology_hiding.validate()?;
        self.b2bua.forking.validate()?;
        self.b2bua.transfer.validate()?;
        self.b2bua.validate_max_forwards()?;
        self.b2bua.session_timer.validate()?;

        // SBC sub-configs
        self.admission.validate()?;
        self.rate_limit.validate()?;
        self.security.validate()?;
        self.nat.validate()?;
        self.siprec.validate()?;
        self.metrics.validate()?;

        self.header_manipulation.validate()?;
        self.stir_shaken.validate()?;

        // A route's trunk is not looked for among `trunks`: the trunks move
        // to the table (C9a), and a route may price any of the platform's
        // (C9f1). One naming no trunk this node knows matches nothing.
        self.lcr.validate()?;

        for (i, trunk) in self.trunks.iter().enumerate() {
            trunk.validate().map_err(|e| format!("trunks[{i}]: {e}"))?;
        }

        // Check trunk name uniqueness
        let mut seen_names = HashSet::new();
        for trunk in &self.trunks {
            if !seen_names.insert(&trunk.name) {
                return Err(format!("duplicate trunk name: {:?}", trunk.name));
            }
        }

        if self.external_domain.is_empty() {
            return Err("external_domain must not be empty".into());
        }
        if self.external_domain.contains('\r') || self.external_domain.contains('\n') {
            return Err("external_domain must not contain CR/LF characters".into());
        }

        if self.transports.is_empty() {
            return Err("transports must not be empty".into());
        }
        for (transport, bind, name) in [
            (TransportType::Tls, &self.tls_bind, "tls_bind"),
            (TransportType::Ws, &self.ws_bind, "ws_bind"),
            (TransportType::Wss, &self.wss_bind, "wss_bind"),
        ] {
            if self.transports.contains(&transport) && bind.is_none() {
                return Err(format!(
                    "transports lists {transport:?}, but {name} is unset: there is nothing to serve it on"
                ));
            }
        }

        // TLS: if any TLS field is set, all three must be provided
        let tls_fields = [
            self.tls_bind.is_some(),
            self.tls_cert.is_some(),
            self.tls_key.is_some(),
        ];
        let tls_count = tls_fields.iter().filter(|&&v| v).count();
        if tls_count > 0 && tls_count < 3 {
            return Err("TLS requires all three fields: tls_bind, tls_cert, and tls_key".into());
        }
        if let Some(ref bind) = self.tls_bind {
            if bind.parse::<SocketAddr>().is_err() {
                return Err(format!(
                    "tls_bind is not a valid socket address: {:?}",
                    bind
                ));
            }
        }
        if let Some(ref bind) = self.ws_bind {
            if bind.parse::<SocketAddr>().is_err() {
                return Err(format!("ws_bind is not a valid socket address: {:?}", bind));
            }
        }
        if let Some(ref bind) = self.wss_bind {
            if bind.parse::<SocketAddr>().is_err() {
                return Err(format!(
                    "wss_bind is not a valid socket address: {:?}",
                    bind
                ));
            }
            if self.tls_cert.is_none() || self.tls_key.is_none() {
                return Err("WSS requires tls_cert and tls_key".into());
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> SbcConfig {
        SbcConfig {
            external_domain: "sbc.example.com".into(),
            ..Default::default()
        }
    }

    #[test]
    fn test_default() {
        let cfg = SbcConfig::default();
        // B2BUA is SBC-tuned
        assert_eq!(cfg.b2bua.topology_hiding.mode, TopologyHidingMode::Full);
        assert!(cfg.b2bua.topology_hiding.hide_via);
        assert_eq!(cfg.b2bua.media_anchoring.mode, MediaAnchoringMode::Always);
        assert_eq!(cfg.b2bua.max_forwards, 70);
        assert!(cfg.b2bua.relay_provisional_responses);
        assert!(cfg.b2bua.insert_record_route);

        // Session timer: SBC default has it enabled
        assert!(cfg.b2bua.session_timer.enabled);
        assert_eq!(cfg.b2bua.session_timer.session_expires_secs, 1800);
        assert_eq!(cfg.b2bua.session_timer.min_se_secs, 90);

        // SBC defaults
        assert!(cfg.trunks.is_empty());
        assert!(cfg.external_domain.is_empty());
        assert_eq!(cfg.transports, vec![TransportType::Udp, TransportType::Tcp]);
    }

    #[test]
    fn test_validate_valid() {
        assert!(valid_config().validate().is_ok());
    }

    #[test]
    fn test_validate_with_trunks() {
        let mut cfg = valid_config();
        cfg.trunks = vec![
            TrunkConfig {
                name: "carrier-a".into(),
                hosts: vec!["sip.carrier-a.com".into()],
                ..Default::default()
            },
            TrunkConfig {
                name: "carrier-b".into(),
                hosts: vec!["sip.carrier-b.com".into()],
                ..Default::default()
            },
        ];
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_duplicate_trunk_names() {
        let mut cfg = valid_config();
        cfg.trunks = vec![
            TrunkConfig {
                name: "carrier-a".into(),
                hosts: vec!["sip.carrier-a.com".into()],
                ..Default::default()
            },
            TrunkConfig {
                name: "carrier-a".into(),
                hosts: vec!["sip2.carrier-a.com".into()],
                ..Default::default()
            },
        ];
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("duplicate trunk name"));
    }

    #[test]
    fn test_validate_empty_external_domain() {
        let cfg = SbcConfig::default();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("external_domain"));
    }

    #[test]
    fn test_validate_crlf_external_domain() {
        let mut cfg = valid_config();
        cfg.external_domain = "bad\r\ndomain".into();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("CR/LF"));
    }

    #[test]
    fn test_validate_empty_transports() {
        let mut cfg = valid_config();
        cfg.transports.clear();
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("transports"));
    }

    #[test]
    fn a_transport_listed_needs_somewhere_to_be_served() {
        // `transports` (`docs/SETTINGS_AUDIT.md` D6).
        let mut cfg = valid_config();
        cfg.transports = vec![TransportType::Tls];
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("tls_bind"), "{err}");
        cfg.tls_bind = Some("0.0.0.0:5061".into());
        cfg.tls_cert = Some("/certs/sbc.pem".into());
        cfg.tls_key = Some("/certs/sbc.key".into());
        cfg.validate().unwrap();
        cfg.transports.push(TransportType::Wss);
        assert!(cfg.validate().unwrap_err().contains("wss_bind"));
    }

    #[test]
    fn test_validate_propagates_admission_error() {
        let mut cfg = valid_config();
        cfg.admission.max_cps = 100_001;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("max_cps"));
    }

    #[test]
    fn test_validate_propagates_trunk_error() {
        let mut cfg = valid_config();
        cfg.trunks = vec![TrunkConfig {
            name: String::new(),
            hosts: vec!["sip.example.com".into()],
            ..Default::default()
        }];
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("name"));
    }

    #[test]
    fn test_validate_propagates_security_error() {
        let mut cfg = valid_config();
        cfg.security.max_message_size = 0;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("max_message_size"));
    }

    #[test]
    fn test_validate_propagates_nat_error() {
        let mut cfg = valid_config();
        cfg.nat.rtp_port_start = 20000;
        cfg.nat.rtp_port_end = 10000;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("rtp_port"));
    }

    #[test]
    fn test_validate_propagates_metrics_error() {
        let mut cfg = valid_config();
        cfg.metrics.snapshot_interval_secs = 1;
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("snapshot_interval_secs"));
    }

    #[test]
    fn test_serde_roundtrip() {
        let cfg = valid_config();
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SbcConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_serde_roundtrip_with_trunks() {
        let mut cfg = valid_config();
        cfg.trunks = vec![TrunkConfig {
            name: "carrier-a".into(),
            hosts: vec!["sip.carrier.com".into()],
            ..Default::default()
        }];
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SbcConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_sbc_storage_config_defaults() {
        let cfg = SbcStorageConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.database_url, "postgresql://localhost/fcp");
    }

    #[test]
    fn test_sbc_storage_config_serde_roundtrip() {
        let cfg = SbcStorageConfig {
            enabled: true,
            database_url: "postgresql://localhost/test_sbc".to_string(),
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            cdr: fcp_cdr::NodeConfig::default(),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SbcStorageConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn test_sbc_config_includes_storage_default() {
        let cfg = SbcConfig::default();
        assert!(!cfg.storage.enabled);
        assert_eq!(cfg.storage.database_url, "postgresql://localhost/fcp");
    }

    #[test]
    fn test_sbc_storage_config_deserialize_missing_fields() {
        // When storage section is empty JSON object, defaults should apply
        let json = "{}";
        let cfg: SbcStorageConfig = serde_json::from_str(json).unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.database_url, "postgresql://localhost/fcp");
    }

    #[test]
    fn test_validate_tls_partial_config() {
        // Only tls_bind set — should fail because cert/key are missing
        let mut cfg = valid_config();
        cfg.tls_bind = Some("0.0.0.0:5061".into());
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("tls_bind, tls_cert, and tls_key"));

        // Only tls_cert and tls_key — missing tls_bind
        let mut cfg = valid_config();
        cfg.tls_cert = Some("/path/to/cert.pem".into());
        cfg.tls_key = Some("/path/to/key.pem".into());
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("tls_bind, tls_cert, and tls_key"));
    }

    #[test]
    fn test_validate_tls_complete_config() {
        let mut cfg = valid_config();
        cfg.tls_bind = Some("0.0.0.0:5061".into());
        cfg.tls_cert = Some("/path/to/cert.pem".into());
        cfg.tls_key = Some("/path/to/key.pem".into());
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_validate_tls_invalid_bind() {
        let mut cfg = valid_config();
        cfg.tls_bind = Some("not-an-address".into());
        cfg.tls_cert = Some("/path/to/cert.pem".into());
        cfg.tls_key = Some("/path/to/key.pem".into());
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("tls_bind"));
        assert!(err.contains("valid socket address"));
    }

    #[test]
    fn test_serde_roundtrip_tls() {
        let mut cfg = valid_config();
        cfg.tls_bind = Some("0.0.0.0:5061".into());
        cfg.tls_cert = Some("/etc/ssl/cert.pem".into());
        cfg.tls_key = Some("/etc/ssl/key.pem".into());
        let json = serde_json::to_string(&cfg).unwrap();
        let deserialized: SbcConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, deserialized);
    }
}
