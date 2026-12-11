use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing::info;

/// WebRTC gateway configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GatewayConfig {
    /// What this node calls itself, and how it leaves service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// The gateway's HTTP API: where browsers and operators reach it, CORS, the
    /// rate limit, the join page.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// RTP ports and the address media is reached at.
    #[setting(section)]
    #[serde(default)]
    pub media: MediaSection,

    /// The SIP side: where it listens, and the call manager calls go through.
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// The browser side: ICE servers and the timeouts of a browser's session.
    #[setting(section)]
    #[serde(default)]
    pub webrtc: WebRtcSection,

    /// HTTPS in place of HTTP.
    #[setting(section)]
    #[serde(default)]
    pub tls: TlsSection,

    /// Operator tokens.
    #[setting(section)]
    #[serde(default)]
    pub auth: AuthSection,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// The Redis this node uses.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// The CDR pipeline's node side (`docs/CDR_PIPELINE.md`). The gateway
    /// keeps no database, so its session records need `spool_dir`,
    /// `sink = "stream"` and `storage.redis_url`, and an `fcp-jobs`
    /// processor to store them.
    #[setting(section)]
    #[serde(default)]
    pub cdr: fcp_cdr::NodeConfig,

    /// What this node accepts, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional;
    /// unset is unlimited, as it was before the section existed.
    #[setting(section)]
    #[serde(default)]
    pub admission: fcp_sbc_core::AdmissionSection,

    /// Cluster membership.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// How room joins reach the conference server.
    #[setting(section)]
    #[serde(default)]
    pub conference: ConferenceSection,

    /// Emergency numbers dialled from a browser (`docs/WEBRTC.md`,
    /// `docs/E911_BLOCK_2.md` §4).
    #[setting(section)]
    #[serde(default)]
    pub e911: E911Section,
    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C7).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

/// Emergency numbers dialled from a browser (`docs/WEBRTC.md`,
/// `docs/E911_BLOCK_2.md` §4). The gateway only decides whether a call is
/// one — the call manager it goes through classifies it again against the
/// tenant's own numbers, locates the caller and routes it — so these should
/// cover every tenant's numbers.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct E911Section {
    /// Numbers that are emergency calls. Default: the platform's list.
    #[setting(content = "the tenant's `emergency_configs` (§2.9, C9)")]
    #[serde(default = "default_emergency_numbers")]
    pub emergency_numbers: Vec<String>,
    /// Numbers that are emergency test calls (933). Default: the platform's
    /// list.
    #[setting(content = "the tenant's `emergency_configs` (§2.9, C9)")]
    #[serde(default = "default_test_numbers")]
    pub test_numbers: Vec<String>,
    /// Outside-line prefixes dialled before an emergency number (`9` in
    /// `9911`). Default: the platform's list.
    #[setting(content = "the tenant's `emergency_configs` (§2.9, C9)")]
    #[serde(default = "default_dial_prefixes")]
    pub dial_prefixes: Vec<String>,
}

fn default_emergency_numbers() -> Vec<String> {
    fcp_core::e911::DEFAULT_EMERGENCY_NUMBERS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn default_test_numbers() -> Vec<String> {
    fcp_core::e911::DEFAULT_TEST_NUMBERS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn default_dial_prefixes() -> Vec<String> {
    fcp_core::e911::DEFAULT_DIAL_PREFIXES
        .iter()
        .map(|s| s.to_string())
        .collect()
}

impl Default for E911Section {
    fn default() -> Self {
        Self {
            emergency_numbers: default_emergency_numbers(),
            test_numbers: default_test_numbers(),
            dial_prefixes: default_dial_prefixes(),
        }
    }
}

impl E911Section {
    /// These lists, as every tenant's are classified with them (C9f2).
    pub fn lists(&self) -> fcp_core::e911::EmergencyNumberLists {
        fcp_core::e911::EmergencyNumberLists {
            emergency_numbers: self.emergency_numbers.clone(),
            test_numbers: self.test_numbers.clone(),
            dial_prefixes: self.dial_prefixes.clone(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership,
    /// `webrtc-gateway`: leave it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "webrtc-gw-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// Seconds a stop was to wait for the HTTP connections to finish.
    #[setting(
        unused = "a stop waits for the HTTP connections however long they take; the value is only logged"
    )]
    #[serde(default = "default_shutdown_timeout_secs")]
    pub shutdown_timeout_secs: u64,

    /// Seconds a drain gives the browsers on this node to move to another
    /// one before it ends what is left
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A room session is told
    /// where to go and moves itself; a call to a SIP phone has nowhere to
    /// go and is simply waited for. Zero — the default — is what this
    /// binary always did: it stops where it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "webrtc-gateway".to_string()
}

fn default_node_id() -> String {
    format!("webrtc-gw-{}", uuid::Uuid::new_v4())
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
            drain_wait_secs: 0,
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the HTTP (or, with `[tls] enabled`, HTTPS) API listens. Default:
    /// `0.0.0.0:8080`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Answer cross-origin requests from `allowed_origins`. Off by default.
    #[setting(
        service,
        restart = "the HTTP routes and their CORS layer are made at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub enable_cors: bool,

    /// The origins a browser may call the API from, with `enable_cors`.
    #[setting(
        service,
        restart = "the HTTP routes and their CORS layer are made at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub allowed_origins: Vec<String>,

    /// Requests one client may make in `rate_limit_window_secs`. Default: 120.
    #[setting(service, restart = "the rate limiter is made at startup", because = not_yet_live)]
    #[serde(default = "default_rate_limit_requests")]
    pub rate_limit_requests: usize,

    /// The rate limit's window, in seconds. Default: 60.
    #[setting(service, restart = "the rate limiter is made at startup", because = not_yet_live)]
    #[serde(default = "default_rate_limit_window_secs")]
    pub rate_limit_window_secs: u64,

    /// Serve the built-in join page at `/join` (no credential needed to
    /// load it; joining still needs `public_join` or an operator token).
    #[setting(service, live)]
    #[serde(default)]
    pub serve_join_page: bool,

    /// Proxies whose `X-Forwarded-For` names the real client. With none,
    /// the connection's own address is the client's — which behind a proxy
    /// is the proxy's (`docs/E911_BLOCK_2.md` §6.2).
    #[setting(service, live)]
    #[serde(default)]
    pub trusted_proxies: Vec<std::net::IpAddr>,

    /// Let `POST /v1/rooms/{room}/join` be called without an operator
    /// token. The join token inside the request is what admits the caller
    /// (the conference server verifies it); the rate limit bounds abuse.
    #[setting(service, live)]
    #[serde(default)]
    pub public_join: bool,

    /// Where a browser reaches this node — `https://gw2.example.com` —
    /// advertised in the cluster heartbeat so a draining peer can send
    /// its browsers here (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    /// `bind_address` is no use for that: it is what the node listens on,
    /// often `0.0.0.0`. A gateway that sets nothing takes no handovers,
    /// and its own browsers are told to come back where they are — which
    /// is right behind a load balancer and wrong without one.
    #[setting(
        node,
        restart = "membership is joined at startup with it, and the beacon names it", because = not_yet_live,
        format = "url"
    )]
    #[serde(default)]
    pub public_url: Option<String>,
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
            serve_join_page: false,
            public_join: false,
            trusted_proxies: Vec::new(),
            public_url: None,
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

    /// The address put in SDP for this node's RTP, needed behind NAT or in a
    /// container. Unset, `sip.local_ip` or the detected address.
    #[setting(node, restart = "the session manager is made with it at startup", because = socket)]
    pub public_ip: Option<String>,
}

fn default_rtp_port_start() -> u16 {
    10000
}

fn default_rtp_port_end() -> u16 {
    20000
}

impl Default for MediaSection {
    fn default() -> Self {
        Self {
            rtp_port_start: default_rtp_port_start(),
            rtp_port_end: default_rtp_port_end(),
            public_ip: None,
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
    #[serde(default = "default_sip_udp_bind")]
    pub udp_bind: String,

    /// This node's own SIP URI, e.g. `sip:webrtc-gw@example.com`: its From and
    /// Contact.
    #[setting(node, restart = "the session manager is made with it at startup", because = socket)]
    pub local_uri: Option<String>,

    /// The address this node puts in its Contact and SDP, behind NAT. Unset, it
    /// is detected.
    #[setting(
        node,
        restart = "the transports, the UAC and the session manager are made with it at startup", because = socket
    )]
    pub local_ip: Option<String>,

    /// The call manager calls go through (`host:port`). A bare destination
    /// (`1001`, `911`) is sent as `sip:<destination>@<outbound_proxy>`, and
    /// an emergency call always is; without it the gateway refuses
    /// emergency calls.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    pub outbound_proxy: Option<String>,
}

fn default_sip_udp_bind() -> String {
    "0.0.0.0:5060".to_string()
}

impl Default for SipSection {
    fn default() -> Self {
        Self {
            max_messages_per_source: fcp_sip::ingress::DEFAULT_MESSAGES_PER_SOURCE,
            trusted_sources: Vec::new(),
            udp_bind: default_sip_udp_bind(),
            local_uri: None,
            local_ip: None,
            outbound_proxy: None,
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebRtcSection {
    /// STUN servers (`stun:host:port`) the gateway's own ICE agent asks
    /// for a server-reflexive candidate — what a browser on the far side
    /// of a NAT reaches when the gateway has no public interface.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_stun_servers")]
    pub stun_servers: Vec<String>,

    /// TURN servers for relay candidates, the fallback when neither side
    /// can be reached directly.
    #[setting(section)]
    #[serde(default)]
    pub turn_servers: Vec<TurnServerSection>,

    /// ICE servers handed to browsers with the offer (`RTCPeerConnection`
    /// `iceServers`): STUN for their reflexive address, TURN with a
    /// credential for the ones no path reaches. Empty by default.
    #[setting(section)]
    #[serde(default)]
    pub browser_ice_servers: Vec<BrowserIceServerSection>,

    /// Milliseconds to wait for candidate gathering (the STUN round trip)
    /// before the offer is built, so server-reflexive candidates ride in the
    /// offer rather than being trickled: the browser never fetches the
    /// gateway's candidates after the offer. Default: 1500.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_gather_timeout_ms")]
    pub gather_timeout_ms: u64,

    /// Seconds a browser has to complete ICE and DTLS after the offer before
    /// the session is failed. Default: 30.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_ice_timeout_secs")]
    pub ice_timeout_secs: u64,

    /// Seconds a connected browser may send nothing (no RTP, no RTCP) before
    /// its session is ended as gone. Default: 30.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_inactivity_timeout_secs")]
    pub inactivity_timeout_secs: u64,
}

/// One ICE server for browsers.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrowserIceServerSection {
    /// `stun:host:port`, `turn:host:port?transport=udp`, `turns:…`.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    pub urls: Vec<String>,
    /// The TURN server's username for browsers.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default)]
    pub username: Option<String>,
    /// The TURN server's credential for browsers.
    #[setting(
        service,
        restart = "the session manager is made with it at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub credential: Option<String>,
}

/// One TURN server with its long-term credential.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TurnServerSection {
    /// `turn:host:port` (UDP).
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    pub uri: String,
    /// The username of the TURN server's long-term credential.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    pub username: String,
    /// The password of the TURN server's long-term credential.
    #[setting(
        service,
        restart = "the session manager is made with it at startup", because = not_yet_live,
        secret
    )]
    pub password: String,
}

fn default_stun_servers() -> Vec<String> {
    vec!["stun:stun.l.google.com:19302".to_string()]
}

fn default_gather_timeout_ms() -> u64 {
    1500
}

fn default_ice_timeout_secs() -> u64 {
    30
}

fn default_inactivity_timeout_secs() -> u64 {
    30
}

impl Default for WebRtcSection {
    fn default() -> Self {
        Self {
            stun_servers: default_stun_servers(),
            turn_servers: Vec::new(),
            browser_ice_servers: Vec::new(),
            gather_timeout_ms: default_gather_timeout_ms(),
            ice_timeout_secs: default_ice_timeout_secs(),
            inactivity_timeout_secs: default_inactivity_timeout_secs(),
        }
    }
}

/// How room joins reach the conference server.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConferenceSection {
    /// The conference server a room join INVITEs when cluster placement
    /// is off or finds no node: a host, `host:port`, or a `sip:` URI whose
    /// host part is used. Without it, and without a cluster, room joins
    /// fail with a clear error.
    #[setting(
        service,
        restart = "the conference placement is made with it at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub server_uri: Option<String>,

    /// Participants a conference node is assumed to take before placement
    /// prefers another. Set it to the call managers' `[b2bua]
    /// conference_node_capacity`, so both place alike. Default: 100.
    #[setting(
        service,
        restart = "the conference placement is made with it at startup", because = not_yet_live
    )]
    #[serde(default = "default_node_capacity")]
    pub node_capacity: usize,

    /// The tenant whose rooms this gateway joins, as the conference
    /// registry keys them. Lets placement send a join to the node already
    /// hosting the room; without it placement goes by load and region
    /// alone.
    #[setting(
        service,
        restart = "the conference placement and the session records are made with it at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub tenant_id: Option<String>,

    /// Offer SDES SRTP (`a=crypto`) on the SIP leg. A conference server
    /// with `enable_srtp` answers with its key; one without ignores the
    /// offer and the leg runs plain RTP.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_true")]
    pub srtp: bool,

    /// Seconds to wait for the conference server's final answer to a join's
    /// INVITE before giving up. Default: 30.
    #[setting(service, restart = "the session manager is made with it at startup", because = not_yet_live)]
    #[serde(default = "default_invite_timeout_secs")]
    pub invite_timeout_secs: u64,
}

fn default_node_capacity() -> usize {
    100
}

fn default_true() -> bool {
    true
}

fn default_invite_timeout_secs() -> u64 {
    30
}

impl Default for ConferenceSection {
    fn default() -> Self {
        Self {
            server_uri: None,
            node_capacity: default_node_capacity(),
            tenant_id: None,
            srtp: default_true(),
            invite_timeout_secs: default_invite_timeout_secs(),
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TlsSection {
    /// Serve the API over HTTPS on `[http] bind_address` instead of HTTP. Needs
    /// `cert` and `key`.
    #[setting(node, restart = "HTTPS or HTTP is chosen at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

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
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthSection {
    /// Let the gateway start with no `tokens`, which leaves forge-api's media
    /// routes open to anyone: for local development only. Without it, a gateway
    /// with no token is refused at startup; with tokens set, it changes
    /// nothing.
    #[setting(service, live)]
    #[serde(default)]
    pub disable_auth: bool,

    /// Operator bearer tokens, for forge-api's routes and the gateway's own.
    /// Unset, one random token nobody knows.
    #[setting(service, live, secret, default = "a random UUID")]
    #[serde(default = "default_auth_tokens")]
    pub tokens: Vec<String>,
}

fn default_auth_tokens() -> Vec<String> {
    vec![uuid::Uuid::new_v4().to_string()]
}

impl Default for AuthSection {
    fn default() -> Self {
        Self {
            disable_auth: false,
            tokens: default_auth_tokens(),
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
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageSection {
    /// The Redis cluster membership heartbeats into, the node's service beacon
    /// is written to and, with `[cdr] sink = "stream"`, session records are
    /// shipped to. Unset, none of them.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `storage.redis_url`, so placement and
    /// drain see this node and its peers. Off by default.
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
pub fn validate_config(config: &GatewayConfig) -> Result<()> {
    validate_node_file(config)?;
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
/// tokens the node commonly pins (`FCP_WEBRTC_GW_AUTH_TOKENS`) and the
/// store never sees. The node holds itself to the whole rule with its pins
/// at every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &GatewayConfig) -> Result<()> {
    if config.media.rtp_port_start >= config.media.rtp_port_end {
        anyhow::bail!(
            "media.rtp_port_start ({}) must be less than rtp_port_end ({})",
            config.media.rtp_port_start,
            config.media.rtp_port_end
        );
    }

    if config.tls.enabled && (config.tls.cert.is_none() || config.tls.key.is_none()) {
        anyhow::bail!("tls.enabled is true but tls.cert and/or tls.key are not configured");
    }

    if config.media.rtp_port_end - config.media.rtp_port_start < 400 {
        anyhow::bail!(
            "media.rtp_port_start..rtp_port_end must span at least 400 ports (the relay takes \
             the lower half, forge-api media sessions the upper half)"
        );
    }

    if config.conference.invite_timeout_secs == 0 {
        anyhow::bail!("conference.invite_timeout_secs must be greater than 0");
    }

    if config.webrtc.ice_timeout_secs == 0 {
        anyhow::bail!("webrtc.ice_timeout_secs must be greater than 0");
    }

    if config.webrtc.inactivity_timeout_secs == 0 {
        anyhow::bail!("webrtc.inactivity_timeout_secs must be greater than 0");
    }

    for turn in &config.webrtc.turn_servers {
        if turn.uri.is_empty() {
            anyhow::bail!("webrtc.turn_servers entries need a uri");
        }
    }

    // Validate SIP bind address
    config
        .sip
        .udp_bind
        .parse::<SocketAddr>()
        .context("Invalid sip.udp_bind address")?;

    Ok(())
}

/// Load configuration from file or use defaults.
pub fn load_config(config_path: Option<&Path>) -> Result<GatewayConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-webrtc-gateway.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            GatewayConfig::default()
        }
    };

    info!(
        node_id = %config.service.node_id,
        http_bind = %config.http.bind_address,
        sip_bind = %config.sip.udp_bind,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        "Configuration loaded"
    );

    Ok(config)
}

fn load_config_from_file(path: &Path) -> Result<GatewayConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: GatewayConfig = crate::parse_file("webrtc-gateway", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = GatewayConfig::default();
        assert_eq!(config.service.service_type, "webrtc-gateway");
        assert_eq!(config.http.bind_address.port(), 8080);
        assert_eq!(config.media.rtp_port_start, 10000);
        assert_eq!(config.media.rtp_port_end, 20000);
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert!(!config.auth.disable_auth);
        assert_eq!(config.auth.tokens.len(), 1);
        assert_eq!(config.webrtc.stun_servers.len(), 1);
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "webrtc-gateway"
node_id = "gw-test-01"

[http]
bind_address = "0.0.0.0:9090"

[media]
rtp_port_start = 15000
rtp_port_end = 25000

[sip]
udp_bind = "0.0.0.0:5080"
local_uri = "sip:gw@example.com"

[webrtc]
stun_servers = ["stun:stun1.example.com:3478", "stun:stun2.example.com:3478"]

[auth]
disable_auth = true

[logging]
level = "debug"
format = "compact"
"#;
        let config: GatewayConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "gw-test-01");
        assert_eq!(config.http.bind_address.port(), 9090);
        assert_eq!(config.media.rtp_port_start, 15000);
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5080");
        assert_eq!(config.sip.local_uri.as_deref(), Some("sip:gw@example.com"));
        assert_eq!(config.webrtc.stun_servers.len(), 2);
        assert!(config.auth.disable_auth);
    }

    #[test]
    fn test_validate_config_ok() {
        let mut config = GatewayConfig::default();
        config.auth.disable_auth = true;
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_validate_config_bad_port_range() {
        let mut config = GatewayConfig::default();
        config.auth.disable_auth = true;
        config.media.rtp_port_start = 20000;
        config.media.rtp_port_end = 10000;
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn test_validate_config_tls_incomplete() {
        let mut config = GatewayConfig::default();
        config.auth.disable_auth = true;
        config.tls.enabled = true;
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn test_validate_config_bad_sip_bind() {
        let mut config = GatewayConfig::default();
        config.auth.disable_auth = true;
        config.sip.udp_bind = "not-a-valid-address".to_string();
        assert!(validate_config(&config).is_err());
    }
}
