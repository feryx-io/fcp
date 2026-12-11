//! Configuration loading and management for fcp-ivr.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// IVR server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IvrConfig {
    /// What this node calls itself, and how it leaves service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// Where this node takes SIP, and how it defends its SIP ports.
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// What this node accepts, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional;
    /// unset is unlimited, as it was before the section existed.
    #[setting(section)]
    #[serde(default)]
    pub admission: fcp_sbc_core::AdmissionSection,

    /// The database and Redis this node uses.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// The node's HTTP API: health, status, flows, drain.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// RTP ports and the address media is reached at.
    #[setting(section)]
    #[serde(default)]
    pub media: MediaSection,

    /// Where the node's events go.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsSection,

    /// Which flow a call runs, and how flows speak.
    #[setting(section)]
    #[serde(default)]
    pub flows: FlowsSection,

    /// Cluster membership.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// The B2BUA a flow's Dial node calls out through (topology hiding,
    /// forking, transfer, session timers).
    #[setting(section)]
    #[serde(default)]
    pub b2bua: fcp_b2bua_core::B2buaConfig,

    /// Platform trunks kept in the file, for a flow's Dial node to call out
    /// through.
    #[setting(
        content = "the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a)"
    )]
    #[serde(default)]
    pub trunks: Vec<fcp_sbc_core::TrunkConfig>,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

/// Service identification.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership, `ivr`: leave it
    /// unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "ivr-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a call and its flows are in when nothing names one: the nil
    /// tenant unless set.
    #[setting(
        platform,
        restart = "the SIP handler and the default flow's discovery are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// Seconds a drain waits for the callers in a flow to finish before
    /// the node ends what is left
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Zero — the default — is
    /// what this binary always did: it stops where it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "ivr".to_string()
}

fn default_node_id() -> String {
    format!("ivr-{}", uuid::Uuid::new_v4())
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

    /// SIP over UDP: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub udp_bind: String,

    /// SIP over TCP: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub tcp_bind: String,

    /// SIP over WebSocket: where it listens; unset, it does not.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub ws_bind: Option<String>,

    /// SIP over secure WebSocket: where it listens; unset, it does not. Needs
    /// `tls_cert_path` and `tls_key_path`.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub wss_bind: Option<String>,

    /// The secure listeners' TLS certificate (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_cert_path: Option<String>,

    /// The secure listeners' TLS private key (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_key_path: Option<String>,

    /// The address this node puts in its Contact and SDP. Unset, it is detected
    /// from the host's interfaces.
    #[setting(
        node,
        restart = "the transports, the UAC, the SIP handler and the local URI are made with it at startup", because = socket
    )]
    pub local_ip: Option<String>,

    /// This node's own SIP URI, its From and Contact. Unset,
    /// `sip:ivr@<local_ip>`, with the port when it is not 5060.
    #[setting(
        node,
        restart = "the UAC, the SIP handler and the flow handler are made with it at startup", because = socket
    )]
    pub local_uri: Option<String>,
}

fn default_sip_bind() -> String {
    "0.0.0.0:5060".to_string()
}

impl Default for SipSection {
    fn default() -> Self {
        Self {
            max_messages_per_source: fcp_sip::ingress::DEFAULT_MESSAGES_PER_SOURCE,
            trusted_sources: Vec::new(),
            udp_bind: default_sip_bind(),
            tcp_bind: default_sip_bind(),
            ws_bind: None,
            wss_bind: None,
            tls_cert_path: None,
            tls_key_path: None,
            local_ip: None,
            local_uri: None,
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

/// HTTP health/API endpoint configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the HTTP API (health, status, flows, drain) listens. Loopback by
    /// default (`127.0.0.1:8086`); a non-loopback bind needs `api_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Bearer token for the HTTP API. A public bind requires it.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub api_token: Option<String>,
}

fn default_http_bind() -> SocketAddr {
    "127.0.0.1:8086".parse().unwrap()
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

/// Media/RTP configuration.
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

    /// Codecs to offer.
    #[setting(unused = "the codecs offered are the media engine's, answered from each leg's SDP")]
    #[serde(default = "default_codecs")]
    pub codecs: Vec<String>,

    /// The address put in SDP for this node's RTP, needed behind NAT or in a
    /// container. Unset, `sip.local_ip` or the detected address.
    #[setting(
        node,
        restart = "the SIP handler, the flow handler and the media manager are made with it at startup", because = socket
    )]
    pub public_ip: Option<String>,
}

fn default_rtp_port_start() -> u16 {
    10000
}

fn default_rtp_port_end() -> u16 {
    20000
}

fn default_codecs() -> Vec<String> {
    vec!["PCMU".to_string(), "PCMA".to_string()]
}

impl Default for MediaSection {
    fn default() -> Self {
        Self {
            rtp_port_start: default_rtp_port_start(),
            rtp_port_end: default_rtp_port_end(),
            codecs: default_codecs(),
            public_ip: None,
        }
    }
}

/// Events configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsSection {
    /// The events server's ingest endpoint
    /// (`http://fcp-events-server:8081/ingest`) this node posts its events to.
    /// Unset, its events go nowhere.
    #[setting(platform, live, format = "url")]
    pub server_url: Option<String>,

    /// Bearer token for the events server's ingest endpoint.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// IVR flow configuration (IVR-specific).
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlowsSection {
    /// The flow a call runs when no route matches its number. Unset, the
    /// first enabled flow in the database of `service.default_tenant_id`.
    #[setting(service, live)]
    pub default_flow_id: Option<String>,

    /// Numbers and the flow each runs: `[[flows.routes]]` with `did` and
    /// `flow_id`.
    #[setting(content = "numbers' destinations, which phone numbers already have (§2.9, C9)")]
    #[serde(default)]
    pub routes: Vec<DidRoute>,

    /// How flows speak text: `remote` (the shared `fcp-tts-server` at
    /// `tts_remote_url`), `local` or `kokoro` (a Kokoro process on this node),
    /// or `none` (the default: Say and Gather prompts are silent).
    #[setting(service, restart = "the speech service is made, or not, at startup", because = not_yet_live)]
    #[serde(default = "default_tts_provider")]
    pub tts_provider: String,

    /// A cloud speech provider's API key.
    #[setting(
        unused = "the IVR speaks through `remote` or a local engine; neither takes a key here"
    )]
    pub tts_api_key: Option<String>,

    /// The language (BCP 47) flows speak in when a node names none. Default:
    /// `en-US`.
    #[setting(
        service,
        restart = "the media manager's speech service is made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_tts_language")]
    pub tts_language: String,

    /// The voice flows speak in when a node names none; unset, the provider's
    /// default.
    #[setting(
        service,
        restart = "the media manager's speech service is made with it at startup", because = not_yet_live
    )]
    pub tts_voice: Option<String>,

    /// The shared `fcp-tts-server`, with `tts_provider = "remote"`. Unset,
    /// `http://localhost:8093`.
    #[setting(
        platform,
        restart = "the media manager's speech service is made with it at startup", because = not_yet_live,
        format = "url"
    )]
    #[serde(default)]
    pub tts_remote_url: Option<String>,

    /// Bearer token for the shared `fcp-tts-server` (one of its `[auth]
    /// tokens`).
    #[setting(
        platform,
        restart = "the media manager's speech service is made with it at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub tts_remote_token: Option<String>,

    /// Search path for a Play node's audio files.
    #[setting(unused = "the media manager is never given it")]
    pub audio_path: Option<String>,
}

impl Default for FlowsSection {
    fn default() -> Self {
        Self {
            default_flow_id: None,
            routes: Vec::new(),
            tts_provider: default_tts_provider(),
            tts_api_key: None,
            tts_language: default_tts_language(),
            tts_voice: None,
            tts_remote_url: None,
            tts_remote_token: None,
            audio_path: None,
        }
    }
}

fn default_tts_provider() -> String {
    "none".to_string()
}

fn default_tts_language() -> String {
    "en-US".to_string()
}

/// A static DID-to-flow mapping.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DidRoute {
    /// Phone number / DID (e.g. "+15551234567")
    pub did: String,

    /// Flow ID to execute (e.g. "main-menu")
    pub flow_id: String,
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `storage.redis_url`, so placement, drain
    /// and the admin see this node. Off by default.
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

/// Load configuration from file or use defaults.
///
/// Priority:
/// 1. File specified via --config or FCP_IVR_CONFIG
/// 2. ./fcp-ivr.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<IvrConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-ivr.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            IvrConfig::default()
        }
    };

    // Validated by the caller after its overrides (`validate_config`),
    // so a secret from the environment counts.

    info!(
        node_id = %config.service.node_id,
        udp_bind = %config.sip.udp_bind,
        tcp_bind = %config.sip.tcp_bind,
        database_url = %config.storage.database_url,
        http_bind = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        did_routes = config.flows.routes.len(),
        default_flow = config.flows.default_flow_id.as_deref().unwrap_or("none"),
        trunks = config.trunks.len(),
        "Configuration loaded"
    );

    Ok(config)
}

/// The startup rules: a public HTTP bind needs its token, a public SIP
/// bind its authentication.
pub fn validate_config(config: &IvrConfig) -> Result<()> {
    validate_http_config(&config.http)?;
    validate_node_file(config)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C7): [`validate_config`] without "`http.api_token` on a public bind",
/// a token the node commonly pins (`FCP_IVR_API_TOKEN`) and the store
/// never sees. The node holds itself to the whole rule with its pins at
/// every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &IvrConfig) -> Result<()> {
    validate_sip_config(&config.sip)
}

fn validate_http_config(http: &HttpSection) -> Result<()> {
    let public_bind = !http.bind_address.ip().is_loopback();
    let has_token = http
        .api_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|token| !token.is_empty());

    if public_bind && !has_token {
        anyhow::bail!(
            "http.api_token must be set when binding the IVR HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

fn validate_sip_config(sip: &SipSection) -> Result<()> {
    fcp_sip::validate_sip_binds(
        &sip.udp_bind,
        &sip.tcp_bind,
        sip.ws_bind.as_deref(),
        sip.wss_bind.as_deref(),
        sip.tls_cert_path.as_deref(),
        sip.tls_key_path.as_deref(),
    )
}

fn load_config_from_file(path: &Path) -> Result<IvrConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: IvrConfig = crate::parse_file("ivr", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = IvrConfig::default();
        assert_eq!(config.service.service_type, "ivr");
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert_eq!(config.sip.tcp_bind, "0.0.0.0:5060");
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address, "127.0.0.1:8086".parse().unwrap());
        assert!(config.http.api_token.is_none());
        assert_eq!(config.media.rtp_port_start, 10000);
        assert_eq!(config.media.rtp_port_end, 20000);
        assert!(config.events.server_url.is_none());
        assert!(config.trunks.is_empty());
        // IVR-specific defaults
        assert!(config.flows.default_flow_id.is_none());
        assert!(config.flows.routes.is_empty());
        assert_eq!(config.flows.tts_provider, "none");
        assert_eq!(config.flows.tts_language, "en-US");
        assert!(config.flows.tts_api_key.is_none());
        assert!(config.flows.tts_voice.is_none());
        assert!(config.flows.audio_path.is_none());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "ivr"
node_id = "ivr-test-01"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
local_ip = "192.168.1.100"

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:8086"
api_token = "secret"

[media]
rtp_port_start = 20000
rtp_port_end = 30000
codecs = ["PCMU", "PCMA", "G722"]

[logging]
level = "debug"
format = "pretty"

[events]
server_url = "http://fcp-events-server:8081/ingest"

[flows]
default_flow_id = "fallback-menu"
tts_provider = "none"
tts_language = "en-US"
audio_path = "/var/lib/fcp/audio"

[[flows.routes]]
did = "+15551234567"
flow_id = "main-menu"

[[flows.routes]]
did = "+15559876543"
flow_id = "support-queue"
"#;
        let config: IvrConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "ivr-test-01");
        assert_eq!(config.http.bind_address.port(), 8086);
        assert_eq!(config.media.rtp_port_start, 20000);
        assert_eq!(config.media.codecs.len(), 3);
        assert_eq!(config.sip.local_ip.as_deref(), Some("192.168.1.100"));
        assert_eq!(
            config.events.server_url.as_deref(),
            Some("http://fcp-events-server:8081/ingest")
        );
        // IVR-specific
        assert_eq!(
            config.flows.default_flow_id.as_deref(),
            Some("fallback-menu")
        );
        assert_eq!(config.flows.routes.len(), 2);
        assert_eq!(config.flows.routes[0].did, "+15551234567");
        assert_eq!(config.flows.routes[0].flow_id, "main-menu");
        assert_eq!(config.flows.routes[1].did, "+15559876543");
        assert_eq!(config.flows.routes[1].flow_id, "support-queue");
        assert_eq!(config.flows.tts_language, "en-US");
        assert_eq!(
            config.flows.audio_path.as_deref(),
            Some("/var/lib/fcp/audio")
        );
    }

    #[test]
    fn test_public_http_bind_requires_token() {
        let http = HttpSection {
            bind_address: "0.0.0.0:8086".parse().unwrap(),
            api_token: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8086".parse().unwrap(),
            api_token: Some("secret".to_string()),
        };
        assert!(validate_http_config(&http).is_ok());
    }
}
