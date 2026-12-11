//! Configuration for fcp-presence-server.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// Top-level presence server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresenceServerConfig {
    /// What this node calls itself, the tenant a request naming none is in, and
    /// how it drains.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// SIP: the listeners SUBSCRIBE and PUBLISH arrive on, their limits, and
    /// digest authentication.
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// The database subscriptions and presence history are kept in, and the
    /// Redis for membership and the service beacon.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// Limits and timers of the presence service.
    #[setting(section)]
    #[serde(default)]
    pub presence: PresenceSection,

    /// What this node accepts, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §5). Every limit is optional;
    /// unset is unlimited, as it was before the section existed. A
    /// draining node grants subscriptions no longer than
    /// `drain_register_expiry_secs`, so its watchers come back somewhere
    /// that is serving.
    #[setting(section)]
    #[serde(default)]
    pub admission: fcp_sbc_core::AdmissionSection,

    /// The HTTP API: health, status, drain, webhooks and XCAP.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// Presence shared between presence servers by Redis Pub/Sub. Read only by
    /// a build with the `redis` feature; the shipped images are built without
    /// it, and there the section does nothing.
    #[setting(section)]
    #[serde(default)]
    pub redis: Option<RedisSection>,

    /// XCAP (RFC 4825): resource lists served under the HTTP API.
    #[setting(section)]
    #[serde(default)]
    pub xcap: Option<XcapSection>,

    /// The presence server's own webhooks, registered at its `/v1/webhooks`.
    /// Read only by a build with the `webhook` feature; the shipped images are
    /// built without it, and there the section does nothing. Tenants' webhooks
    /// are the admin's (`docs/WEBHOOKS.md`).
    #[setting(section)]
    #[serde(default)]
    pub webhooks: Option<WebhookSection>,

    /// Cluster membership through `storage.redis_url`.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C6).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership, `presence`:
    /// leave it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page, its layer in the store,
    /// and its Pub/Sub identity unless `redis.node_id` says another.
    #[setting(bootstrap, default = "presence-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a request is taken to be in when its domain names none: the
    /// nil tenant unless set.
    #[setting(
        platform,
        restart = "handed to the presence handler and the HTTP API at startup", because = not_yet_live
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// Seconds to wait for a clean shutdown.
    #[setting(
        unused = "the server stops when its drain ends (`drain_wait_secs`); nothing waits on this"
    )]
    #[serde(default = "default_shutdown_timeout_secs")]
    pub shutdown_timeout_secs: u64,

    /// Seconds a drain waits for this node's watchers to subscribe
    /// somewhere else before it ends the subscriptions it still holds
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A draining node grants
    /// short subscriptions, so they come back within the minute. Zero —
    /// the default — is what this binary always did: it stops where it
    /// stands, telling every watcher as it goes.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "presence".to_string()
}

fn default_node_id() -> String {
    format!("presence-{}", uuid::Uuid::new_v4())
}

fn default_tenant_id() -> fcp_core::TenantId {
    fcp_core::TenantId::nil()
}

fn default_shutdown_timeout_secs() -> u64 {
    10
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
            default_tenant_id: default_tenant_id(),
            shutdown_timeout_secs: default_shutdown_timeout_secs(),
            drain_wait_secs: 0,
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

    /// SIP over UDP: where it listens. Default: `127.0.0.1:5060`; a
    /// non-loopback bind needs `auth_enabled`.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub udp_bind: String,

    /// SIP over TCP: where it listens. Default: `127.0.0.1:5060`.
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

    /// The secure WebSocket listener's TLS certificate (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_cert_path: Option<String>,

    /// The secure WebSocket listener's TLS private key (PEM).
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_key_path: Option<String>,

    /// The address this node puts in its Contact and Via, and advertises in
    /// cluster membership. Unset with an unspecified bind (`0.0.0.0`), it is
    /// detected from the host's interfaces.
    #[setting(
        node,
        restart = "the transports, the UAC and the local URI are made with it at startup", because = socket
    )]
    pub local_ip: Option<String>,

    /// This node's own SIP URI, its From and Contact on the NOTIFYs it sends.
    /// Unset, `sip:presence@<local_ip>` with the UDP port unless it is 5060.
    #[setting(
        node,
        restart = "the UAC and the local URI are made with it at startup", because = socket
    )]
    pub local_uri: Option<String>,

    /// Challenge SUBSCRIBE and PUBLISH with SIP digest authentication. On by
    /// default; must be on for a non-loopback bind.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub auth_enabled: bool,

    /// The SIP realm digests are made in: the platform's, the same as the
    /// registrars' and call managers' `[registrar] realm` and the admin's
    /// `[sip] realm`. Each binary reads its own copy today; the admin's is
    /// the one the stored hashes are made in, so a realm that differs here
    /// fails digest authentication. Default: `fcp.local`.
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
}

fn default_sip_bind() -> String {
    "127.0.0.1:5060".to_string()
}

fn default_true() -> bool {
    true
}

fn default_realm() -> String {
    "fcp.local".to_string()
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
            ws_bind: None,
            wss_bind: None,
            tls_cert_path: None,
            tls_key_path: None,
            local_ip: None,
            local_uri: None,
            auth_enabled: default_true(),
            realm: default_realm(),
            digest_uri_check: true,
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

    /// Connections to PostgreSQL the node may hold. Default: 50.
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

/// Presence-specific settings (mapped to PresenceConfig).
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresenceSection {
    /// Subscriptions the node holds at most.
    #[setting(
        unused = "nothing limits subscriptions by it; the service's limit is `max_presentities`"
    )]
    #[serde(default = "default_max_subscriptions")]
    pub max_subscriptions: usize,

    /// Presentities the node tracks at once; past it a new one is refused.
    /// Default: 10000 (before C6, 0 when the whole `[presence]` table was
    /// left out, `docs/CONFIGURATION_IN_DATABASE.md` §1.4).
    #[setting(service, live)]
    #[serde(default = "default_max_presentities")]
    pub max_presentities: usize,

    /// Seconds a subscription lasts when the SUBSCRIBE names no expiry.
    /// Default: 3600.
    #[setting(service, live)]
    #[serde(default = "default_default_subscription_expiry")]
    pub default_subscription_expiry_secs: u32,

    /// Seconds between sweeps of expired watchers and publications.
    /// Default: 60.
    #[setting(service, live)]
    #[serde(default = "default_cleanup_interval")]
    pub cleanup_interval_secs: u64,
}

impl Default for PresenceSection {
    /// What a `[presence]` table written empty gives, so a node whose file
    /// and store set none of it runs with a sweep and room for presentities.
    fn default() -> Self {
        Self {
            max_subscriptions: default_max_subscriptions(),
            max_presentities: default_max_presentities(),
            default_subscription_expiry_secs: default_default_subscription_expiry(),
            cleanup_interval_secs: default_cleanup_interval(),
        }
    }
}

fn default_max_subscriptions() -> usize {
    10000
}

fn default_max_presentities() -> usize {
    10000
}

fn default_default_subscription_expiry() -> u32 {
    3600
}

fn default_cleanup_interval() -> u64 {
    60
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the HTTP API (health, status, drain, webhooks, XCAP) listens.
    /// Loopback by default (`127.0.0.1:8080`); a non-loopback bind needs
    /// `api_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Bearer token for every HTTP route but health. A public bind requires it.
    #[setting(service, live, secret)]
    pub api_token: Option<String>,
}

fn default_http_bind() -> SocketAddr {
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8080)
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_http_bind(),
            api_token: None,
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
pub struct RedisSection {
    /// The Redis presence is published to and heard from by the other presence
    /// servers.
    #[setting(bootstrap, secret, format = "url")]
    pub url: String,
    /// This node's identity on the Pub/Sub, so it ignores its own messages.
    /// Unset, `service.node_id`.
    #[setting(bootstrap)]
    pub node_id: Option<String>,
}

/// XCAP server configuration (RFC 4825).
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct XcapSection {
    /// Serve XCAP at `root_path`. On by default. Off, `root_path` is ignored
    /// and XCAP is still served at `/xcap-root`: the setting moves it, it does
    /// not turn it off.
    #[setting(service, restart = "the HTTP routes are made at startup", because = not_yet_live)]
    #[serde(default = "default_xcap_enabled")]
    pub enabled: bool,
    /// The path XCAP is served under, on the HTTP API and behind its
    /// `api_token`. Default: `/xcap-root`.
    #[setting(service, restart = "the HTTP routes are made at startup", because = not_yet_live)]
    #[serde(default = "default_xcap_root")]
    pub root_path: String,
}

fn default_xcap_enabled() -> bool {
    true
}

fn default_xcap_root() -> String {
    "/xcap-root".to_string()
}

impl Default for XcapSection {
    fn default() -> Self {
        Self {
            enabled: default_xcap_enabled(),
            root_path: default_xcap_root(),
        }
    }
}

/// Webhook delivery configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookSection {
    /// Deliver presence events to the webhooks registered at `/v1/webhooks`.
    /// Off by default.
    #[setting(
        service,
        restart = "the webhook dispatcher is started, or not, at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub enabled: bool,

    /// Times a failed delivery is tried again. Default: 3.
    #[setting(service, restart = "the webhook dispatcher is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_webhook_max_retries")]
    pub max_retries: u32,

    /// Milliseconds before a failed delivery's first retry, doubled each time.
    /// Default: 1000.
    #[setting(service, restart = "the webhook dispatcher is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_webhook_base_delay_ms")]
    pub base_delay_ms: u64,

    /// The longest wait between retries, in milliseconds. Default: 30000.
    #[setting(service, restart = "the webhook dispatcher is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_webhook_max_delay_ms")]
    pub max_delay_ms: u64,
}

fn default_webhook_max_retries() -> u32 {
    3
}

fn default_webhook_base_delay_ms() -> u64 {
    1000
}

fn default_webhook_max_delay_ms() -> u64 {
    30000
}

impl Default for WebhookSection {
    fn default() -> Self {
        Self {
            enabled: false,
            max_retries: default_webhook_max_retries(),
            base_delay_ms: default_webhook_base_delay_ms(),
            max_delay_ms: default_webhook_max_delay_ms(),
        }
    }
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `storage.redis_url`, so the admin and
    /// peers see this node. Off by default; the service beacon is written
    /// either way.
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
pub fn load_config(config_path: Option<&Path>) -> Result<PresenceServerConfig> {
    let config = if let Some(path) = config_path {
        let contents = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        crate::parse_file("presence", &contents)
            .with_context(|| format!("Failed to parse config file: {}", path.display()))?
    } else {
        let default_path = Path::new("fcp-presence-server.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            let contents = std::fs::read_to_string(default_path)
                .context("Failed to read default config file")?;
            crate::parse_file("presence", &contents)
                .context("Failed to parse default config file")?
        } else {
            info!("No configuration file found, using defaults");
            PresenceServerConfig::default()
        }
    };

    info!(
        node_id = %config.service.node_id,
        default_tenant_id = %config.service.default_tenant_id,
        udp_bind = %config.sip.udp_bind,
        tcp_bind = %config.sip.tcp_bind,
        database_url = %config.storage.database_url,
        http_bind = %config.http.bind_address,
        "Configuration loaded"
    );

    Ok(config)
}

/// Validate configuration for logical consistency.
pub fn validate_config(config: &PresenceServerConfig) -> Result<()> {
    validate_http_config(&config.http)?;
    validate_node_file(config)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C6): [`validate_config`] without "`http.api_token` on a public bind",
/// a token the node commonly pins (`FCP_PRESENCE_API_TOKEN`) and the
/// store never sees. The node holds itself to the whole rule with its pins
/// at every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &PresenceServerConfig) -> Result<()> {
    validate_sip_config(&config.sip)?;
    Ok(())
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
            "http.api_token must be set when binding the presence HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

fn validate_sip_config(sip: &SipSection) -> Result<()> {
    fcp_sip::auth_block::validate(sip.max_auth_failures_per_source, sip.auth_block_secs)
        .map_err(|e| anyhow::anyhow!("[sip] {e}"))?;
    // Shared bind address parsing and WSS TLS prerequisite check.
    fcp_sip::validate_sip_binds(
        &sip.udp_bind,
        &sip.tcp_bind,
        sip.ws_bind.as_deref(),
        sip.wss_bind.as_deref(),
        sip.tls_cert_path.as_deref(),
        sip.tls_key_path.as_deref(),
    )?;

    // Presence-specific: public binds require SIP digest auth.
    let udp_bind: SocketAddr = sip.udp_bind.parse().expect("already validated above");
    let tcp_bind: SocketAddr = sip.tcp_bind.parse().expect("already validated above");
    let ws_bind = sip
        .ws_bind
        .as_deref()
        .map(|b| b.parse::<SocketAddr>().expect("already validated above"));
    let wss_bind = sip
        .wss_bind
        .as_deref()
        .map(|b| b.parse::<SocketAddr>().expect("already validated above"));

    let public_bind = !udp_bind.ip().is_loopback()
        || !tcp_bind.ip().is_loopback()
        || ws_bind.as_ref().is_some_and(|a| !a.ip().is_loopback())
        || wss_bind.as_ref().is_some_and(|a| !a.ip().is_loopback());

    if public_bind && !sip.auth_enabled {
        anyhow::bail!(
            "sip.auth_enabled must be true when binding the presence SIP server to a non-loopback address (udp={}, tcp={}, ws={:?}, wss={:?})",
            udp_bind,
            tcp_bind,
            sip.ws_bind,
            sip.wss_bind
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = PresenceServerConfig::default();
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.sip.udp_bind, "127.0.0.1:5060");
        assert_eq!(config.sip.tcp_bind, "127.0.0.1:5060");
        assert!(config.sip.auth_enabled);
        assert_eq!(config.sip.realm, "fcp.local");
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address, "127.0.0.1:8080".parse().unwrap());
        assert!(config.http.api_token.is_none());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
node_id = "pres-01"
default_tenant_id = "00000000-0000-0000-0000-000000000456"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
local_ip = "192.168.1.100"
auth_enabled = true
realm = "presence.local"

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:9090"
api_token = "secret"

[presence]
max_subscriptions = 5000
max_presentities = 5000

[logging]
level = "debug"
format = "compact"
"#;
        let config: PresenceServerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "pres-01");
        assert_eq!(
            config.service.default_tenant_id,
            "00000000-0000-0000-0000-000000000456".parse().unwrap()
        );
        assert_eq!(config.sip.local_ip.as_deref(), Some("192.168.1.100"));
        assert!(config.sip.auth_enabled);
        assert_eq!(config.sip.realm, "presence.local");
        assert_eq!(config.presence.max_subscriptions, 5000);
        assert_eq!(config.http.bind_address.port(), 9090);
        assert_eq!(config.http.api_token.as_deref(), Some("secret"));
    }

    #[test]
    fn test_public_http_bind_requires_token() {
        let http = HttpSection {
            bind_address: "0.0.0.0:8080".parse().unwrap(),
            api_token: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8080".parse().unwrap(),
            api_token: Some("secret".to_string()),
        };
        assert!(validate_http_config(&http).is_ok());
    }

    #[test]
    fn test_public_sip_bind_requires_auth() {
        let sip = SipSection {
            udp_bind: "0.0.0.0:5060".to_string(),
            tcp_bind: "0.0.0.0:5060".to_string(),
            auth_enabled: false,
            ..Default::default()
        };
        assert!(validate_sip_config(&sip).is_err());

        let sip = SipSection {
            udp_bind: "0.0.0.0:5060".to_string(),
            tcp_bind: "0.0.0.0:5060".to_string(),
            auth_enabled: true,
            ..Default::default()
        };
        assert!(validate_sip_config(&sip).is_ok());
    }
}
