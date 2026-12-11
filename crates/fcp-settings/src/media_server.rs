use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing::info;

/// Media server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaServerConfig {
    /// What this node calls itself, and how it stops.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// forge-api's HTTP API: where it listens, CORS and its rate limit.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// RTP ports, XDP and the mixer.
    #[setting(section)]
    #[serde(default)]
    pub media: MediaSection,

    /// Where recordings and prompts are kept.
    #[setting(section)]
    #[serde(default)]
    pub recording: RecordingSection,

    /// HTTPS beside HTTP.
    #[setting(section)]
    #[serde(default)]
    pub tls: TlsSection,

    /// Who may call the API.
    #[setting(section)]
    #[serde(default)]
    pub auth: AuthSection,

    /// AI sessions.
    #[setting(section)]
    #[serde(default)]
    pub ai: AiSection,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// The database and Redis this node uses.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageConfigSection,

    /// Cluster membership.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,
    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership, `media`: leave
    /// it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "media-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// Seconds a stop was to wait for the API's connections to finish.
    #[setting(
        unused = "a stop waits for the API's connections however long they take; the value is only logged"
    )]
    #[serde(default = "default_shutdown_timeout_secs")]
    pub shutdown_timeout_secs: u64,
}

fn default_service_type() -> String {
    "media".to_string()
}

fn default_node_id() -> String {
    format!("media-{}", uuid::Uuid::new_v4())
}

fn default_shutdown_timeout_secs() -> u64 {
    30
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
            shutdown_timeout_secs: default_shutdown_timeout_secs(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the API listens. Default: `0.0.0.0:8080`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Answer cross-origin requests from `allowed_origins`. Off by default.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default)]
    pub enable_cors: bool,

    /// The origins a browser may call the API from, with `enable_cors`.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default)]
    pub allowed_origins: Vec<String>,

    /// Requests one client may make in `rate_limit_window_secs`. Default: 120.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default = "default_rate_limit_requests")]
    pub rate_limit_requests: usize,

    /// The rate limit's window, in seconds. Default: 60.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default = "default_rate_limit_window_secs")]
    pub rate_limit_window_secs: u64,
}

fn default_http_bind() -> SocketAddr {
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 8080)
}

fn default_rate_limit_requests() -> usize {
    120
}

fn default_rate_limit_window_secs() -> u64 {
    60
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_http_bind(),
            enable_cors: false,
            allowed_origins: Vec::new(),
            rate_limit_requests: default_rate_limit_requests(),
            rate_limit_window_secs: default_rate_limit_window_secs(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaSection {
    /// The first UDP port of this node's RTP range.
    #[setting(node, restart = "the RTP port range is allocated at startup", because = not_yet_live)]
    #[serde(default = "default_rtp_port_start")]
    pub rtp_port_start: u16,

    /// The last UDP port of this node's RTP range.
    #[setting(node, restart = "the RTP port range is allocated at startup", because = not_yet_live)]
    #[serde(default = "default_rtp_port_end")]
    pub rtp_port_end: u16,

    /// Public IP for RTP.
    #[setting(unused = "forge-api is never given it: its SDP addresses are its own")]
    pub public_ip: Option<String>,

    /// Carry RTP over AF_XDP on `xdp_interface`, for packet rates the kernel's
    /// sockets cannot. Off by default.
    #[setting(node, restart = "the XDP socket is set up at startup", because = device)]
    #[serde(default)]
    pub xdp_enabled: bool,

    /// The network interface XDP attaches to. Default: `lo`.
    #[setting(node, restart = "the XDP socket is set up at startup", because = device)]
    #[serde(default = "default_xdp_interface")]
    pub xdp_interface: String,

    /// XDP's mode: `generic` (any driver, the default) or `native` (in the
    /// driver, faster, where it is supported).
    #[setting(node, restart = "the XDP socket is set up at startup", because = device)]
    #[serde(default = "default_xdp_mode")]
    pub xdp_mode: String,

    /// Frames the mixer may buffer per input (1 to 4096). Default:
    /// forge-core's, 50.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default = "default_mixer_max_buffer_frames")]
    pub mixer_max_buffer_frames: usize,
}

fn default_rtp_port_start() -> u16 {
    10000
}

fn default_rtp_port_end() -> u16 {
    20000
}

fn default_xdp_interface() -> String {
    "lo".to_string()
}

fn default_xdp_mode() -> String {
    "generic".to_string()
}

fn default_mixer_max_buffer_frames() -> usize {
    forge_core::config::default_mixer_max_buffer_frames()
}

impl Default for MediaSection {
    fn default() -> Self {
        Self {
            rtp_port_start: default_rtp_port_start(),
            rtp_port_end: default_rtp_port_end(),
            public_ip: None,
            xdp_enabled: false,
            xdp_interface: default_xdp_interface(),
            xdp_mode: default_xdp_mode(),
            mixer_max_buffer_frames: default_mixer_max_buffer_frames(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordingSection {
    /// Where session recordings are written. It must be inside `root_jail`.
    #[setting(
        node,
        restart = "forge-api's server is built with it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recording_base_dir")]
    pub base_dir: PathBuf,

    /// The directory no recording or prompt path may leave.
    #[setting(
        node,
        restart = "forge-api's server is built with it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recording_root_jail")]
    pub root_jail: PathBuf,

    /// Where pre-recorded prompts and announcements are read from.
    #[setting(
        node,
        restart = "forge-api's server is built with it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_prompts_dir")]
    pub prompts_dir: PathBuf,
}

fn default_recording_base_dir() -> PathBuf {
    PathBuf::from("/var/lib/fcp/media/recordings")
}

fn default_recording_root_jail() -> PathBuf {
    PathBuf::from("/var/lib/fcp/media")
}

fn default_prompts_dir() -> PathBuf {
    PathBuf::from("/var/lib/fcp/media/prompts")
}

impl Default for RecordingSection {
    fn default() -> Self {
        Self {
            base_dir: default_recording_base_dir(),
            root_jail: default_recording_root_jail(),
            prompts_dir: default_prompts_dir(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TlsSection {
    /// Serve the API over HTTPS on `bind` as well. Needs `bind`, `cert` and
    /// `key`.
    #[setting(node, restart = "the HTTPS listener is started, or not, at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// Where HTTPS listens, beside HTTP on `[http] bind_address`; it must
    /// differ from it.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default)]
    pub bind: Option<SocketAddr>,

    /// The HTTPS certificate (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub cert: Option<PathBuf>,

    /// The HTTPS private key (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub key: Option<PathBuf>,
}

#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthSection {
    /// Let the server start with no `tokens`, which leaves the API open to
    /// anyone: for local development only. Without it, a server with no
    /// token is refused at startup; with tokens set, it changes nothing.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default)]
    pub disable_auth: bool,

    /// Bearer tokens a caller must present. None by default: a server with auth
    /// on and no token is refused at startup (#367).
    #[setting(
        service,
        restart = "forge-api's server is built with it at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub tokens: Vec<String>,
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiSection {
    /// The AI services' URLs an AI session may connect to; any other is
    /// refused. Default: forge-core's list.
    #[setting(service, restart = "forge-api's server is built with it at startup", because = not_yet_live)]
    #[serde(default = "default_ai_allowed_endpoints")]
    pub allowed_endpoints: Vec<String>,
}

fn default_ai_allowed_endpoints() -> Vec<String> {
    forge_core::config::default_ai_allowed_endpoints()
}

impl Default for AiSection {
    fn default() -> Self {
        Self {
            allowed_endpoints: default_ai_allowed_endpoints(),
        }
    }
}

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

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageConfigSection {
    /// The platform's PostgreSQL, where this node's shared sections are stored.
    /// Unset, the node runs on its file alone.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub database_url: Option<String>,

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

    /// Connections to PostgreSQL the node may hold. Default: 10.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "default_storage_max_connections")]
    pub max_connections: u32,

    /// The Redis cluster membership heartbeats into, and the node's service
    /// beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a
    /// member nor listed.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,
}

fn default_max_replica_lag_secs() -> u64 {
    5
}

fn default_storage_max_connections() -> u32 {
    10
}

impl Default for StorageConfigSection {
    fn default() -> Self {
        Self {
            database_url: None,
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            max_connections: default_storage_max_connections(),
            redis_url: None,
        }
    }
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `storage.redis_url`, so the admin sees
    /// this node. Off by default.
    #[setting(service, restart = "membership is joined at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// Deployment region this node advertises in cluster membership, e.g.
    /// `us-east`; falls back to the `FCP_REGION` environment variable.
    /// Placement prefers nodes in the caller's region. See
    /// `docs/MULTI_REGION.md`.
    #[setting(
        node,
        restart = "membership is joined at startup with it, and the beacon names it", because = not_yet_live
    )]
    #[serde(default)]
    pub region: Option<String>,
    /// Seconds between this node's membership heartbeats. Default: 5.
    #[setting(service, restart = "membership is joined at startup with it", because = not_yet_live)]
    #[serde(default = "default_heartbeat_interval")]
    pub heartbeat_interval_secs: u64,
    /// Seconds a heartbeat stays valid: a node silent for longer is taken to be
    /// gone. Default: 15; keep it a few heartbeats long.
    #[setting(service, restart = "membership is joined at startup with it", because = not_yet_live)]
    #[serde(default = "default_heartbeat_ttl")]
    pub heartbeat_ttl_secs: u64,
}

fn default_heartbeat_interval() -> u64 {
    5
}
fn default_heartbeat_ttl() -> u64 {
    15
}

impl Default for ClusterSection {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            heartbeat_interval_secs: default_heartbeat_interval(),
            heartbeat_ttl_secs: default_heartbeat_ttl(),
        }
    }
}

/// Validate configuration for logical consistency.
pub fn validate_config(config: &MediaServerConfig) -> Result<()> {
    validate_node_file(config)?;

    // Auth consistency: not disabled and no tokens
    if !config.auth.disable_auth && config.auth.tokens.is_empty() {
        anyhow::bail!(
            "auth.disable_auth is false but no auth.tokens are configured — \
             either add tokens or set disable_auth = true"
        );
    }

    Ok(())
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C7): [`validate_config`] without "`auth.tokens` unless auth is off",
/// tokens the node commonly pins (`FCP_MEDIA_AUTH_TOKENS`) and the store
/// never sees. The node holds itself to the whole rule with its pins at
/// every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &MediaServerConfig) -> Result<()> {
    // RTP port range
    if config.media.rtp_port_start >= config.media.rtp_port_end {
        anyhow::bail!(
            "media.rtp_port_start ({}) must be less than rtp_port_end ({})",
            config.media.rtp_port_start,
            config.media.rtp_port_end
        );
    }

    // TLS consistency
    if config.tls.enabled && (config.tls.cert.is_none() || config.tls.key.is_none()) {
        anyhow::bail!("tls.enabled is true but tls.cert and/or tls.key are not configured");
    }
    if config.tls.enabled
        && config
            .tls
            .bind
            .is_none_or(|b| b == config.http.bind_address)
    {
        anyhow::bail!(
            "tls.enabled is true but tls.bind is not set (HTTPS listens beside HTTP, not on {})",
            config.http.bind_address
        );
    }

    Ok(())
}

/// Load configuration from file or use defaults.
pub fn load_config(config_path: Option<&Path>) -> Result<MediaServerConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-media-server.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            MediaServerConfig::default()
        }
    };

    info!(
        node_id = %config.service.node_id,
        http_bind = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        "Configuration loaded"
    );

    Ok(config)
}

fn load_config_from_file(path: &Path) -> Result<MediaServerConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: MediaServerConfig = crate::parse_file("media", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = MediaServerConfig::default();
        assert_eq!(config.service.service_type, "media");
        assert_eq!(config.http.bind_address.port(), 8080);
        assert_eq!(config.media.rtp_port_start, 10000);
        assert_eq!(config.media.rtp_port_end, 20000);
        assert!(!config.auth.disable_auth);
        assert!(config.auth.tokens.is_empty());
    }

    /// #367: no token was made up at each start; with auth on and none
    /// configured, the server is refused.
    #[test]
    fn auth_on_with_no_token_is_refused() {
        let config: MediaServerConfig = fcp_core::config::parse_toml("[auth]\n").unwrap();
        assert!(config.auth.tokens.is_empty());
        let err = validate_config(&config).unwrap_err().to_string();
        assert!(err.contains("no auth.tokens"), "{err}");
        assert!(validate_config(&MediaServerConfig::default()).is_err());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "media"
node_id = "media-test-01"

[http]
bind_address = "0.0.0.0:9090"

[media]
rtp_port_start = 15000
rtp_port_end = 25000

[auth]
disable_auth = true

[recording]
base_dir = "/tmp/recordings"
root_jail = "/tmp"
prompts_dir = "/tmp/prompts"

[logging]
level = "debug"
format = "compact"
"#;
        let config: MediaServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "media-test-01");
        assert_eq!(config.http.bind_address.port(), 9090);
        assert_eq!(config.media.rtp_port_start, 15000);
        assert!(config.auth.disable_auth);
    }

    #[test]
    fn test_validate_config_ok() {
        let mut config = MediaServerConfig::default();
        config.auth.disable_auth = true;
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_validate_config_bad_port_range() {
        let mut config = MediaServerConfig::default();
        config.auth.disable_auth = true;
        config.media.rtp_port_start = 20000;
        config.media.rtp_port_end = 10000;
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn test_validate_config_tls_incomplete() {
        let mut config = MediaServerConfig::default();
        config.auth.disable_auth = true;
        config.tls.enabled = true;
        assert!(validate_config(&config).is_err());
    }
}
