//! Configuration loading and management for fcp-voicemail-server.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// Voicemail server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoicemailServerConfig {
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

    /// The node's HTTP API: health, status, mailboxes, greetings, drain.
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

    /// Speech recognition (`docs/DEVELOPER_SURFACE.md` phase 6): voicemail
    /// transcribed for mailboxes that ask. Unset, nothing is recognised.
    #[setting(section)]
    #[serde(default)]
    pub stt: Option<fcp_media::SttConfig>,

    /// Where the node's events go.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsSection,

    /// The B2BUA this node's calls run through (topology hiding, forking,
    /// transfer, session timers).
    #[setting(section)]
    #[serde(default)]
    pub b2bua: fcp_b2bua_core::B2buaConfig,

    /// Mailboxes: where messages and greetings are kept, their limits, and
    /// which number reaches which mailbox.
    #[setting(section)]
    #[serde(default)]
    pub voicemail: VoicemailSection,

    /// Cluster membership.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// Platform trunks kept in the file, for calls this node places.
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
    /// The kind of service this node is in cluster membership, `voicemail`:
    /// leave it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "voicemail-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a call, its mailbox and the mailboxes found in the database
    /// are in when nothing names one: the nil tenant unless set.
    #[setting(
        platform,
        restart = "the SIP handler, the mailbox discovery and the events subscriber are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// Seconds a drain waits for the callers leaving a message to finish
    /// before the node ends what is left
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Whatever is left at the
    /// deadline is hung up, and the message spoken so far is still saved.
    /// Zero — the default — is what this binary always did: it stops where
    /// it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "voicemail".to_string()
}

fn default_node_id() -> String {
    format!("voicemail-{}", uuid::Uuid::new_v4())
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
    /// `sip:voicemail@<local_ip>`, with the port when it is not 5060.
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
    /// Where the HTTP API (health, status, mailboxes, greetings, drain)
    /// listens. Loopback by default (`127.0.0.1:8087`); a non-loopback bind
    /// needs `api_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Bearer token for the HTTP API. A public bind requires it.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub api_token: Option<String>,
}

fn default_http_bind() -> SocketAddr {
    "127.0.0.1:8087".parse().unwrap()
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

/// Voicemail-specific configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoicemailSection {
    /// Where messages are recorded, under `<tenant>/<mailbox>/`. Made at
    /// startup if missing.
    #[setting(
        node,
        restart = "the voicemail service and the media manager's recorder are made with it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recordings_dir")]
    pub recordings_dir: String,

    /// Where greetings are kept: the one directory the admin, call manager and
    /// voicemail server share (`docs/VOICEMAIL.md`). Made at startup if
    /// missing.
    #[setting(
        node,
        restart = "the voicemail service is made with it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_greetings_dir")]
    pub greetings_dir: String,

    /// The longest message, in seconds, on this node: a mailbox's own
    /// `max_message_duration` is the limit when it is lower, and the flows this
    /// server makes for its routes and mailboxes record up to this. Default:
    /// 300.
    #[setting(
        service,
        restart = "the voicemail service and the mailboxes' flows are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_max_message_duration")]
    pub max_message_duration: u32,

    /// The most messages a mailbox may hold on this node: a mailbox's own
    /// `max_messages` is the limit when it is lower. A full mailbox takes no
    /// more. Default: 100.
    #[setting(service, restart = "the voicemail service is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_max_messages_per_mailbox")]
    pub max_messages_per_mailbox: u32,

    /// Play a beep (a 1 kHz tone) before recording. On by default.
    #[setting(
        service,
        restart = "the voicemail service and the mailboxes' flows are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_play_beep")]
    pub play_beep: bool,

    /// The greeting played when a mailbox has none of its own, or its file is
    /// not on this node. Unset, or this file missing, a second of silence.
    #[setting(
        node,
        restart = "the voicemail service is made with it at startup", because = not_yet_live,
        format = "path"
    )]
    pub default_greeting_path: Option<String>,

    /// Path to a beep audio file.
    #[setting(unused = "the beep is a generated 1 kHz tone; only a check never run reads it")]
    pub beep_audio_path: Option<String>,

    /// Numbers and the mailbox each reaches: `[[voicemail.routes]]` with `did`
    /// and `mailbox_id`.
    #[setting(content = "numbers' destinations, which phone numbers already have (§2.9, C9)")]
    #[serde(default)]
    pub routes: Vec<VoicemailRoute>,

    /// The mailbox a call reaches when no route matches its number. Unset,
    /// none.
    #[setting(service, live)]
    pub default_mailbox_id: Option<String>,

    /// The number that reaches the voicemail access menu (e.g. `*98` or
    /// `8500`), where a caller hears their messages. Unset, the menu is not
    /// reachable here.
    #[setting(service, live)]
    pub access_extension: Option<String>,
}

fn default_recordings_dir() -> String {
    "/var/fcp/voicemail/recordings".to_string()
}

fn default_greetings_dir() -> String {
    "/var/fcp/voicemail/greetings".to_string()
}

fn default_max_message_duration() -> u32 {
    300
}

fn default_max_messages_per_mailbox() -> u32 {
    100
}

fn default_play_beep() -> bool {
    true
}

impl Default for VoicemailSection {
    fn default() -> Self {
        Self {
            recordings_dir: default_recordings_dir(),
            greetings_dir: default_greetings_dir(),
            max_message_duration: default_max_message_duration(),
            max_messages_per_mailbox: default_max_messages_per_mailbox(),
            play_beep: default_play_beep(),
            default_greeting_path: None,
            beep_audio_path: None,
            routes: Vec::new(),
            default_mailbox_id: None,
            access_extension: None,
        }
    }
}

/// A static DID/extension-to-mailbox mapping.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VoicemailRoute {
    /// Phone number / DID / extension (e.g. "+15551234567" or "5000")
    pub did: String,

    /// Mailbox ID to route to
    pub mailbox_id: String,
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
/// 1. File specified via --config or FCP_VOICEMAIL_CONFIG
/// 2. ./fcp-voicemail-server.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<VoicemailServerConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-voicemail-server.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            VoicemailServerConfig::default()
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
        voicemail_routes = config.voicemail.routes.len(),
        default_mailbox = config.voicemail.default_mailbox_id.as_deref().unwrap_or("none"),
        trunks = config.trunks.len(),
        "Configuration loaded"
    );

    Ok(config)
}

/// The startup rules: a public HTTP bind needs its token, a public SIP
/// bind its authentication.
pub fn validate_config(config: &VoicemailServerConfig) -> Result<()> {
    validate_http_config(&config.http)?;
    validate_node_file(config)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C7): [`validate_config`] without "`http.api_token` on a public bind",
/// a token the node commonly pins (`FCP_VOICEMAIL_API_TOKEN`) and the
/// store never sees. The node holds itself to the whole rule with its pins
/// at every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &VoicemailServerConfig) -> Result<()> {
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
            "http.api_token must be set when binding the voicemail HTTP API to a non-loopback address ({})",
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

fn load_config_from_file(path: &Path) -> Result<VoicemailServerConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: VoicemailServerConfig = crate::parse_file("voicemail", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = VoicemailServerConfig::default();
        assert_eq!(config.service.service_type, "voicemail");
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert_eq!(config.sip.tcp_bind, "0.0.0.0:5060");
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address, "127.0.0.1:8087".parse().unwrap());
        assert!(config.http.api_token.is_none());
        assert_eq!(config.media.rtp_port_start, 10000);
        assert_eq!(config.media.rtp_port_end, 20000);
        assert!(config.events.server_url.is_none());
        assert!(config.trunks.is_empty());
        // Voicemail-specific defaults
        assert_eq!(
            config.voicemail.recordings_dir,
            "/var/fcp/voicemail/recordings"
        );
        assert_eq!(
            config.voicemail.greetings_dir,
            "/var/fcp/voicemail/greetings"
        );
        assert_eq!(config.voicemail.max_message_duration, 300);
        assert_eq!(config.voicemail.max_messages_per_mailbox, 100);
        assert!(config.voicemail.play_beep);
        assert!(config.voicemail.routes.is_empty());
        assert!(config.voicemail.default_mailbox_id.is_none());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "voicemail"
node_id = "vm-test-01"
default_tenant_id = "00000000-0000-0000-0000-000000000789"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
local_ip = "192.168.1.100"

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:8087"
api_token = "secret"

[media]
rtp_port_start = 20000
rtp_port_end = 30000
codecs = ["PCMU", "PCMA"]

[logging]
level = "debug"
format = "pretty"

[events]
server_url = "http://fcp-events-server:8081/ingest"

[voicemail]
recordings_dir = "/data/recordings"
greetings_dir = "/data/greetings"
max_message_duration = 120
max_messages_per_mailbox = 50
play_beep = true
default_greeting_path = "/var/fcp/audio/default-greeting.wav"
beep_audio_path = "/var/fcp/audio/beep.wav"
default_mailbox_id = "general"

[[voicemail.routes]]
did = "+15551234567"
mailbox_id = "sales"

[[voicemail.routes]]
did = "5000"
mailbox_id = "support"
"#;
        let config: VoicemailServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "vm-test-01");
        assert_eq!(
            config.service.default_tenant_id,
            "00000000-0000-0000-0000-000000000789".parse().unwrap()
        );
        assert_eq!(config.http.bind_address.port(), 8087);
        assert_eq!(config.media.rtp_port_start, 20000);
        assert_eq!(config.sip.local_ip.as_deref(), Some("192.168.1.100"));
        assert_eq!(
            config.events.server_url.as_deref(),
            Some("http://fcp-events-server:8081/ingest")
        );
        // Voicemail-specific
        assert_eq!(config.voicemail.recordings_dir, "/data/recordings");
        assert_eq!(config.voicemail.greetings_dir, "/data/greetings");
        assert_eq!(config.voicemail.max_message_duration, 120);
        assert_eq!(config.voicemail.max_messages_per_mailbox, 50);
        assert!(config.voicemail.play_beep);
        assert_eq!(config.voicemail.routes.len(), 2);
        assert_eq!(config.voicemail.routes[0].did, "+15551234567");
        assert_eq!(config.voicemail.routes[0].mailbox_id, "sales");
        assert_eq!(config.voicemail.routes[1].did, "5000");
        assert_eq!(config.voicemail.routes[1].mailbox_id, "support");
        assert_eq!(
            config.voicemail.default_mailbox_id.as_deref(),
            Some("general")
        );
    }

    #[test]
    fn test_public_http_bind_requires_token() {
        let http = HttpSection {
            bind_address: "0.0.0.0:8087".parse().unwrap(),
            api_token: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8087".parse().unwrap(),
            api_token: Some("secret".to_string()),
        };
        assert!(validate_http_config(&http).is_ok());
    }
}
