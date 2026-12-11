//! Configuration loading and management for fcp-registrar.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// Registrar server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegistrarConfig {
    /// Service configuration
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// SIP transport configuration
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// Registrar behavior configuration
    #[setting(section)]
    #[serde(default)]
    pub registrar: RegistrarSection,

    /// What this node accepts, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional;
    /// unset is unlimited, as it was before the section existed.
    #[setting(section)]
    #[serde(default)]
    pub admission: fcp_sbc_core::AdmissionSection,

    /// Storage configuration
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// HTTP health endpoint configuration
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// Logging configuration
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5): bootstrap.
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,

    /// Push (`docs/PUSH.md` §2.1): which phone apps the call managers can
    /// wake, so their push bindings are accepted here; the same `[push]` as
    /// theirs. Unset, a push address is answered 555. Never written out:
    /// it holds the publisher's keys.
    #[setting(section)]
    #[serde(default, skip_serializing)]
    pub push: Option<fcp_core::push::PushConfig>,
}

/// Service identification.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service, always `registrar`.
    #[setting(unused = "the binary is always a registrar")]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "registrar-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a registration names none of is taken to be in.
    #[setting(platform, live)]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// Seconds a drain waits for the devices registered here to register
    /// somewhere else before the node stops
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A draining registrar
    /// grants short registrations, so they come back within the minute.
    /// Zero — the default — is what this binary always did: it stops where
    /// it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "registrar".to_string()
}

fn default_node_id() -> String {
    format!("registrar-{}", uuid::Uuid::new_v4())
}

fn default_tenant_id() -> fcp_core::TenantId {
    fcp_core::TenantId::nil()
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
            default_tenant_id: default_tenant_id(),
            drain_wait_secs: 0,
        }
    }
}

/// SIP transport configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SipSection {
    /// Messages a second one source address may send this node's SIP
    /// ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of
    /// the second is dropped unread. `0` is no limit. The sources in
    /// `trusted_sources` are exempt, and so are this node's other trusted
    /// peers (live cluster members; where the node has them, its trusted
    /// edges and trunks) — a peer that carries many parties' traffic
    /// passes this rate with ordinary load.
    #[setting(
        service,
        restart = "the SIP transport's limiter is set once, before the first packet", because = not_yet_live
    )]
    #[serde(default = "fcp_sip::ingress::default_messages_per_source")]
    pub max_messages_per_source: u32,

    /// Addresses and CIDR ranges exempt from `max_messages_per_source`:
    /// the nodes and edges in front of this one that the cluster does not
    /// list (an SBC, a load balancer, the containers of one host).
    #[setting(service, live)]
    #[serde(default)]
    pub trusted_sources: Vec<String>,

    /// Failed digest authentications from one source address within a
    /// minute before it is blocked for `auth_block_secs`: nothing from it
    /// is read until the block ends. Only wrong credentials answering a
    /// challenge this node issued count, and never from a source exempt
    /// from `max_messages_per_source`. `0` blocks nobody
    /// (`docs/EDGE_SECURITY.md` §2.8).
    #[setting(service, live)]
    #[serde(default = "fcp_sip::auth_block::default_max_auth_failures")]
    pub max_auth_failures_per_source: u32,

    /// How long a source that failed authentication too often is blocked,
    /// in seconds (1 to 86,400).
    #[setting(service, live)]
    #[serde(default = "fcp_sip::auth_block::default_auth_block_secs")]
    pub auth_block_secs: u64,

    /// SIP over UDP: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub udp_bind: String,

    /// SIP over TCP: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub tcp_bind: String,

    /// SIP over TLS: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sips_bind")]
    pub sips_bind: String,

    /// The SIP listener's TLS certificate (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub tls_cert_path: Option<String>,

    /// The SIP listener's TLS private key (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub tls_key_path: Option<String>,

    /// SIP over WebSocket: where it listens; unset, it does not.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub ws_bind: Option<String>,

    /// SIP over secure WebSocket: where it listens; unset, it does not.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub wss_bind: Option<String>,
}

fn default_sip_bind() -> String {
    "0.0.0.0:5060".to_string()
}

fn default_sips_bind() -> String {
    "0.0.0.0:5061".to_string()
}

impl Default for SipSection {
    fn default() -> Self {
        Self {
            max_messages_per_source: fcp_sip::ingress::DEFAULT_MESSAGES_PER_SOURCE,
            trusted_sources: Vec::new(),
            max_auth_failures_per_source: fcp_sip::auth_block::DEFAULT_MAX_AUTH_FAILURES,
            auth_block_secs: fcp_sip::auth_block::DEFAULT_AUTH_BLOCK_SECS,
            udp_bind: default_sip_bind(),
            tcp_bind: default_sip_bind(),
            sips_bind: default_sips_bind(),
            tls_cert_path: None,
            tls_key_path: None,
            ws_bind: None,
            wss_bind: None,
        }
    }
}

/// Registrar behavior configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegistrarSection {
    /// Challenge REGISTERs with SIP digest authentication.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub auth_enabled: bool,

    /// The SIP realm digests are made in; the platform's, set once (`docs/SINGLE-NODE-SETUP.md`).
    #[setting(platform, live)]
    #[serde(default = "default_realm")]
    pub realm: String,

    /// Whether a digest must be signed for the Request-URI it arrives on
    /// (RFC 3261 §22.4). On, one signed for another URI is answered `400`;
    /// off, it is logged and accepted — for a client or a proxy on the way
    /// that signs another form of the address (SIPp signs
    /// `sip:<host>:<port>` unless given `-auth_uri`).
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub digest_uri_check: bool,

    /// Default registration expiry in seconds
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_expires")]
    pub default_expires: u32,

    /// Minimum registration expiry in seconds
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_min_expires")]
    pub min_expires: u32,

    /// Maximum registration expiry in seconds
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_max_expires")]
    pub max_expires: u32,
}

fn default_realm() -> String {
    "fcp.local".to_string()
}

fn default_true() -> bool {
    true
}

fn default_expires() -> u32 {
    3600
}

fn default_min_expires() -> u32 {
    60
}

fn default_max_expires() -> u32 {
    86400
}

impl Default for RegistrarSection {
    fn default() -> Self {
        Self {
            auth_enabled: true,
            realm: default_realm(),
            digest_uri_check: true,
            default_expires: default_expires(),
            min_expires: default_min_expires(),
            max_expires: default_max_expires(),
        }
    }
}

/// Storage backend configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageSection {
    /// The platform's PostgreSQL.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "default_database_url")]
    pub database_url: String,

    /// Streaming read replica (hot standby) that configuration reads are
    /// served from while it is healthy; writes always go to `database_url`.
    /// See `docs/MULTI_REGION.md`.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub read_replica_url: Option<String>,

    /// Replication lag (seconds) beyond which reads return to the primary;
    /// also the read-after-write window. Default: 5.
    #[setting(
        service,
        restart = "the replica is set up with it when the pool is made", because = not_yet_live
    )]
    #[serde(default = "default_max_replica_lag_secs")]
    pub max_replica_lag_secs: u64,

    /// Connections to PostgreSQL the node may hold.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,

    /// The Redis this registrar's service beacon is written to, so the
    /// admin's Services page lists it (`docs/SERVICES.md`). Unset, it is
    /// not listed.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,
}

fn default_max_replica_lag_secs() -> u64 {
    5
}

fn default_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}

fn default_max_connections() -> u32 {
    50
}

impl Default for StorageSection {
    fn default() -> Self {
        Self {
            database_url: default_database_url(),
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            max_connections: default_max_connections(),
            redis_url: None,
        }
    }
}

/// HTTP health endpoint configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Bind address for the health, status and drain endpoints. Loopback
    /// by default, like every other binary's; a non-loopback bind needs
    /// `api_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Bearer token for the operator routes — `/status` and `/drain`.
    /// `/health` and `/ready` never need it, so probes stay simple. A
    /// public bind requires this to be set
    /// (`docs/DEPLOYMENT_GAPS.md` §1.3).
    #[setting(service, live, secret)]
    #[serde(default)]
    pub api_token: Option<String>,
}

fn default_http_bind() -> SocketAddr {
    "127.0.0.1:8083".parse().unwrap()
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_http_bind(),
            api_token: None,
        }
    }
}

/// Logging configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingSection {
    /// Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter.
    #[setting(bootstrap)]
    #[serde(default = "default_log_level")]
    pub level: String,

    /// Log format: `json`, `pretty` or `compact`.
    #[setting(bootstrap)]
    #[serde(default = "default_log_format")]
    pub format: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_format() -> String {
    "json".to_string()
}

impl Default for LoggingSection {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

/// Load configuration from file or use defaults.
///
/// Priority:
/// 1. File specified via --config or FCP_REGISTRAR_CONFIG
/// 2. ./fcp-registrar.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<RegistrarConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-registrar.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            RegistrarConfig::default()
        }
    };

    // Validated by the caller after its overrides (`validate_config`),
    // so a secret from the environment counts.

    info!(
        node_id = %config.service.node_id,
        udp_bind = %config.sip.udp_bind,
        tcp_bind = %config.sip.tcp_bind,
        sips_bind = %config.sip.sips_bind,
        ws_bind = ?config.sip.ws_bind,
        wss_bind = ?config.sip.wss_bind,
        auth_enabled = config.registrar.auth_enabled,
        realm = %config.registrar.realm,
        http_bind = %config.http.bind_address,
        "Configuration loaded"
    );

    Ok(config)
}

/// The file the registrar reads, and its text: `--config` or
/// `FCP_REGISTRAR_CONFIG`, else `./fcp-registrar.toml` when there is one,
/// else none (the defaults, and whatever the admin delivers).
pub fn read_file(
    config_path: Option<&Path>,
) -> Result<(Option<std::path::PathBuf>, Option<String>)> {
    let path = match config_path {
        Some(p) => Some(p.to_path_buf()),
        None => {
            let default_path = Path::new("fcp-registrar.toml");
            default_path.exists().then(|| default_path.to_path_buf())
        }
    };
    let Some(path) = path else {
        info!("No configuration file found, using defaults");
        return Ok((None, None));
    };
    let text = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;
    info!("Configuration read from {}", path.display());
    Ok((Some(path), Some(text)))
}

pub fn validate_config(config: &RegistrarConfig) -> Result<()> {
    validate_node_file(config)?;
    validate_http_config(&config.http)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C6): [`validate_config`] without "`http.api_token` on a public bind",
/// a token the node commonly pins (`FCP_REGISTRAR_API_TOKEN`) and the store
/// never sees. The node holds itself to the whole rule with its pins at
/// every start and in `--check-config`; a change made at the admin is still
/// held to it.
pub fn validate_node_file(config: &RegistrarConfig) -> Result<()> {
    fcp_sip::auth_block::validate(
        config.sip.max_auth_failures_per_source,
        config.sip.auth_block_secs,
    )
    .map_err(|e| anyhow::anyhow!("[sip] {e}"))?;
    if let Some(push) = &config.push {
        push.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    fcp_sip::validate_sip_binds(
        &config.sip.udp_bind,
        &config.sip.tcp_bind,
        config.sip.ws_bind.as_deref(),
        config.sip.wss_bind.as_deref(),
        config.sip.tls_cert_path.as_deref(),
        config.sip.tls_key_path.as_deref(),
    )?;

    let public_udp = bind_is_public(&config.sip.udp_bind)
        .with_context(|| format!("Invalid SIP UDP bind address '{}'", config.sip.udp_bind))?;
    let public_tcp = bind_is_public(&config.sip.tcp_bind)
        .with_context(|| format!("Invalid SIP TCP bind address '{}'", config.sip.tcp_bind))?;
    let public_tls = bind_is_public(&config.sip.sips_bind)
        .with_context(|| format!("Invalid SIP TLS bind address '{}'", config.sip.sips_bind))?;
    let public_ws = config
        .sip
        .ws_bind
        .as_deref()
        .map(bind_is_public)
        .transpose()
        .with_context(|| format!("Invalid SIP WS bind address '{:?}'", config.sip.ws_bind))?
        .unwrap_or(false);
    let public_wss = config
        .sip
        .wss_bind
        .as_deref()
        .map(bind_is_public)
        .transpose()
        .with_context(|| format!("Invalid SIP WSS bind address '{:?}'", config.sip.wss_bind))?
        .unwrap_or(false);

    if (public_udp || public_tcp || public_tls || public_ws || public_wss)
        && !config.registrar.auth_enabled
    {
        anyhow::bail!(
            "registrar.auth_enabled must be true when binding the standalone registrar to a non-loopback SIP address (udp={}, tcp={}, tls={}, ws={:?}, wss={:?})",
            config.sip.udp_bind,
            config.sip.tcp_bind,
            config.sip.sips_bind,
            config.sip.ws_bind,
            config.sip.wss_bind
        );
    }

    Ok(())
}

/// The operator routes are behind a token wherever anyone but this host
/// can reach them: a drain is a change of service, not a probe.
fn validate_http_config(http: &HttpSection) -> Result<()> {
    let public_bind = !http.bind_address.ip().is_loopback();
    let has_token = http
        .api_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|token| !token.is_empty());

    if public_bind && !has_token {
        anyhow::bail!(
            "http.api_token must be set when binding the registrar HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

fn bind_is_public(bind: &str) -> Result<bool> {
    let addr: std::net::SocketAddr = bind.parse()?;
    Ok(!addr.ip().is_loopback())
}

fn load_config_from_file(path: &Path) -> Result<RegistrarConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: RegistrarConfig = crate::parse_file("registrar", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = RegistrarConfig::default();
        assert_eq!(config.service.service_type, "registrar");
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert_eq!(config.sip.tcp_bind, "0.0.0.0:5060");
        assert_eq!(config.sip.sips_bind, "0.0.0.0:5061");
        assert!(config.registrar.auth_enabled);
        assert_eq!(config.registrar.realm, "fcp.local");
        assert_eq!(config.registrar.default_expires, 3600);
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address.port(), 8083);
        assert!(config.http.bind_address.ip().is_loopback());
        assert!(config.http.api_token.is_none());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "registrar"
node_id = "reg-test-01"
default_tenant_id = "00000000-0000-0000-0000-000000000123"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
sips_bind = "0.0.0.0:5061"

[registrar]
auth_enabled = true
realm = "test.local"
default_expires = 1800

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:9090"

[logging]
level = "debug"
format = "pretty"
"#;
        let config: RegistrarConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "reg-test-01");
        assert_eq!(
            config.service.default_tenant_id,
            "00000000-0000-0000-0000-000000000123".parse().unwrap()
        );
        assert!(config.registrar.auth_enabled);
        assert_eq!(config.registrar.realm, "test.local");
        assert_eq!(config.registrar.default_expires, 1800);
        assert_eq!(config.http.bind_address.port(), 9090);
    }

    #[test]
    fn test_public_sip_bind_requires_auth() {
        let mut config = RegistrarConfig::default();
        config.registrar.auth_enabled = false;
        assert!(validate_config(&config).is_err());

        config.sip.udp_bind = "127.0.0.1:5060".to_string();
        config.sip.tcp_bind = "127.0.0.1:5060".to_string();
        config.sip.sips_bind = "127.0.0.1:5061".to_string();
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn a_public_http_bind_requires_the_token() {
        let mut config = RegistrarConfig::default();
        assert!(validate_config(&config).is_ok(), "loopback needs no token");

        config.http.bind_address = "0.0.0.0:8083".parse().unwrap();
        let err = validate_config(&config).unwrap_err().to_string();
        assert!(err.contains("http.api_token"), "{err}");

        config.http.api_token = Some("   ".to_string());
        assert!(validate_config(&config).is_err(), "blank is unset");

        config.http.api_token = Some("operator".to_string());
        assert!(validate_config(&config).is_ok());
    }
}
