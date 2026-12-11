use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// Conference server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConferenceServerConfig {
    /// What this node calls itself, and how it leaves service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// Where this node takes SIP, its TLS identity, and whom it believes.
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// The database and Redis this node uses.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// The CDR pipeline's node side: where each participant's leg record
    /// spools before it ships (`docs/CDR_PIPELINE.md`).
    #[setting(section)]
    #[serde(default)]
    pub cdr: fcp_cdr::NodeConfig,

    /// The node's HTTP API: rooms, meetings, recordings, streams, and peers'
    /// cross-node control.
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

    /// Where the node's events go, and how hard it tries.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsSection,

    /// The B2BUA a dial-out runs through (topology hiding, forking, transfer,
    /// session timers).
    #[setting(section)]
    #[serde(default)]
    pub b2bua: fcp_b2bua_core::B2buaConfig,

    /// Rooms: audio and video, PINs and prompts, recording, webinars, and this
    /// node's capacity.
    #[setting(section)]
    #[serde(default)]
    pub conference: ConferenceSection,

    /// Platform trunks kept in the file, for dial-outs from a room.
    #[setting(
        content = "the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a)"
    )]
    #[serde(default)]
    pub trunks: Vec<fcp_sbc_core::TrunkConfig>,

    /// AI participants a room may be given.
    #[setting(section)]
    #[serde(default)]
    pub ai: AiSection,

    /// Speech for conference prompts: meetings' spoken PIN prompts and the
    /// default prompts, synthesized when missing.
    #[setting(section)]
    #[serde(default)]
    pub tts: TtsSection,

    /// Cluster membership, inter-node trunks, and cross-node control.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// What this node accepts, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional;
    /// unset is unlimited, as it was before the section existed. Its
    /// drain state is what the conference handler refuses INVITEs by.
    #[setting(section)]
    #[serde(default)]
    pub admission: fcp_sbc_core::AdmissionSection,
    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

impl ConferenceServerConfig {
    /// The HTTP API address to advertise in cluster membership, where peer
    /// conference nodes send cross-node control requests:
    /// `http.advertised_address` if set, else `http.bind_address` with an
    /// unspecified IP replaced by `sip.local_ip`. Falls back to the bind
    /// address as-is when nothing routable is known.
    pub fn advertised_http_address(&self) -> SocketAddr {
        if let Some(addr) = self.http.advertised_address {
            return addr;
        }
        let bind = self.http.bind_address;
        if !bind.ip().is_unspecified() {
            return bind;
        }
        match self
            .sip
            .local_ip
            .as_deref()
            .and_then(|ip| ip.parse::<std::net::IpAddr>().ok())
        {
            Some(ip) => SocketAddr::new(ip, bind.port()),
            None => bind,
        }
    }
}

/// Text-to-Speech configuration for synthesizing conference audio prompts.
///
/// When enabled, meetings with `pin_prompt_tts` or `invalid_pin_tts` fields
/// will have their text synthesized to audio at room creation time.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TtsSection {
    /// Synthesize prompts. Off by default: meetings' spoken prompts are then
    /// silent unless their files exist.
    #[setting(service, restart = "the speech service is made, or not, at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// Who speaks: `local` or `kokoro` (a Kokoro process on this node),
    /// `openai` or `google_cloud` (with `api_key`). Default: `local`.
    #[setting(service, restart = "the speech service is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_tts_provider")]
    pub provider: String,

    /// The API key of `openai` or `google_cloud`.
    #[setting(
        service,
        restart = "the speech service is made with it at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub api_key: Option<String>,

    /// The language (BCP 47) prompts are spoken in when a meeting names none.
    /// Default: `en-US`.
    #[setting(service, restart = "the speech service is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_tts_language")]
    pub language: String,

    /// The voice prompts are spoken in; unset, the provider's default.
    #[setting(service, restart = "the speech service is made with it at startup", because = not_yet_live)]
    #[serde(default)]
    pub voice: Option<String>,

    /// The Python interpreter Kokoro runs under (e.g. `.venv/bin/python3`),
    /// with `provider = "local"`.
    #[setting(
        node,
        restart = "the speech service is made with it at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub python_path: Option<String>,

    /// The local engine, with `provider = "local"`. Default: `kokoro`.
    #[setting(service, restart = "the speech service is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_tts_engine")]
    pub engine: String,

    /// Where synthesized prompts and tones are cached on this node.
    #[setting(
        node,
        restart = "the speech service is made with it at startup, and the generated tones are written there", because = directory,
        format = "path"
    )]
    #[serde(default = "default_tts_cache_dir")]
    pub cache_dir: String,

    /// The most the cache may hold, in megabytes. Default: 100.
    #[setting(node, restart = "the speech service is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_tts_cache_max_size_mb")]
    pub cache_max_size_mb: usize,
}

fn default_tts_provider() -> String {
    "local".to_string()
}

fn default_tts_engine() -> String {
    "kokoro".to_string()
}

fn default_tts_language() -> String {
    "en-US".to_string()
}

fn default_tts_cache_dir() -> String {
    "/var/fcp/conference/tts_cache".to_string()
}

fn default_tts_cache_max_size_mb() -> usize {
    100
}

impl Default for TtsSection {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: default_tts_provider(),
            api_key: None,
            python_path: None,
            engine: default_tts_engine(),
            language: default_tts_language(),
            voice: None,
            cache_dir: default_tts_cache_dir(),
            cache_max_size_mb: default_tts_cache_max_size_mb(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership, `conference`:
    /// leave it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "conference-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a room and its meeting are in when nothing names one: the nil
    /// tenant unless set.
    #[setting(
        platform,
        restart = "the SIP handler, the conference handler and the HTTP API are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// Seconds a stop waits for the rooms' sessions to close before it forces
    /// them. Default: 30; 0 waits for ever (not recommended).
    #[setting(service, live)]
    #[serde(default = "default_shutdown_timeout_secs")]
    pub shutdown_timeout_secs: u64,

    /// On shutdown, how long (seconds) to keep serving the callers already
    /// here — refusing new ones and, in a cluster, advertised as draining so
    /// placement sends new participants elsewhere — before hanging up
    /// whoever is still connected. Default: 0 (hang up at once, as before).
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,

    /// Seconds between looks at the file and the stored sections for a change,
    /// which reloaded `[conference]` and `[ai]` live before C7.
    #[setting(
        unused = "the node takes every change from the settings store as the admin makes it (C7); there is no file watcher"
    )]
    #[serde(default = "default_config_reload_interval_secs")]
    pub config_reload_interval_secs: u64,
}

fn default_service_type() -> String {
    "conference".to_string()
}

fn default_shutdown_timeout_secs() -> u64 {
    30
}

fn default_config_reload_interval_secs() -> u64 {
    10
}

fn default_node_id() -> String {
    format!("conference-{}", uuid::Uuid::new_v4())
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
            shutdown_timeout_secs: default_shutdown_timeout_secs(),
            drain_wait_secs: 0,
            config_reload_interval_secs: default_config_reload_interval_secs(),
        }
    }
}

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

    /// SIP-over-TLS listener bind address (e.g. `0.0.0.0:5061`). Needs
    /// `tls_cert_path` / `tls_key_path`. Inter-node conference trunks
    /// arrive here and nowhere else.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub tls_bind: Option<String>,

    /// The peers whose `X-FCP-*` claims about a call this node believes,
    /// as addresses or CIDR ranges (`docs/EDGE_SECURITY.md` §2.3): the
    /// WebRTC gateway and the call manager, which name the record a leg
    /// belongs to in `X-FCP-Call-Id`. From any other peer those headers
    /// are taken away before anything reads them, since a caller who
    /// chooses the id chooses whose call their leg is billed against.
    /// Empty believes nobody. Inter-node trunks are not listed here:
    /// they prove themselves with a client certificate.
    #[setting(service, live)]
    #[serde(default)]
    pub trusted_edges: Vec<String>,

    /// PEM bundle of the CA(s) that (a) client certificates presented on
    /// the TLS and WSS listeners must chain to and (b) the certificates
    /// of peer nodes this node dials over TLS are accepted under. This is
    /// the cluster CA; it is what authenticates a trunk INVITE.
    #[setting(
        node,
        restart = "the TLS listeners' client-certificate check is built at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_client_ca_path: Option<String>,

    /// With `tls_client_ca_path`: `required` (default) refuses a TLS peer
    /// without a client certificate at the handshake; `optional` admits
    /// it with no identity, which a trunk INVITE is then rejected for.
    #[setting(
        service,
        restart = "the TLS listeners' client-certificate check is built at startup", because = not_yet_live
    )]
    #[serde(default = "default_tls_client_auth")]
    pub tls_client_auth: String,

    /// Certificate this node presents on outbound TLS (its identity to
    /// peers). Defaults to `tls_cert_path` / `tls_key_path`.
    #[setting(
        node,
        restart = "this node's outbound TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_client_cert_path: Option<String>,

    /// The private key of `tls_client_cert_path`.
    #[setting(
        node,
        restart = "this node's outbound TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_client_key_path: Option<String>,

    /// The address this node puts in its Contact and SDP, and advertises in
    /// cluster membership in place of an unspecified bind. Unset, it is
    /// detected from the host's interfaces.
    #[setting(
        node,
        restart = "the transports, the UAC, the SIP handler and the local URI are made with it at startup", because = socket
    )]
    pub local_ip: Option<String>,

    /// This node's own SIP URI, its From and Contact. Unset,
    /// `sip:conference@<local_ip>`, with the port when it is not 5060.
    #[setting(
        node,
        restart = "the UAC, the SIP handler and the conference handler are made with it at startup", because = socket
    )]
    pub local_uri: Option<String>,
}

fn default_sip_bind() -> String {
    "0.0.0.0:5060".to_string()
}

fn default_tls_client_auth() -> String {
    "required".to_string()
}

impl SipSection {
    /// The `(cert, key)` this node presents on outbound TLS, if any.
    pub fn tls_client_identity(&self) -> Option<(&str, &str)> {
        let cert = self
            .tls_client_cert_path
            .as_deref()
            .or(self.tls_cert_path.as_deref())?;
        let key = self
            .tls_client_key_path
            .as_deref()
            .or(self.tls_key_path.as_deref())?;
        Some((cert, key))
    }

    /// The SIP address to advertise in cluster membership, where the call
    /// manager's and the gateway's placement send callers and a migration's
    /// `Refer-To` sends a moved participant: `udp_bind` with an
    /// unspecified IP replaced by `local_ip`. Falls back to the bind as-is
    /// when nothing routable is known, or to `0.0.0.0:5060` when the bind
    /// does not parse (validation refuses that before it matters).
    pub fn advertised_address(&self) -> std::net::SocketAddr {
        let bind = self
            .udp_bind
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:5060".parse().unwrap());
        fcp_core::transport::advertised_address(bind, self.local_ip.as_deref())
    }

    /// The TLS listener address peers should dial: `tls_bind` with an
    /// unspecified IP replaced by `local_ip`. `None` without a TLS
    /// listener, or when the bind is unspecified and no `local_ip` is
    /// set (nothing routable to advertise).
    pub fn advertised_tls_address(&self) -> Option<std::net::SocketAddr> {
        let bind: std::net::SocketAddr = self.tls_bind.as_deref()?.parse().ok()?;
        if !bind.ip().is_unspecified() {
            return Some(bind);
        }
        let ip: std::net::IpAddr = self.local_ip.as_deref()?.parse().ok()?;
        Some(std::net::SocketAddr::new(ip, bind.port()))
    }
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
            tls_bind: None,
            trusted_edges: Vec::new(),
            tls_client_ca_path: None,
            tls_client_auth: default_tls_client_auth(),
            tls_client_cert_path: None,
            tls_client_key_path: None,
            local_ip: None,
            local_uri: None,
        }
    }
}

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

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the HTTP API listens. Loopback by default (`127.0.0.1:8090`); a
    /// non-loopback bind needs `auth_enabled` and `auth_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Require `auth_token` on the protected routes. Required on a non-loopback
    /// bind.
    #[setting(service, live)]
    #[serde(default)]
    pub auth_enabled: bool,

    /// Bearer token for the HTTP API, with `auth_enabled`.
    #[setting(service, live, secret)]
    pub auth_token: Option<String>,

    /// Requests a second one source address may make of the protected routes;
    /// unset or 0, no limit.
    #[setting(
        service,
        restart = "the rate limiter is made with the HTTP routes at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub rate_limit_rps: Option<u32>,

    /// The largest request body, in kilobytes. Default: 64.
    #[setting(
        service,
        restart = "the body limit is made with the HTTP routes at startup", because = not_yet_live
    )]
    #[serde(default = "default_max_body_size_kb")]
    pub max_body_size_kb: usize,

    /// Address peer nodes reach this HTTP API on, advertised in cluster
    /// membership for cross-node conference control. Defaults to
    /// `bind_address`, with an unspecified IP (`0.0.0.0`) replaced by
    /// `sip.local_ip`.
    #[setting(
        node,
        restart = "membership is joined at startup with it", because = not_yet_live,
        format = "address"
    )]
    #[serde(default)]
    pub advertised_address: Option<SocketAddr>,
}

fn default_http_bind() -> SocketAddr {
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8090)
}

fn default_max_body_size_kb() -> usize {
    64
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_http_bind(),
            auth_enabled: false,
            auth_token: None,
            rate_limit_rps: None,
            max_body_size_kb: default_max_body_size_kb(),
            advertised_address: None,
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
        restart = "the conference handler and the media addresses are made with it at startup", because = socket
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

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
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

    /// Seconds a post to the events server may take. Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_events_timeout_secs")]
    pub timeout_secs: u64,

    /// Attempts after the first for an event the events server did not take.
    /// Default: 3.
    #[setting(service, live)]
    #[serde(default = "default_events_max_retries")]
    pub max_retries: u32,

    /// Failures in a row after which the node stops posting for
    /// `circuit_breaker_cooldown_secs`. Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_events_cb_threshold")]
    pub circuit_breaker_threshold: u64,

    /// Seconds the node stops posting after too many failures, before it tries
    /// once. Default: 30.
    #[setting(service, live)]
    #[serde(default = "default_events_cb_cooldown_secs")]
    pub circuit_breaker_cooldown_secs: u64,

    /// Posts in flight at once. Default: 50.
    #[setting(service, live)]
    #[serde(default = "default_events_max_concurrent")]
    pub max_concurrent: usize,
}

fn default_events_timeout_secs() -> u64 {
    5
}
fn default_events_max_retries() -> u32 {
    3
}
fn default_events_cb_threshold() -> u64 {
    5
}
fn default_events_cb_cooldown_secs() -> u64 {
    30
}
fn default_events_max_concurrent() -> usize {
    50
}

impl Default for EventsSection {
    fn default() -> Self {
        Self {
            server_url: None,
            auth_token: None,
            timeout_secs: default_events_timeout_secs(),
            max_retries: default_events_max_retries(),
            circuit_breaker_threshold: default_events_cb_threshold(),
            circuit_breaker_cooldown_secs: default_events_cb_cooldown_secs(),
            max_concurrent: default_events_max_concurrent(),
        }
    }
}

/// AI participant configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiSection {
    /// Allow AI participants in rooms. Off by default.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,

    /// The AI service's API key (forge-engine also reads `FORGE_AI_API_KEY`
    /// when it recovers a session).
    #[setting(service, live, secret)]
    pub api_key: Option<String>,

    /// The AI model. Default: `gpt-4o-realtime-preview`.
    #[setting(service, live)]
    #[serde(default = "default_ai_model")]
    pub model: String,

    /// The voice the AI speaks in. Default: `alloy`.
    #[setting(service, live)]
    #[serde(default = "default_ai_voice")]
    pub voice: String,

    /// System instructions for the AI's behaviour; unset, the model's own.
    #[setting(service, live)]
    pub instructions: Option<String>,

    /// Another endpoint than the AI service's default.
    #[setting(service, live, format = "url")]
    pub endpoint: Option<String>,
}

fn default_ai_model() -> String {
    "gpt-4o-realtime-preview".to_string()
}

fn default_ai_voice() -> String {
    "alloy".to_string()
}

impl Default for AiSection {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: None,
            model: default_ai_model(),
            voice: default_ai_voice(),
            instructions: None,
            endpoint: None,
        }
    }
}

/// Conference-specific configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConferenceSection {
    /// The mixer's sample rate in hertz: 8000, 16000, 32000 or 48000. Default:
    /// 8000.
    #[setting(service, restart = "the conference bridge is built at startup", because = not_yet_live)]
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,

    /// Samples in a mixer frame: 20 ms at `sample_rate` (160 at 8 kHz). Another
    /// value is warned of.
    #[setting(service, restart = "the conference bridge is built at startup", because = not_yet_live)]
    #[serde(default = "default_frame_size")]
    pub frame_size: usize,

    /// Voice activity detection.
    #[setting(unused = "nothing reads it")]
    #[serde(default = "default_true")]
    pub enable_vad: bool,

    /// Default participant limit for new rooms.
    #[setting(unused = "a room's limit is its meeting's `max_participants`")]
    #[serde(default)]
    pub default_max_participants: usize,

    /// End a room when its last participant leaves, unless its meeting is
    /// permanent. On by default.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub auto_destroy_empty_rooms: bool,

    /// Where rooms are recorded, and streams written unless `hls.dir` says
    /// otherwise. Made at startup if missing.
    #[setting(
        node,
        restart = "the recording cleanup and the beacon's disk measure take it at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recordings_dir")]
    pub recordings_dir: String,

    /// Seconds a caller has to enter a PIN. Default: 10.
    #[setting(service, live)]
    #[serde(default = "default_pin_timeout_secs")]
    pub pin_timeout_secs: u64,

    /// Wrong PINs before the caller is hung up. Default: 3.
    #[setting(service, live)]
    #[serde(default = "default_max_pin_attempts")]
    pub max_pin_attempts: u32,

    /// Each participant's jitter buffer, in milliseconds. Default: 40.
    #[setting(service, live)]
    #[serde(default = "default_jitter_buffer_ms")]
    pub jitter_buffer_ms: u64,

    /// Let participants control the room by keypad (`*6` mute, `*7` louder
    /// and the rest). On by default.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub dtmf_enabled: bool,

    /// Seconds a meeting looked up is kept in memory; 0 looks it up each time.
    /// Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_cache_ttl_secs")]
    pub cache_ttl_secs: u64,

    /// Days a recording is kept when its tenant has no retention policy of its
    /// own; the tenant's policy wins. Unset or 0, kept for ever. Also how old a
    /// file no row knows must be before the sweep deletes it.
    #[setting(service, restart = "the recording cleanup task takes it at startup", because = not_yet_live)]
    #[serde(default)]
    pub recording_retention_days: Option<u32>,

    /// The audio codecs participants may use (`PCMU`, `PCMA`, `G722`, `G729`,
    /// `OPUS`, `L16`); unset, all the node supports.
    #[setting(service, live)]
    #[serde(default)]
    pub allowed_codecs: Option<Vec<String>>,

    /// Answer SDES-SRTP (`a=crypto`) for callers that offer it. Off by default.
    #[setting(service, live)]
    #[serde(default)]
    pub enable_srtp: bool,

    /// Where this node's video rooms run (design §15.7): `host`, or a
    /// GPU as `backend:address` — `cuda:0` for the first NVIDIA device.
    /// A GPU needs the `video-hwaccel` build feature and the FFmpeg it
    /// was built against; a device that does not open at start leaves
    /// the node on the host with a warning. A room on a device decodes,
    /// composes and encodes there, and runs on the host any stage the
    /// device lacks (VP8 and VP9 encoding on NVIDIA). Default: `host`.
    #[setting(node, restart = "the device is opened at startup", because = device)]
    #[serde(default = "default_video_device")]
    pub video_device: String,

    /// Threads in the video codec pool (decode, compose and encode never run on
    /// the async runtime). Unset, two fewer than the machine's cores, at least
    /// one.
    #[setting(
        node,
        restart = "the codec pool is made at startup", because = device,
        default = "two fewer than the machine's cores, at least one"
    )]
    #[serde(default)]
    pub video_codec_threads: Option<usize>,

    /// Offer callers only video codecs with a native binding compiled in
    /// (`video-vpx`, `video-openh264`, `video-dav1d` + `video-svt-av1`).
    /// Off, the raw test codec answers for every codec — for loopback
    /// tests only, never for a real phone. Default: on.
    #[setting(
        service,
        restart = "the node's video codecs are chosen and priced at startup", because = not_yet_live
    )]
    #[serde(default = "default_true")]
    pub video_native_codecs_only: bool,

    /// Seconds the video self-benchmark may take at start, pricing each
    /// usable codec on this node's codec pool before the first cluster
    /// heartbeat (design §9.3). `0` skips it and uses the phase 0 table.
    /// Default: 10.
    #[setting(node, restart = "the benchmark runs once, at startup", because = device)]
    #[serde(default = "default_video_benchmark_seconds")]
    pub video_benchmark_seconds: u64,

    /// Share of the codec pool's time the video budget may commit
    /// (0.05–1.0); the rest absorbs content harder than the benchmark's
    /// and the async side's work. Default: 0.8.
    #[setting(node, restart = "the video budget is worked out at startup", because = not_yet_live)]
    #[serde(default = "default_video_budget_headroom")]
    pub video_budget_headroom: f64,

    /// The node's link in megabits a second (FORWARDING_ROOMS §3): what
    /// every composite and forwarded stream it sends shares. A join is
    /// admitted only where its egress fits beside its codec time, and
    /// placement weighs what is left. Set it to the link's speed.
    /// Default: 1000.
    #[setting(node, restart = "the video budget is worked out at startup", because = not_yet_live)]
    #[serde(default = "default_video_egress_mbps")]
    pub video_egress_mbps: u32,

    /// Seconds a presenter may send nothing before the shared screen's
    /// floor is given up (design §15.6). Judged on packets, not frames:
    /// a slide that has not changed is still being shared. Default: 30.
    #[setting(service, live)]
    #[serde(default = "default_content_idle_secs")]
    pub content_idle_secs: u64,

    /// Where BFCP (RFC 8855) floor control for SIP room systems listens,
    /// UDP and TCP on the same address (design §15.6, 7e): a caller whose
    /// offer carries `m=application … UDP/BFCP` or `TCP/BFCP` beside an
    /// `a=content:slides` section is answered as its floor control server
    /// here. Unset, such sections are rejected and the floor is implicit.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default)]
    pub bfcp_bind: Option<std::net::SocketAddr>,

    /// Where announcement WAV files are kept: relative sound paths are found
    /// here. Made at startup if missing.
    #[setting(
        node,
        restart = "it is made at startup and the beacon measures it", because = directory,
        format = "path"
    )]
    #[serde(default = "default_announcements_dir")]
    pub announcements_dir: String,

    /// Seconds a participant waits for a moderator before being hung up.
    /// Default: 300; 0 waits for ever.
    #[setting(service, live)]
    #[serde(default = "default_max_wait_for_moderator_secs")]
    pub max_wait_for_moderator_secs: u64,

    /// How many attendees waiting in a webinar's lobby are let in each
    /// second once it goes live (`docs/WEBINARS.md` §2.6), so a thousand
    /// do not join the mixer in one frame. Default: 50.
    #[setting(service, live)]
    #[serde(default = "default_lobby_admit_per_sec")]
    pub lobby_admit_per_sec: u32,

    /// The longest an attendee waits in a webinar's lobby before being
    /// let go, in seconds. Default: 7200. Set 0 for unlimited.
    #[setting(service, live)]
    #[serde(default = "default_lobby_max_wait_secs")]
    pub lobby_max_wait_secs: u64,

    /// How long a live webinar's stage may be empty (no host, panelist or
    /// promoted attendee) before the webinar ends, in seconds: a host
    /// whose call drops has this long to call back. Default: 120.
    #[setting(service, live)]
    #[serde(default = "default_webinar_stage_grace_secs")]
    pub webinar_stage_grace_secs: u64,

    /// A webinar streamed out as HLS (`docs/WEBINARS.md` §2.8): the stage
    /// streams a webinar whose meeting asks for it (`streaming = "hls"`)
    /// while it is live.
    #[setting(section)]
    #[serde(default)]
    pub hls: HlsSection,
    /// Whether this node pushes a webinar to its RTMP destination
    /// (`docs/WEBINARS.md` W7). Needs the `rtmp` build.
    #[setting(section)]
    #[serde(default)]
    pub rtmp: RtmpSection,

    /// Seconds between repeats of the wait-for-moderator announcement: it plays
    /// once, then hold music (or silence) for this long, then again. Default:
    /// 30.
    #[setting(service, live)]
    #[serde(default = "default_moh_announcement_interval_secs")]
    pub moh_announcement_interval_secs: u64,

    /// INVITEs a second one source address may send, against PIN guessing and
    /// floods; 0, no limit. Default: 10.
    #[setting(service, live)]
    #[serde(default = "default_max_invite_rate")]
    pub max_invite_rate_per_ip: u32,

    /// The session timer (RFC 4028) in seconds: a session not refreshed within
    /// it is taken to be dead and ended. 0 turns session timers off. Default:
    /// 1800.
    #[setting(service, restart = "the session reaper is started, or not, at startup", because = not_yet_live)]
    #[serde(default = "default_session_expires_secs")]
    pub session_expires_secs: u64,

    /// The largest recording, in megabytes: a recording reaching it is stopped.
    /// 0, no limit. Default: 500.
    #[setting(service, restart = "the size check is started, or not, at startup", because = not_yet_live)]
    #[serde(default = "default_max_recording_size_mb")]
    pub max_recording_size_mb: u64,

    /// Participants across every room on this node, so many large rooms cannot
    /// exhaust its memory; 0, no limit (not recommended). Default: 500.
    #[setting(node, live)]
    #[serde(default = "default_max_participants_per_node")]
    pub max_participants_per_node: usize,

    /// The largest announcement file a room will play, in megabytes; 0, no
    /// limit. Default: 10.
    #[setting(service, live)]
    #[serde(default = "default_max_announcement_size_mb")]
    pub max_announcement_size_mb: u64,

    /// The shortest session timer (RFC 4028 Min-SE) a caller may ask for, in
    /// seconds. Default: 90.
    #[setting(service, live)]
    #[serde(default = "default_min_session_expires_secs")]
    pub min_session_expires_secs: u64,

    /// Meetings kept in memory at most. Default: 10000.
    #[setting(service, live)]
    #[serde(default = "default_meeting_cache_max_size")]
    pub meeting_cache_max_size: usize,

    /// Seconds between retention sweeps of recordings. Default: 3600.
    #[setting(service, restart = "the recording cleanup task takes it at startup", because = not_yet_live)]
    #[serde(default = "default_recording_cleanup_interval_secs")]
    pub recording_cleanup_interval_secs: u64,

    /// Seconds between checks of recordings against `max_recording_size_mb`.
    /// Default: 30.
    #[setting(service, restart = "the recording size monitor takes it at startup", because = not_yet_live)]
    #[serde(default = "default_recording_size_check_interval_secs")]
    pub recording_size_check_interval_secs: u64,

    /// The WAV file that asks for the PIN, when a meeting names none of its
    /// own. A relative path is found in `announcements_dir`.
    #[setting(service, live)]
    #[serde(default)]
    pub pin_prompt_sound: Option<String>,

    /// The WAV file played after a wrong PIN, when a meeting names none of its
    /// own.
    #[setting(service, live)]
    #[serde(default)]
    pub invalid_pin_sound: Option<String>,

    /// The WAV file played as hold music while participants wait for a
    /// moderator, when a meeting names none of its own.
    #[setting(service, live)]
    #[serde(default)]
    pub moh_sound: Option<String>,

    /// Seconds a dial-out from a room may ring before it is given up. Default:
    /// 30.
    #[setting(service, live)]
    #[serde(default = "default_dial_out_timeout_secs")]
    pub dial_out_timeout_secs: u64,

    /// The WAV file played when someone joins, when a meeting names none of its
    /// own. Unset, a built-in tone.
    #[setting(service, live)]
    #[serde(default)]
    pub join_sound: Option<String>,

    /// The WAV file played when someone leaves, when a meeting names none of
    /// its own. Unset, a built-in tone.
    #[setting(service, live)]
    #[serde(default)]
    pub exit_sound: Option<String>,

    /// What to record a room to: `wav` (mixed audio only, as recordings
    /// have always been), `webm` (VP8 or VP9 with Opus), `mp4` (H.264,
    /// HEVC or AV1 with Opus, fragmented — the container every player
    /// opens, and what a GPU node records on its encoder) or `auto`
    /// (design §15.9): MP4 when the meeting has video and this node can
    /// encode H.264 — natively or on its device — WebM when it can encode
    /// VP8 or VP9 instead, WAV otherwise. A build without the
    /// `recording-webm` / `recording-mp4` feature records what it can,
    /// and logs that at startup.
    #[setting(service, live)]
    #[serde(default = "default_recording_format")]
    pub recording_format: String,

    /// The codec a recording's video track uses: `auto` (the container's
    /// first codec this node encodes — H.264 for MP4, VP8 for WebM),
    /// `h264`, `hevc`, `av1` (MP4) or `vp8`, `vp9` (WebM). With
    /// `recording_format = auto` a named codec also picks its container.
    /// Ignored when the node cannot encode it.
    #[setting(service, live)]
    #[serde(default = "default_recording_video_codec")]
    pub recording_video_codec: String,

    /// The size a recording's video is written at, e.g. `720p` or
    /// `640x360`. The room's own is the default and the cap.
    #[setting(service, live)]
    #[serde(default)]
    pub recording_resolution: Option<String>,

    /// Opus bitrate for a recording's audio, in bits per second (6000 to
    /// 510000). Default: 64000.
    #[setting(service, live)]
    #[serde(default = "default_recording_audio_bitrate")]
    pub recording_audio_bitrate: u32,

    /// The secret join tokens are signed with — the same value as the
    /// admin API's `[conference] join_secret`. An INVITE carrying an
    /// `X-FCP-Join` header is admitted on the token's say-so (tenant,
    /// room, name, role) with no PIN; without this set, such an INVITE is
    /// refused. A secret: never stored with the section, each node keeps
    /// it from its own file and environment (`fcp_core::load_section`).
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub join_secret: Option<String>,
}

fn default_recording_format() -> String {
    "auto".to_string()
}

fn default_recording_video_codec() -> String {
    "auto".to_string()
}

fn default_recording_audio_bitrate() -> u32 {
    64_000
}

fn default_announcements_dir() -> String {
    "/var/fcp/conference/announcements".to_string()
}

fn default_sample_rate() -> u32 {
    8000
}

fn default_frame_size() -> usize {
    160
}

fn default_true() -> bool {
    true
}

fn default_video_benchmark_seconds() -> u64 {
    10
}

fn default_video_device() -> String {
    "host".to_string()
}

fn default_content_idle_secs() -> u64 {
    30
}

fn default_video_budget_headroom() -> f64 {
    0.8
}

fn default_video_egress_mbps() -> u32 {
    1000
}

fn default_recordings_dir() -> String {
    "/var/fcp/conference/recordings".to_string()
}

fn default_pin_timeout_secs() -> u64 {
    10
}

fn default_max_pin_attempts() -> u32 {
    3
}

fn default_jitter_buffer_ms() -> u64 {
    40
}

fn default_cache_ttl_secs() -> u64 {
    5
}

fn default_max_wait_for_moderator_secs() -> u64 {
    300
}

fn default_lobby_admit_per_sec() -> u32 {
    50
}

fn default_lobby_max_wait_secs() -> u64 {
    7200
}

fn default_webinar_stage_grace_secs() -> u64 {
    120
}

/// `[conference.hls]`: streaming a webinar out as HLS.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HlsSection {
    /// Whether this node streams at all. A build without the
    /// `recording-mp4` feature cannot, and says so at startup. Default:
    /// false.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,
    /// Each segment's target length in seconds; a segment ends at the first
    /// keyframe past it. Default: 2.
    #[setting(service, live)]
    #[serde(default = "default_hls_segment_secs")]
    pub segment_secs: u64,
    /// Where each sitting's stream is written, in a directory named for
    /// the sitting. Default: `hls` under `recordings_dir`.
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub dir: Option<String>,
    /// A bucket every stream is copied to as it is written (W6.3c): keys
    /// `<prefix><sitting>/<file>`, the prefix `hls/` unless set. A
    /// player's requests for segments are then sent there; the playlist
    /// is still served by the node. The bucket's objects must be readable
    /// by the players: public, or behind `public_url`.
    #[setting(section)]
    #[serde(default)]
    pub s3: Option<fcp_core::FirmwareS3Config>,
    /// The base URL players reach the bucket's objects by, a CDN in front
    /// of it: a segment is sent to `<public_url>/<key>`. Unset, the
    /// bucket's own URL.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub public_url: Option<String>,
}

impl Default for HlsSection {
    fn default() -> Self {
        Self {
            enabled: false,
            segment_secs: default_hls_segment_secs(),
            dir: None,
            s3: None,
            public_url: None,
        }
    }
}

fn default_hls_segment_secs() -> u64 {
    2
}

/// `[conference.rtmp]`: pushing a live webinar to a service over RTMP.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RtmpSection {
    /// Whether this node pushes at all: a webinar whose meeting has an RTMP
    /// destination is pushed from its stage while live. A build without
    /// the `rtmp` feature cannot, and says so at startup. Default: false.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,
    /// AAC's bit rate, bits a second. Default: 128 000.
    #[setting(service, live)]
    #[serde(default = "default_rtmp_audio_bitrate")]
    pub audio_bitrate: u32,
    /// How often a keyframe is asked for, in seconds: services want one
    /// every 2 to 4. Default: 2.
    #[setting(service, live)]
    #[serde(default = "default_rtmp_keyframe_secs")]
    pub keyframe_secs: u64,
}

impl Default for RtmpSection {
    fn default() -> Self {
        Self {
            enabled: false,
            audio_bitrate: default_rtmp_audio_bitrate(),
            keyframe_secs: default_rtmp_keyframe_secs(),
        }
    }
}

fn default_rtmp_audio_bitrate() -> u32 {
    128_000
}

fn default_rtmp_keyframe_secs() -> u64 {
    2
}

fn default_moh_announcement_interval_secs() -> u64 {
    30
}

fn default_max_invite_rate() -> u32 {
    10
}

fn default_session_expires_secs() -> u64 {
    1800
}

fn default_max_recording_size_mb() -> u64 {
    500
}

fn default_max_participants_per_node() -> usize {
    500
}

fn default_max_announcement_size_mb() -> u64 {
    10
}

fn default_min_session_expires_secs() -> u64 {
    90
}

fn default_meeting_cache_max_size() -> usize {
    10_000
}

fn default_recording_cleanup_interval_secs() -> u64 {
    3600
}

fn default_recording_size_check_interval_secs() -> u64 {
    30
}

fn default_dial_out_timeout_secs() -> u64 {
    30
}

impl Default for ConferenceSection {
    fn default() -> Self {
        Self {
            sample_rate: default_sample_rate(),
            frame_size: default_frame_size(),
            enable_vad: true,
            default_max_participants: 0,
            auto_destroy_empty_rooms: true,
            recordings_dir: default_recordings_dir(),
            pin_timeout_secs: default_pin_timeout_secs(),
            max_pin_attempts: default_max_pin_attempts(),
            jitter_buffer_ms: default_jitter_buffer_ms(),
            dtmf_enabled: true,
            cache_ttl_secs: default_cache_ttl_secs(),
            recording_retention_days: None,
            allowed_codecs: None,
            enable_srtp: false,
            video_device: default_video_device(),
            video_codec_threads: None,
            video_native_codecs_only: true,
            video_benchmark_seconds: default_video_benchmark_seconds(),
            video_budget_headroom: default_video_budget_headroom(),
            video_egress_mbps: default_video_egress_mbps(),
            content_idle_secs: default_content_idle_secs(),
            bfcp_bind: None,
            announcements_dir: default_announcements_dir(),
            max_wait_for_moderator_secs: default_max_wait_for_moderator_secs(),
            lobby_admit_per_sec: default_lobby_admit_per_sec(),
            lobby_max_wait_secs: default_lobby_max_wait_secs(),
            webinar_stage_grace_secs: default_webinar_stage_grace_secs(),
            hls: HlsSection::default(),
            rtmp: RtmpSection::default(),
            moh_announcement_interval_secs: default_moh_announcement_interval_secs(),
            max_invite_rate_per_ip: default_max_invite_rate(),
            session_expires_secs: default_session_expires_secs(),
            max_recording_size_mb: default_max_recording_size_mb(),
            max_participants_per_node: default_max_participants_per_node(),
            max_announcement_size_mb: default_max_announcement_size_mb(),
            min_session_expires_secs: default_min_session_expires_secs(),
            meeting_cache_max_size: default_meeting_cache_max_size(),
            recording_cleanup_interval_secs: default_recording_cleanup_interval_secs(),
            recording_size_check_interval_secs: default_recording_size_check_interval_secs(),
            pin_prompt_sound: None,
            invalid_pin_sound: None,
            moh_sound: None,
            dial_out_timeout_secs: default_dial_out_timeout_secs(),
            join_sound: None,
            exit_sound: None,
            recording_format: default_recording_format(),
            recording_video_codec: default_recording_video_codec(),
            recording_resolution: None,
            recording_audio_bitrate: default_recording_audio_bitrate(),
            join_secret: None,
        }
    }
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `storage.redis_url`: the registry of
    /// rooms, placement, inter-node trunks and cross-node control. Off by
    /// default.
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

    /// How often inter-node conference trunks are reconciled against the
    /// conference registry, in seconds (default: 2). Trunks are also
    /// reconciled immediately on every local join and leave; this bounds
    /// how long a peer that started hosting a room waits to be trunked.
    #[setting(service, restart = "the inter-node trunk tasks take it at startup", because = not_yet_live)]
    #[serde(default = "default_trunk_reconcile_interval")]
    pub trunk_reconcile_interval_secs: u64,

    /// An inter-node trunk that has received no RTP for this long (seconds)
    /// is presumed dead — its peer crashed, restarted, or lost the session
    /// — and is torn down so the reconciler dials it again. Trunks send a
    /// frame every 20 ms even when silent, so this measures liveness, not
    /// speech. Default: 30. `0` disables the check.
    #[setting(service, restart = "the inter-node trunk tasks take it at startup", because = not_yet_live)]
    #[serde(default = "default_trunk_rtp_timeout")]
    pub trunk_rtp_timeout_secs: u64,

    /// Encrypt inter-node trunk media with SDES-SRTP (AES_CM_128_HMAC_SHA1_80),
    /// keyed over the mutual-TLS signaling. Default: true. A dialing node
    /// that offers SRTP refuses an answer without it, so set the same value
    /// on every conference node.
    #[setting(service, restart = "the inter-node trunk tasks take it at startup", because = not_yet_live)]
    #[serde(default = "default_trunk_srtp")]
    pub trunk_srtp: bool,

    /// How often a node tells the peers hosting a room who is speaking
    /// on it, so every node runs the same active-speaker rule over the
    /// same candidates (`docs/DISTRIBUTED_CONFERENCING.md`). It has to
    /// be well inside the 800 ms a challenger needs to take the floor,
    /// or the nodes would decide on stale levels. 0 turns cross-node
    /// speaker agreement off: each node then picks from its own callers
    /// and a peer's tile never wins.
    #[setting(service, restart = "the cross-node speaker task takes it at startup", because = not_yet_live)]
    #[serde(default = "default_speaker_interval")]
    pub speaker_interval_ms: u64,

    /// Shared secret conference nodes present to one another for
    /// cross-node control (lock, kick, mute, gain, announce, end) over
    /// each other's `/internal` HTTP routes. The same value on every
    /// conference node. Without it a control request only reaches the
    /// node it was sent to.
    #[setting(
        service,
        restart = "membership and the cluster's control are made with it at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub secret: Option<String>,
    /// When this node drains, how long (seconds) the holder of a caller's
    /// leg has to move the caller to another node after the REFER before
    /// the caller is given up on and hung up with the rest
    /// (`docs/DISTRIBUTED_CONFERENCING.md`, phase 5). Default: 15.
    /// Migration needs `secret`.
    #[setting(
        service,
        restart = "membership and the cluster's control are made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_migration_timeout")]
    pub migration_timeout_secs: u64,
}

fn default_migration_timeout() -> u64 {
    15
}

fn default_speaker_interval() -> u64 {
    400
}

fn default_heartbeat_interval() -> u64 {
    5
}
fn default_heartbeat_ttl() -> u64 {
    15
}
fn default_trunk_reconcile_interval() -> u64 {
    2
}
fn default_trunk_rtp_timeout() -> u64 {
    30
}
fn default_trunk_srtp() -> bool {
    true
}

impl Default for ClusterSection {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            heartbeat_interval_secs: default_heartbeat_interval(),
            heartbeat_ttl_secs: default_heartbeat_ttl(),
            trunk_reconcile_interval_secs: default_trunk_reconcile_interval(),
            trunk_rtp_timeout_secs: default_trunk_rtp_timeout(),
            trunk_srtp: default_trunk_srtp(),
            speaker_interval_ms: default_speaker_interval(),
            secret: None,
            migration_timeout_secs: default_migration_timeout(),
        }
    }
}

/// Validate configuration for logical consistency.
/// Called at startup to fail fast on misconfigured values. The binary checks
/// the video device and the recording's format, codec and size first
/// (`fcp-conference-server`'s `config::validate_config`), since those need
/// the media stack.
pub fn validate_config(config: &ConferenceServerConfig) -> Result<()> {
    validate_node_file(config)?;
    validate_http_tokens(&config.http)
}

/// Where video runs and what a room is recorded to, by name: the rules the
/// conference server also checks with the media stack, here so that the
/// admin refuses a value every node would (`docs/LIVE_SETTINGS.md` L0b found
/// `recording_format` and `recording_video_codec` saved by the admin and
/// refused by the nodes).
fn validate_recording_and_device(c: &ConferenceSection) -> Result<()> {
    let device = c.video_device.trim();
    let device_ok = device.eq_ignore_ascii_case("host")
        || device.eq_ignore_ascii_case("cpu")
        || device.split_once(':').is_some_and(|(backend, address)| {
            ["cuda", "vaapi", "qsv"].contains(&backend.to_ascii_lowercase().as_str())
                && !address.is_empty()
        });
    if !device_ok {
        anyhow::bail!(
            "conference.video_device '{}' is not `host` or a device like `cuda:0`",
            c.video_device
        );
    }
    let format = c.recording_format.to_ascii_lowercase();
    if !["auto", "wav", "webm", "mp4"].contains(&format.as_str()) {
        anyhow::bail!(
            "conference.recording_format '{}' is not one of auto, wav, webm, mp4",
            c.recording_format
        );
    }
    let codec = match c.recording_video_codec.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => None,
        "h264" | "avc" => Some("h264"),
        "hevc" | "h265" => Some("hevc"),
        "av1" => Some("av1"),
        "vp8" => Some("vp8"),
        "vp9" => Some("vp9"),
        _ => anyhow::bail!(
            "conference.recording_video_codec '{}' is not one of auto, h264, hevc, av1, vp8, vp9",
            c.recording_video_codec
        ),
    };
    let carried: &[&str] = match format.as_str() {
        "mp4" => &["h264", "hevc", "av1"],
        "webm" => &["vp8", "vp9"],
        _ => &[],
    };
    if let Some(codec) = codec {
        if !carried.is_empty() && !carried.contains(&codec) {
            anyhow::bail!(
                "conference.recording_video_codec '{}' is not a codec {format} carries ({})",
                c.recording_video_codec,
                carried.join(", ")
            );
        }
    }
    if let Some(res) = &c.recording_resolution {
        let r = res.trim();
        let ok = ["180p", "360p", "720p", "1080p"].contains(&r)
            || r.split_once('x')
                .is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok());
        if !ok {
            anyhow::bail!(
                "conference.recording_resolution '{res}' is not a size like 720p or 1280x720"
            );
        }
    }
    if c.recording_audio_bitrate < 6_000 || c.recording_audio_bitrate > 510_000 {
        anyhow::bail!(
            "conference.recording_audio_bitrate must be between 6000 and 510000 bits per second"
        );
    }
    Ok(())
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C7): [`validate_config`] without its two rules on `http.auth_token`, a
/// token the node commonly pins (`FCP_CONFERENCE_AUTH_TOKEN`) and the store
/// never sees. The node holds itself to the whole rule with its pins at
/// every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &ConferenceServerConfig) -> Result<()> {
    validate_recording_and_device(&config.conference)?;
    // RTP port range
    if config.media.rtp_port_start >= config.media.rtp_port_end {
        anyhow::bail!(
            "media.rtp_port_start ({}) must be less than rtp_port_end ({})",
            config.media.rtp_port_start,
            config.media.rtp_port_end
        );
    }

    // SIP bind addresses must be parseable as SocketAddr and WSS requires TLS paths.
    fcp_sip::validate_sip_binds(
        &config.sip.udp_bind,
        &config.sip.tcp_bind,
        config.sip.ws_bind.as_deref(),
        config.sip.wss_bind.as_deref(),
        config.sip.tls_cert_path.as_deref(),
        config.sip.tls_key_path.as_deref(),
    )?;

    // SIP/TLS listener and mutual-TLS material
    if let Some(ref tls_bind) = config.sip.tls_bind {
        tls_bind.parse::<std::net::SocketAddr>().map_err(|e| {
            anyhow::anyhow!("sip.tls_bind '{}' is not a socket address: {}", tls_bind, e)
        })?;
        if config.sip.tls_cert_path.is_none() || config.sip.tls_key_path.is_none() {
            anyhow::bail!("sip.tls_bind requires sip.tls_cert_path and sip.tls_key_path");
        }
    }
    match config.sip.tls_client_auth.as_str() {
        "required" | "optional" => {}
        other => anyhow::bail!(
            "sip.tls_client_auth must be 'required' or 'optional', got '{}'",
            other
        ),
    }
    if config.sip.tls_client_cert_path.is_some() != config.sip.tls_client_key_path.is_some() {
        anyhow::bail!("sip.tls_client_cert_path and sip.tls_client_key_path must be set together");
    }
    if config.cluster.enabled && config.cluster.trunk_reconcile_interval_secs == 0 {
        anyhow::bail!("cluster.trunk_reconcile_interval_secs must be at least 1");
    }

    // Sample rate must be a standard telephony rate
    match config.conference.sample_rate {
        8000 | 16000 | 32000 | 48000 => {}
        other => anyhow::bail!(
            "conference.sample_rate {} is not a supported rate (8000, 16000, 32000, 48000)",
            other
        ),
    }

    // Frame size should be consistent with sample rate (expect 20ms frames)
    let expected_frame_size = (config.conference.sample_rate / 50) as usize; // 20ms
    if config.conference.frame_size != expected_frame_size {
        tracing::warn!(
            configured = config.conference.frame_size,
            expected = expected_frame_size,
            sample_rate = config.conference.sample_rate,
            "conference.frame_size does not match 20ms at configured sample_rate"
        );
    }

    // Allowed codecs (if set) must be recognized names
    if let Some(ref codecs) = config.conference.allowed_codecs {
        let known = ["PCMU", "PCMA", "G722", "G729", "OPUS", "L16"];
        for codec in codecs {
            let upper = codec.to_uppercase();
            if !known.contains(&upper.as_str()) {
                anyhow::bail!(
                    "conference.allowed_codecs: unknown codec '{}' (known: {:?})",
                    codec,
                    known
                );
            }
        }
    }

    let http = &config.http;
    if !http.bind_address.ip().is_loopback() && !http.auth_enabled {
        anyhow::bail!(
            "http.auth_enabled must be true when binding the conference HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

/// Every rule on `[http]`: auth on a public bind, and its token.
#[cfg(test)]
fn validate_http_config(http: &HttpSection) -> Result<()> {
    if !http.bind_address.ip().is_loopback() && !http.auth_enabled {
        anyhow::bail!("http.auth_enabled must be true on a non-loopback bind");
    }
    validate_http_tokens(http)
}

/// The HTTP API's token rules: a token when auth is on, and one on a
/// public bind.
fn validate_http_tokens(http: &HttpSection) -> Result<()> {
    let public_bind = !http.bind_address.ip().is_loopback();
    let has_token = http
        .auth_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|token| !token.is_empty());

    if http.auth_enabled && !has_token {
        anyhow::bail!(
            "http.auth_enabled is true but no auth_token is configured — either set auth_token or disable auth"
        );
    }

    if public_bind && !has_token {
        anyhow::bail!(
            "http.auth_token must be set when binding the conference HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

/// Load configuration from file or use defaults.
pub fn load_config(config_path: Option<&Path>) -> Result<ConferenceServerConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-conference-server.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            ConferenceServerConfig::default()
        }
    };

    info!(
        node_id = %config.service.node_id,
        default_tenant_id = %config.service.default_tenant_id,
        udp_bind = %config.sip.udp_bind,
        tcp_bind = %config.sip.tcp_bind,
        http_bind = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        trunks = config.trunks.len(),
        "Configuration loaded"
    );

    Ok(config)
}

fn load_config_from_file(path: &Path) -> Result<ConferenceServerConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: ConferenceServerConfig = crate::parse_file("conference", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    /// What the admin takes for a room's recording and the video device is
    /// what every node takes: a name the media stack does not know is
    /// refused at the admin, not saved and then refused by every node.
    #[test]
    fn the_admin_refuses_what_the_nodes_would() {
        let base = super::ConferenceServerConfig::default();
        assert!(super::validate_node_file(&base).is_ok());
        let with = |f: &dyn Fn(&mut super::ConferenceSection)| {
            let mut c = super::ConferenceServerConfig::default();
            f(&mut c.conference);
            super::validate_node_file(&c)
        };
        assert!(with(&|c| c.recording_format = "auto-live".into()).is_err());
        assert!(with(&|c| c.recording_video_codec = "auto-live".into()).is_err());
        assert!(with(&|c| {
            c.recording_format = "webm".into();
            c.recording_video_codec = "h264".into();
        })
        .is_err());
        assert!(with(&|c| {
            c.recording_format = "mp4".into();
            c.recording_video_codec = "hevc".into();
        })
        .is_ok());
        assert!(with(&|c| c.video_device = "cuda:0".into()).is_ok());
        assert!(with(&|c| c.video_device = "gpu".into()).is_err());
        assert!(with(&|c| c.recording_resolution = Some("720p".into())).is_ok());
        assert!(with(&|c| c.recording_resolution = Some("big".into())).is_err());
        assert!(with(&|c| c.recording_audio_bitrate = 1).is_err());
    }

    /// The settings that belong to a host rather than to the service stay
    /// each node's own when a section every conference node shares is
    /// loaded from the database (`fcp_core::load_section`): two nodes would
    /// otherwise run on one node's RTP ports, directories and device.
    #[test]
    fn a_node_keeps_its_own_host_settings_over_the_shared_section() {
        let own: super::ConferenceServerConfig = toml::from_str(
            r#"
[media]
rtp_port_start = 30000
rtp_port_end = 30100
public_ip = "5.6.7.8"

[conference]
recordings_dir = "/var/lib/fcp/recordings-b"
announcements_dir = "/var/lib/fcp/ann-b"
video_device = "cuda:0"
video_codec_threads = 4
join_secret = "s3cret"

[cluster]
region = "eu-west"
"#,
        )
        .unwrap();
        let kept = |value: serde_json::Value| fcp_core::split_section(&value).1;
        let media = kept(serde_json::to_value(&own.media).unwrap());
        for key in ["rtp_port_start", "rtp_port_end", "public_ip"] {
            assert!(media.get(key).is_some(), "media.{key}");
        }
        let conference = kept(serde_json::to_value(&own.conference).unwrap());
        for key in [
            "recordings_dir",
            "announcements_dir",
            "video_device",
            "video_codec_threads",
            "bfcp_bind",
            "join_secret",
        ] {
            assert!(conference.get(key).is_some(), "conference.{key}");
        }
        assert!(
            conference.get("recording_format").is_none(),
            "service settings stay shared"
        );
        let cluster = kept(serde_json::to_value(&own.cluster).unwrap());
        assert!(cluster.get("region").is_some());
        assert!(cluster.get("trunk_srtp").is_none());
    }

    use super::*;

    #[test]
    fn test_default_config() {
        let config = ConferenceServerConfig::default();
        assert_eq!(config.service.service_type, "conference");
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address, "127.0.0.1:8090".parse().unwrap());
        assert_eq!(config.conference.sample_rate, 8000);
        assert_eq!(config.conference.frame_size, 160);
        assert!(config.conference.enable_vad);
        assert!(config.conference.auto_destroy_empty_rooms);
        assert_eq!(config.conference.max_pin_attempts, 3);
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "conference"
node_id = "conf-test-01"
default_tenant_id = "00000000-0000-0000-0000-000000000123"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
local_ip = "192.168.1.100"

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:8090"

[media]
rtp_port_start = 20000
rtp_port_end = 30000
codecs = ["PCMU", "PCMA"]

[conference]
sample_rate = 8000
frame_size = 160
enable_vad = true
default_max_participants = 100
auto_destroy_empty_rooms = true
recordings_dir = "/data/recordings"
pin_timeout_secs = 15
max_pin_attempts = 5
"#;
        let config: ConferenceServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "conf-test-01");
        assert_eq!(
            config.service.default_tenant_id,
            "00000000-0000-0000-0000-000000000123".parse().unwrap()
        );
        assert_eq!(config.conference.default_max_participants, 100);
        assert_eq!(config.conference.pin_timeout_secs, 15);
        assert_eq!(config.conference.max_pin_attempts, 5);
    }

    #[test]
    fn test_public_http_bind_requires_auth() {
        let http = HttpSection {
            bind_address: "0.0.0.0:8090".parse().unwrap(),
            auth_enabled: false,
            auth_token: None,
            rate_limit_rps: None,
            max_body_size_kb: default_max_body_size_kb(),
            advertised_address: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8090".parse().unwrap(),
            auth_enabled: true,
            auth_token: None,
            rate_limit_rps: None,
            max_body_size_kb: default_max_body_size_kb(),
            advertised_address: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8090".parse().unwrap(),
            auth_enabled: true,
            auth_token: Some("secret".to_string()),
            rate_limit_rps: None,
            max_body_size_kb: default_max_body_size_kb(),
            advertised_address: None,
        };
        assert!(validate_http_config(&http).is_ok());
    }

    #[test]
    fn tls_bind_requires_certificate_material() {
        let mut config = ConferenceServerConfig::default();
        config.sip.tls_bind = Some("0.0.0.0:5061".to_string());
        assert!(
            validate_config(&config).is_err(),
            "tls_bind without cert/key"
        );

        config.sip.tls_cert_path = Some("/etc/fcp/node.crt".to_string());
        config.sip.tls_key_path = Some("/etc/fcp/node.key".to_string());
        assert!(validate_config(&config).is_ok());

        config.sip.tls_bind = Some("not-an-address".to_string());
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn tls_client_auth_mode_and_identity_pairing_are_checked() {
        let mut config = ConferenceServerConfig::default();
        config.sip.tls_client_auth = "sometimes".to_string();
        assert!(validate_config(&config).is_err());
        config.sip.tls_client_auth = "optional".to_string();
        assert!(validate_config(&config).is_ok());

        config.sip.tls_client_cert_path = Some("/etc/fcp/client.crt".to_string());
        assert!(validate_config(&config).is_err(), "cert without key");
        config.sip.tls_client_key_path = Some("/etc/fcp/client.key".to_string());
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn tls_client_identity_falls_back_to_listener_certificate() {
        let mut sip = SipSection::default();
        assert!(sip.tls_client_identity().is_none());
        sip.tls_cert_path = Some("node.crt".to_string());
        sip.tls_key_path = Some("node.key".to_string());
        assert_eq!(sip.tls_client_identity(), Some(("node.crt", "node.key")));
        sip.tls_client_cert_path = Some("client.crt".to_string());
        sip.tls_client_key_path = Some("client.key".to_string());
        assert_eq!(
            sip.tls_client_identity(),
            Some(("client.crt", "client.key"))
        );
    }

    #[test]
    fn advertised_address_substitutes_local_ip_for_unspecified_bind() {
        let mut sip = SipSection::default();
        // The default bind is unspecified and nothing routable is known.
        assert_eq!(sip.advertised_address(), "0.0.0.0:5060".parse().unwrap());
        sip.udp_bind = "0.0.0.0:5074".to_string();
        sip.local_ip = Some("10.0.0.20".to_string());
        assert_eq!(sip.advertised_address(), "10.0.0.20:5074".parse().unwrap());
        sip.udp_bind = "10.0.0.21:5075".to_string();
        assert_eq!(sip.advertised_address(), "10.0.0.21:5075".parse().unwrap());
    }

    #[test]
    fn advertised_tls_address_substitutes_local_ip_for_unspecified_bind() {
        let mut sip = SipSection::default();
        assert!(sip.advertised_tls_address().is_none());
        sip.tls_bind = Some("0.0.0.0:5061".to_string());
        assert!(
            sip.advertised_tls_address().is_none(),
            "nothing routable to advertise"
        );
        sip.local_ip = Some("10.0.0.20".to_string());
        assert_eq!(
            sip.advertised_tls_address(),
            Some("10.0.0.20:5061".parse().unwrap())
        );
        sip.tls_bind = Some("10.0.0.21:5062".to_string());
        assert_eq!(
            sip.advertised_tls_address(),
            Some("10.0.0.21:5062".parse().unwrap())
        );
    }

    #[test]
    fn advertised_http_address_prefers_explicit_then_routable_bind() {
        let mut config = ConferenceServerConfig::default();
        // Default bind is loopback: routable as-is.
        assert_eq!(config.advertised_http_address(), config.http.bind_address);

        config.http.bind_address = "0.0.0.0:8090".parse().unwrap();
        // Nothing better known: the bind is all there is.
        assert_eq!(
            config.advertised_http_address(),
            "0.0.0.0:8090".parse().unwrap()
        );
        config.sip.local_ip = Some("10.0.0.20".to_string());
        assert_eq!(
            config.advertised_http_address(),
            "10.0.0.20:8090".parse().unwrap()
        );
        config.http.advertised_address = Some("192.0.2.5:9000".parse().unwrap());
        assert_eq!(
            config.advertised_http_address(),
            "192.0.2.5:9000".parse().unwrap()
        );
    }

    #[test]
    fn resilience_settings_have_safe_defaults_and_parse() {
        let defaults = ConferenceServerConfig::default();
        assert_eq!(
            defaults.service.drain_wait_secs, 0,
            "hang up at once, as before"
        );
        assert_eq!(defaults.cluster.trunk_rtp_timeout_secs, 30);
        assert!(defaults.cluster.trunk_srtp);

        let toml_str = r#"
[service]
drain_wait_secs = 120

[cluster]
trunk_rtp_timeout_secs = 0
trunk_srtp = false
"#;
        let config: ConferenceServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.drain_wait_secs, 120);
        assert_eq!(config.cluster.trunk_rtp_timeout_secs, 0);
        assert!(!config.cluster.trunk_srtp);
    }

    #[test]
    fn cluster_secret_and_advertised_address_parse() {
        let toml_str = r#"
[http]
bind_address = "0.0.0.0:8090"
advertised_address = "10.0.0.20:8090"

[cluster]
enabled = true
secret = "s3cret"
"#;
        let config: ConferenceServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.cluster.secret.as_deref(), Some("s3cret"));
        assert_eq!(
            config.http.advertised_address,
            Some("10.0.0.20:8090".parse().unwrap())
        );
        let defaults = ConferenceServerConfig::default();
        assert!(defaults.cluster.secret.is_none());
        assert!(defaults.http.advertised_address.is_none());
    }

    #[test]
    fn trunk_reconcile_interval_must_be_positive_in_cluster_mode() {
        let mut config = ConferenceServerConfig::default();
        assert_eq!(config.cluster.trunk_reconcile_interval_secs, 2);
        config.cluster.enabled = true;
        config.cluster.trunk_reconcile_interval_secs = 0;
        assert!(validate_config(&config).is_err());
    }
}
