//! Configuration loading and management for fcp-call-manager.

use anyhow::{Context, Result};
use fcp_sbc_core::AdmissionSection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tracing::{info, warn};

/// Call manager server configuration.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallManagerConfig {
    /// What this node calls itself, and how it leaves service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,

    /// Where this node takes SIP, and how it defends its SIP ports.
    #[setting(section)]
    #[serde(default)]
    pub sip: SipSection,

    /// The registrar this node runs: authentication, the realm, aliases.
    #[setting(section)]
    #[serde(default)]
    pub registrar: RegistrarSection,

    /// The database and Redis this node uses.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// The CDR pipeline's node side: where finished calls' records spool
    /// before they ship (`docs/CDR_PIPELINE.md`).
    #[setting(section)]
    #[serde(default)]
    pub cdr: fcp_cdr::NodeConfig,

    /// The node's HTTP API: health, status, calls, drain.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5): bootstrap.
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,

    /// Call handling.
    #[setting(section)]
    #[serde(default)]
    pub calls: CallsSection,

    /// What this node will carry, and what it refuses
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §4). Every limit is unset —
    /// unlimited — until a deployment writes one down.
    #[setting(section)]
    #[serde(default)]
    pub admission: AdmissionSection,

    /// Media: RTP ports and addresses, prompts, speech, recording and hold
    /// music.
    #[setting(section)]
    #[serde(default)]
    pub media: MediaSection,

    /// Speech recognition (`docs/DEVELOPER_SURFACE.md` phase 6): voicemail
    /// transcribed for mailboxes that ask. Unset, nothing is recognised.
    #[setting(section)]
    #[serde(default)]
    pub stt: Option<fcp_media::SttConfig>,

    /// The node's own routing policy file.
    #[setting(section)]
    #[serde(default)]
    pub routing: RoutingSection,

    /// Where the node's events go.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsSection,

    /// B2BUA behavior configuration (extension threshold, topology hiding, etc.)
    #[setting(section)]
    #[serde(default)]
    pub b2bua: fcp_b2bua_core::B2buaConfig,

    /// Platform trunks kept in the file. With trunks here and `[registrar]
    /// enabled = false`, the node runs as a session manager.
    #[setting(
        content = "the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a)"
    )]
    #[serde(default)]
    pub trunks: Vec<fcp_sbc_core::TrunkConfig>,

    /// PBX features (hunt groups, parking, pickup, intercom, CMC/FAC).
    #[setting(section)]
    #[serde(default)]
    pub pbx: fcp_pbx::PbxConfig,

    /// ACD/Queue configuration.
    #[setting(section)]
    #[serde(default)]
    pub queue: fcp_queue::QueueSystemConfig,

    /// Presence service configuration.
    #[setting(section)]
    #[serde(default)]
    pub presence: fcp_presence::PresenceConfig,

    /// Cluster membership, and the leases that count calls across nodes.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,

    /// What reaches this node's SIP port, and what a flood of it costs
    /// (`docs/EDGE_SECURITY.md` §2.4). The call manager is the edge of
    /// every single-binary deployment, so this is where it is defended.
    #[setting(section)]
    #[serde(default)]
    pub security: fcp_sip::edge::EdgeConfig,

    /// Emergency calling (`docs/E911.md`, `docs/E911_BLOCK_2.md`).
    #[setting(section)]
    #[serde(default)]
    pub e911: E911Section,

    /// How the node keeps the tenants' trunks current
    /// (`docs/TENANT_TRUNKS.md` §4).
    #[setting(section)]
    #[serde(default)]
    pub trunk_routing: TrunkRoutingSection,

    /// Header manipulation rules, by name. A trunk's `header_rules` names
    /// the ones applied to the calls it carries (`docs/TENANT_TRUNKS.md`
    /// §6); the rules themselves are the node's, as they are on the SBC.
    #[setting(section)]
    #[serde(default)]
    pub header_manipulation: fcp_sbc_core::hmr::HeaderManipulationConfig,

    /// STIR/SHAKEN (RFC 8224). The signing key and the certificate it
    /// names are the node's; which calls are signed, and at what
    /// attestation, is each trunk's `stir_shaken` to say
    /// (`docs/TENANT_TRUNKS.md` §6).
    #[setting(section)]
    #[serde(default)]
    pub stir_shaken: fcp_sbc_core::stir_shaken::StirShakenConfig,

    /// Push (`docs/PUSH.md`): the publisher's keys for waking a phone app
    /// that sleeps, and how long its binding lives. Unset, a REGISTER with
    /// a push address is answered 555 and the app registers without one.
    /// Read from the file only, never written out (the stored sections
    /// leave it alone): it holds the publisher's keys.
    #[setting(section)]
    #[serde(default, skip_serializing)]
    pub push: Option<fcp_core::push::PushConfig>,
}

/// What a node does about trunks it did not read from its own config.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrunkRoutingSection {
    /// Seconds between re-reads of the tenants' trunks when nothing has
    /// told the node they changed. `system.config_changed` from the API is
    /// the fast path; this is the backstop, for a node that missed it.
    #[setting(service, restart = "the trunk refresh task is started with it", because = not_yet_live)]
    #[serde(default = "default_trunk_refresh_secs")]
    pub refresh_secs: u64,
}

fn default_trunk_refresh_secs() -> u64 {
    fcp_sbc_core::trunk_refresh::REFRESH_INTERVAL.as_secs()
}

impl Default for TrunkRoutingSection {
    fn default() -> Self {
        Self {
            refresh_secs: default_trunk_refresh_secs(),
        }
    }
}

/// Emergency calling.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct E911Section {
    /// The edges — a WebRTC gateway, an SBC — whose `X-FCP-Caller-Tenant`
    /// and `X-FCP-Caller-User` headers name the tenant user a call is
    /// placed for, as addresses or CIDR ranges. From any other peer those
    /// headers are ignored. Empty trusts no one.
    #[setting(service, live)]
    #[serde(default)]
    pub trusted_edges: Vec<String>,

    /// Tell the next hop where each caller is (`X-FCP-Client-Address`).
    /// A node that stands in front of phones — an SBC — sets this; a call
    /// manager behind one does not.
    #[setting(service, live)]
    #[serde(default)]
    pub vouch_client_address: bool,
}

/// Service identification.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership,
    /// `call-manager`: the admin finds call managers by it, so leave it
    /// unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: in cluster membership, on the calls it carries and on
    /// the Services page. `cm-<uuid>`, fresh per run, when unset.
    #[setting(bootstrap, default = "cm-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant a request names none of is taken to be in: a phone whose
    /// registration or call carries no tenant, and the node's own queues,
    /// PBX features and HTTP routes. The nil tenant when unset.
    #[setting(platform, restart = "handed to every component at startup", because = not_yet_live)]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,

    /// How long a drain waits for the calls this node is carrying before
    /// it ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    /// Zero — the default — is the behaviour every node had before there
    /// was a drain: SIGTERM stops the node where it stands.
    #[setting(service, live)]
    #[serde(default)]
    pub drain_wait_secs: u64,
}

fn default_service_type() -> String {
    "call-manager".to_string()
}

fn default_node_id() -> String {
    format!("cm-{}", uuid::Uuid::new_v4())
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
    #[setting(service, restart = "the SIP transport takes its per-source limit once", because = not_yet_live)]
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

    /// SIP over UDP: where it listens. Its port is also the one the node
    /// puts in its own SIP address.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub udp_bind: String,

    /// SIP over TCP: where it listens.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sip_bind")]
    pub tcp_bind: String,

    /// SIP over TLS: where it listens once `tls_cert_path` and
    /// `tls_key_path` are set; without them there is no TLS listener.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default = "default_sips_bind")]
    pub sips_bind: String,

    /// The SIP listener's TLS certificate (PEM), for `sips_bind` and
    /// `wss_bind`.
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub tls_cert_path: Option<String>,

    /// The SIP listener's TLS private key (PEM), for `sips_bind` and
    /// `wss_bind`.
    #[setting(
        node,
        restart = "the listener's TLS identity is loaded at startup", because = not_yet_live,
        format = "path"
    )]
    pub tls_key_path: Option<String>,

    /// A CA certificate (PEM) trusted for the TLS connections this node
    /// opens — a trunk to a cloud SBC whose certificate is not from a
    /// public CA (`docs/HYBRID_CONTROL_PLANE.md` §3.6) — beside the
    /// system's roots.
    #[setting(
        node,
        restart = "the TLS client configuration is loaded into the transport at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tls_ca_path: Option<String>,

    /// SIP over WebSocket: where it listens; unset, it does not.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub ws_bind: Option<String>,

    /// SIP over secure WebSocket: where it listens; unset, it does not.
    /// Needs `tls_cert_path` and `tls_key_path`.
    #[setting(node, restart = "the socket is bound at startup", because = socket, format = "address")]
    #[serde(default)]
    pub wss_bind: Option<String>,

    /// The address this node puts in its SIP address, Contact and Via, and
    /// advertises to the cluster. Unset with `udp_bind` on every interface,
    /// it is detected from the host, and `[media] public_ip` takes it too
    /// when that is unset.
    #[setting(
        node,
        restart = "the transports, the UAC and the local URI are built at startup with it", because = socket
    )]
    pub local_ip: Option<String>,

    /// This node's own SIP address, in the requests it sends. Unset, it is
    /// made from `local_ip` (or the bind address) and `udp_bind`'s port.
    #[setting(
        node,
        restart = "the local URI is built into the handler and the UAC at startup", because = socket,
        format = "uri"
    )]
    pub local_uri: Option<String>,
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
            tls_ca_path: None,
            ws_bind: None,
            wss_bind: None,
            local_ip: None,
            local_uri: None,
        }
    }
}

/// Registrar behavior configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegistrarSection {
    /// Run the SIP registrar on this node. Off, it takes no REGISTERs and,
    /// with `[[trunks]]`, runs as a session manager.
    #[setting(node, restart = "the registrar is started or not at startup", because = not_yet_live)]
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Challenge REGISTERs with SIP digest authentication. Required when a
    /// SIP listener is on a non-loopback address.
    #[setting(service, live)]
    #[serde(default = "default_true")]
    pub auth_enabled: bool,

    /// Require a digest on INVITE as well as on REGISTER
    /// (`docs/EDGE_SECURITY.md` §2.1).
    ///
    /// On by default since v0.25.397 (off for v0.25.224–396, with a warning
    /// at startup; `docs/DEEP_TESTING.md` D2 found the promised flip never
    /// made). Off, a call is authorised by the address it came from, so
    /// anything that can source packets from a registered device's address
    /// — the same NAT, the same office LAN, a compromised handset beside it
    /// — places calls as that user, at that tenant's cost; a warning says so
    /// at startup. Without `auth_enabled` there are no credentials to
    /// check, and nothing is challenged either way.
    ///
    /// When it is on, a carrier arriving on an enabled trunk and a peer in
    /// `[e911] trusted_edges` are still admitted by source; everything
    /// else, loopback included, is challenged. An embedded component that
    /// INVITEs this node over loopback therefore needs a place in
    /// `trusted_edges` or credentials of its own.
    #[setting(service, live)]
    #[serde(default = "default_auth_invites")]
    pub auth_invites: bool,

    /// Whether a digest must be signed for the Request-URI it arrives on
    /// (RFC 3261 §22.4). On, one signed for another URI is answered `400`;
    /// off, it is logged and accepted — for a client or a proxy on the way
    /// that signs another form of the address (SIPp signs
    /// `sip:<host>:<port>` unless given `-auth_uri`).
    #[setting(service, live)]
    #[serde(default = "default_digest_uri_check")]
    pub digest_uri_check: bool,

    /// The SIP realm digests are made in; the platform's, set once
    /// (`docs/SINGLE-NODE-SETUP.md`).
    #[setting(platform, live)]
    #[serde(default = "default_realm")]
    pub realm: String,

    /// Registration expiry in seconds when a REGISTER names none; never
    /// read.
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_expires")]
    pub default_expires: u32,

    /// The shortest registration granted, in seconds; never read.
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_min_expires")]
    pub min_expires: u32,

    /// The longest registration granted, in seconds; never read.
    #[setting(unused = "the expiry is the device's, within siphon-rs's limits")]
    #[serde(default = "default_max_expires")]
    pub max_expires: u32,

    /// Domains that name the same place, e.g. `["fcp.local",
    /// "192.168.1.225", "pbx.example.com"]`: a lookup of
    /// `alice@192.168.1.225` also finds `alice@fcp.local` and
    /// `alice@pbx.example.com`. Empty, each domain stands alone.
    #[setting(platform, live)]
    #[serde(default)]
    pub domain_aliases: Vec<String>,

    /// Where the admin is, e.g. `https://pbx.example.com`: told to every
    /// phone a REGISTER succeeds for in `X-FCP-Provisioning-Url`, so the
    /// softphone finds its settings and branding (`docs/SOFTPHONE.md` §2.5).
    /// Unset, the header is not sent.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub provisioning_url: Option<String>,

    /// Seconds a registration lookup is kept before the store is read
    /// again (`docs/MULTI_REGION_FOLLOWUPS.md` §2.1, phase 2). Zero reads
    /// the store on every lookup, as this node did before the cache.
    ///
    /// A REGISTER or deregistration this node handles is seen by its next
    /// lookup whatever the TTL. One another node handles is seen when its
    /// registration event arrives — which needs `[events] use_redis`, and
    /// in another region the events server's bridge — and within the TTL
    /// at the latest when no event does: a standalone `fcp-registrar`
    /// publishes none, so behind one this is how long a phone that has
    /// just registered can go unfound here.
    #[setting(
        service,
        restart = "the registration cache is made at startup with its TTL", because = not_yet_live
    )]
    #[serde(default = "default_registration_cache_ttl")]
    pub cache_ttl_secs: u64,
}

fn default_registration_cache_ttl() -> u64 {
    30
}

fn default_realm() -> String {
    "fcp.local".to_string()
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
            enabled: true,
            auth_enabled: true,
            realm: default_realm(),
            default_expires: default_expires(),
            min_expires: default_min_expires(),
            max_expires: default_max_expires(),
            domain_aliases: Vec::new(),
            provisioning_url: None,
            auth_invites: default_auth_invites(),
            digest_uri_check: default_digest_uri_check(),
            cache_ttl_secs: default_registration_cache_ttl(),
        }
    }
}

fn default_auth_invites() -> bool {
    true
}

fn default_digest_uri_check() -> bool {
    true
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
    #[setting(service, restart = "the read replica is set up with it at startup", because = not_yet_live)]
    #[serde(default = "default_max_replica_lag_secs")]
    pub max_replica_lag_secs: u64,

    /// Connections to PostgreSQL the node may hold.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,

    /// Seconds a request waits for a database connection before it fails.
    /// A REGISTER or an INVITE that waits longer has been given up on by
    /// the phone. Default: 5.
    #[setting(node, restart = "the pool is made at startup", because = pool)]
    #[serde(default = "default_acquire_timeout_secs")]
    pub acquire_timeout_secs: u64,

    /// The cluster's Redis, e.g. `redis://redis:6379`: cluster membership
    /// and leases, the event bus under `[events] use_redis`, the service
    /// beacon, and registrations under `registration_backend = "redis"`.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,

    /// Where registrations are kept: `redis` keeps them in `redis_url`'s
    /// Redis and everything else in PostgreSQL. Unset, or `redis` without
    /// a `redis_url`, they are in PostgreSQL.
    #[setting(service, restart = "the registration store is chosen at startup", because = store)]
    #[serde(default)]
    pub registration_backend: Option<String>,
}

fn default_max_replica_lag_secs() -> u64 {
    5
}

fn default_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}

fn default_acquire_timeout_secs() -> u64 {
    5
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
            acquire_timeout_secs: default_acquire_timeout_secs(),
            redis_url: None,
            registration_backend: None,
        }
    }
}

/// HTTP health/API endpoint configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the node's HTTP API listens: health, status, calls, drain.
    /// Loopback by default; a non-loopback bind needs `api_token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: SocketAddr,

    /// Bearer token for the HTTP API's protected routes, also taken as
    /// `?token=` by the wallboard WebSocket. Required with a non-loopback
    /// `bind_address`.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub api_token: Option<String>,
}

fn default_http_bind() -> SocketAddr {
    "127.0.0.1:8084".parse().unwrap()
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

impl CallManagerConfig {
    /// The limits this node keeps (`docs/CAPACITY_AND_SURVIVABILITY.md`
    /// §10): `[admission]`, with the older `[calls] max_concurrent_calls`
    /// honoured when it is set and `[admission]` names no call limit. A
    /// node that sets neither is capped by neither.
    pub fn admission(&self) -> fcp_sbc_core::AdmissionConfig {
        let mut cfg = self.admission.resolve();
        if cfg.max_concurrent_calls == 0 {
            if let Some(legacy) = self.calls.max_concurrent_calls.filter(|l| *l != 0) {
                warn!(
                    max_concurrent_calls = legacy,
                    "[calls] max_concurrent_calls is now enforced; write it as                      [admission] max_concurrent_calls"
                );
                cfg.max_concurrent_calls = legacy;
            }
        }
        cfg
    }
}

/// Call handling configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallsSection {
    /// Maximum concurrent calls. Until v0.25.207 this was parsed and never
    /// enforced; a node that sets it now means it, and the limit is read as
    /// `[admission] max_concurrent_calls`. Unset is no limit.
    #[setting(service, live)]
    #[serde(default)]
    pub max_concurrent_calls: Option<u32>,

    /// Seconds a call was to ring before a 408; never read.
    #[setting(unused = "no call is timed by it")]
    #[serde(default = "default_call_timeout")]
    pub call_timeout_seconds: u32,

    /// Let the node build an audio SDP of its own for the answers it makes
    /// when the media engine has none to give. Off, it falls back to a bare
    /// SDP or none.
    #[setting(
        service,
        restart = "the media profile is set on the handler at startup", because = not_yet_live
    )]
    #[serde(default = "default_true")]
    pub enable_sdp: bool,

    /// Whether REFER was to be accepted; never read.
    #[setting(unused = "REFER is handled as `[b2bua.transfer]` says")]
    #[serde(default = "default_true")]
    pub enable_refer: bool,
}

fn default_call_timeout() -> u32 {
    60
}

fn default_true() -> bool {
    true
}

impl Default for CallsSection {
    fn default() -> Self {
        Self {
            max_concurrent_calls: None,
            call_timeout_seconds: default_call_timeout(),
            enable_sdp: true,
            enable_refer: true,
        }
    }
}

/// Media/RTP configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaSection {
    /// The first port of this node's RTP range.
    #[setting(node, restart = "the RTP port range is allocated at startup", because = not_yet_live)]
    #[serde(default = "default_rtp_port_start")]
    pub rtp_port_start: u16,

    /// The last port of this node's RTP range.
    #[setting(node, restart = "the RTP port range is allocated at startup", because = not_yet_live)]
    #[serde(default = "default_rtp_port_end")]
    pub rtp_port_end: u16,

    /// Codecs the node was to offer; never read.
    #[setting(unused = "the codecs offered are the media engine's, answered from each leg's SDP")]
    #[serde(default = "default_codecs")]
    pub codecs: Vec<String>,

    /// The address phones send media to, put in this node's SDP. Needed
    /// behind NAT or in Docker; unset, `[sip] local_ip` or the detected
    /// address.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = socket
    )]
    pub public_ip: Option<String>,

    /// A local text-to-speech engine, e.g. `kokoro`, run by `tts_python`,
    /// used when `tts_remote_url` is unset. With neither, the node has no
    /// speech.
    #[setting(
        service,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub tts_engine: Option<String>,

    /// The voice speech is made in when a prompt names none, e.g.
    /// `af_heart` for Kokoro.
    #[setting(
        service,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub tts_voice: Option<String>,

    /// Where the speech the node has made is kept, to be played again
    /// without being made again.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_tts_cache_dir")]
    pub tts_cache_dir: String,

    /// The Python interpreter that runs the local engine, e.g.
    /// `.venv/bin/python3`.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub tts_python: Option<String>,

    /// The shared `fcp-tts-server`. Set, speech is made there rather than
    /// by a local engine.
    #[setting(
        platform,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live,
        format = "url"
    )]
    #[serde(default)]
    pub tts_remote_url: Option<String>,

    /// Bearer token for `tts_remote_url`.
    #[setting(
        platform,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub tts_remote_token: Option<String>,

    /// Where prompts' audio is played from: each tenant's under a directory
    /// of its own, written by the admin into its `prompts_dir`, so the two
    /// are one directory. The built-in hold music is written here at
    /// startup.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_prompts_dir")]
    pub prompts_dir: String,

    /// Record every call this node anchors, through the tenant's consent
    /// step: the `platform` source (`docs/COMPLIANCE_FOLLOWUPS.md` §8.1).
    #[setting(
        service,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub enable_recording: bool,

    /// Holds answered by the node, with music played into the held leg —
    /// the holder's choice, the tenant's hold-music prompt, or the built-in
    /// default written to `prompts_dir` at startup. On, every call is
    /// anchored; off, holds are passed to the far phone
    /// (`docs/ENTERPRISE_CALLING.md` §3.3).
    #[setting(
        service,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = not_yet_live
    )]
    #[serde(default = "default_true")]
    pub hold_music: bool,

    /// Where call recordings are written: under it, each tenant's calls by
    /// day.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_recording_dir")]
    pub recording_dir: String,

    /// Where the voicemail server keeps its messages, when this node's
    /// `*98` plays and deletes them (`docs/DEEP_TESTING.md` D8): a message
    /// is read only from here or `recording_dir`.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub voicemail_recordings_dir: Option<String>,

    /// Where the mailboxes' greetings are, shared with the admin and the
    /// voicemail server: what a caller hears is played from here, and
    /// greetings recorded from `*98` and personalized greetings are
    /// written here (#343). Unset, `/var/fcp/voicemail/greetings`.
    #[setting(
        node,
        restart = "the media manager, its recorder, prompts and TTS are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub voicemail_greetings_dir: Option<String>,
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

fn default_tts_cache_dir() -> String {
    "/tmp/fcp/tts_cache".to_string()
}

fn default_recording_dir() -> String {
    "./recordings".to_string()
}

fn default_prompts_dir() -> String {
    "/tmp/fcp/audio/prompts".to_string()
}

impl Default for MediaSection {
    fn default() -> Self {
        Self {
            rtp_port_start: default_rtp_port_start(),
            rtp_port_end: default_rtp_port_end(),
            codecs: default_codecs(),
            public_ip: None,
            tts_engine: None,
            tts_voice: None,
            tts_cache_dir: default_tts_cache_dir(),
            tts_python: None,
            tts_remote_url: None,
            tts_remote_token: None,
            prompts_dir: default_prompts_dir(),
            enable_recording: false,
            hold_music: true,
            recording_dir: default_recording_dir(),
            voicemail_recordings_dir: None,
            voicemail_greetings_dir: None,
        }
    }
}

/// Routing configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoutingSection {
    /// The node's own routing policies, a YAML file. Unset, no policy
    /// rules are applied from a file.
    #[setting(
        node,
        restart = "the routing service is made at startup", because = not_yet_live,
        format = "path"
    )]
    pub rules_file: Option<String>,

    /// Read `rules_file` again when it changes on disk.
    #[setting(service, restart = "the routing service is made at startup", because = not_yet_live)]
    #[serde(default)]
    pub hot_reload: bool,
}

/// Events configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsSection {
    /// The events server's ingest endpoint, e.g.
    /// `http://fcp-events-server:8081/ingest`: the node posts its events
    /// there when `use_redis` is off.
    #[setting(platform, live, format = "url")]
    pub server_url: Option<String>,

    /// Bearer token for `server_url`.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,

    /// Publish events on the cluster's Redis (`fcp:events` and
    /// `fcp:event_stream`) for the events server and `fcp-jobs` to read.
    /// Needs `[storage] redis_url`.
    #[setting(service, restart = "the event bus is built at startup", because = store)]
    #[serde(default)]
    pub use_redis: bool,

    /// Not a setting. The call manager publishes to `fcp:events` and
    /// `fcp:event_stream`, and the events server and `fcp-jobs` read those
    /// names from their own `fcp:` prefix; this key was parsed and never
    /// read, so a value here is refused at startup
    /// (`docs/DEPLOYMENT_GAPS.md` §1.5).
    #[setting(unused = "refused at startup: the call manager publishes to `fcp:events`")]
    #[doc(hidden)]
    #[serde(default, rename = "redis_channel", skip_serializing)]
    pub unread_redis_channel: Option<String>,

    /// Not a setting; see `redis_channel`.
    #[setting(unused = "refused at startup: the call manager publishes to `fcp:event_stream`")]
    #[doc(hidden)]
    #[serde(default, rename = "redis_stream_key", skip_serializing)]
    pub unread_redis_stream_key: Option<String>,

    /// Platform webhooks: URLs the node posts its events to, each with a
    /// filter and an optional signing secret.
    #[setting(
        content = "platform webhooks, the `webhook_endpoints` table (§2.9, C9)",
        secret
    )]
    #[serde(default)]
    pub webhooks: Vec<WebhookConfig>,
}

/// Cluster membership, and the leases that count calls across nodes.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `[storage] redis_url`, so placement,
    /// drain, leases and the other nodes see this one. Off by default.
    #[setting(service, restart = "membership is joined at startup", because = not_yet_live)]
    #[serde(default)]
    pub enabled: bool,

    /// Deployment region this node advertises in cluster membership, e.g.
    /// `us-east`; falls back to the `FCP_REGION` environment variable.
    /// Placement prefers nodes in the caller's region. See
    /// `docs/MULTI_REGION.md`.
    #[setting(
        node,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default)]
    pub region: Option<String>,

    /// Count each tenant's concurrent calls across the cluster, by a
    /// lease per call in Redis, rather than on this node alone
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A tenant's
    /// `max_concurrent_calls` is a contract with the platform, so this is
    /// on wherever there is a cluster to count across; turning it off
    /// leaves the per-node count phase 1 shipped. Redis being unreachable
    /// falls back to that count by itself.
    #[setting(service, restart = "how calls are counted is chosen at startup", because = counting)]
    #[serde(default = "default_lease_tenant_calls")]
    pub lease_tenant_calls: bool,

    /// Count each trunk's channels across the cluster, rather than on
    /// this node alone (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A
    /// carrier sells channels to the platform; counted per node, a
    /// two-node cluster offers a trunk twice them. Redis being
    /// unreachable falls back to the per-node count by itself.
    #[setting(service, restart = "how calls are counted is chosen at startup", because = counting)]
    #[serde(default = "default_lease_tenant_calls")]
    pub lease_trunk_channels: bool,

    /// Seconds between the ticks that give back the leases of calls that
    /// have ended and push out the expiry of the ones still up.
    #[setting(service, live)]
    #[serde(default = "default_lease_settle_secs")]
    pub lease_settle_secs: u64,

    /// Seconds a call's leases stand without their node refreshing them:
    /// the tenant's and the trunk's places, a user's call (call waiting,
    /// `max_calls`) and a shared line's appearance. A node killed mid-call
    /// cannot give its leases back, so this is how long its calls go on
    /// counting — a user who takes one call at a time is busy for it
    /// (`docs/DEEP_TESTING.md` D5). Each is refreshed every quarter of it.
    /// Default: 60.
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_lease_ttl_secs")]
    pub lease_ttl_secs: u64,

    /// Seconds between this node's membership heartbeats. Default: 5.
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_heartbeat_interval")]
    pub heartbeat_interval_secs: u64,

    /// Seconds a heartbeat stays valid: a node silent for longer is taken
    /// to be gone. Default: 15; keep it a few heartbeats long.
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_heartbeat_ttl")]
    pub heartbeat_ttl_secs: u64,

    /// Seconds the cluster remembers which node holds a call, at most.
    /// Default: 7200 (two hours).
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_call_ttl")]
    pub call_ttl_secs: u64,

    /// Redis failures in a row after which the node stops asking Redis for
    /// `redis_circuit_breaker_cooldown_secs` (with `enabled`).
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_cb_threshold")]
    pub redis_circuit_breaker_threshold: u32,

    /// Seconds the node leaves Redis alone after too many failures before
    /// it tries once more.
    #[setting(
        service,
        restart = "cluster membership and the registries are started with it", because = not_yet_live
    )]
    #[serde(default = "default_cb_cooldown")]
    pub redis_circuit_breaker_cooldown_secs: u64,
}

impl ClusterSection {
    /// How long a call's lease stands unrefreshed, at least 4 s.
    pub fn lease_ttl(&self) -> Duration {
        Duration::from_secs(self.lease_ttl_secs.max(4))
    }

    /// How often a node refreshes the leases of the calls it carries: a
    /// quarter of their time, so three refreshes can miss before one
    /// lapses.
    pub fn lease_refresh(&self) -> Duration {
        self.lease_ttl() / 4
    }

    /// The tick that gives back ended calls' leases and refreshes the rest.
    pub fn lease_settle(&self) -> Duration {
        Duration::from_secs(self.lease_settle_secs.max(1)).min(self.lease_refresh())
    }
}

fn default_lease_tenant_calls() -> bool {
    true
}

fn default_lease_settle_secs() -> u64 {
    5
}

fn default_lease_ttl_secs() -> u64 {
    60
}

fn default_heartbeat_interval() -> u64 {
    5
}

fn default_heartbeat_ttl() -> u64 {
    15
}

fn default_call_ttl() -> u64 {
    7200
}

fn default_cb_threshold() -> u32 {
    5
}

fn default_cb_cooldown() -> u64 {
    30
}

impl Default for ClusterSection {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            lease_tenant_calls: default_lease_tenant_calls(),
            lease_trunk_channels: default_lease_tenant_calls(),
            lease_settle_secs: default_lease_settle_secs(),
            lease_ttl_secs: default_lease_ttl_secs(),
            heartbeat_interval_secs: default_heartbeat_interval(),
            heartbeat_ttl_secs: default_heartbeat_ttl(),
            call_ttl_secs: default_call_ttl(),
            redis_circuit_breaker_threshold: default_cb_threshold(),
            redis_circuit_breaker_cooldown_secs: default_cb_cooldown(),
        }
    }
}

/// Webhook endpoint configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// HTTP(S) URL to POST events to.
    pub url: String,

    /// Event type filter — only forward events of these types.
    /// Valid values: "call", "media", "queue", "recording", "system", etc.
    /// If empty/unset, all events are forwarded.
    #[serde(default)]
    pub event_types: Vec<String>,

    /// Optional secret: deliveries then carry `X-FCP-Signature:
    /// t=<unix>,v1=<hex HMAC-SHA256 of "<t>.<body>">`, as a tenant's
    /// webhooks do (docs/WEBHOOKS.md).
    pub secret: Option<String>,
}

/// The configuration file's path and text, as the binary reads it before
/// its settings arrive (`docs/CONFIGURATION_IN_DATABASE.md` §2.5): the file
/// named by `--config` or `FCP_CALL_MANAGER_CONFIG`, else
/// `./fcp-call-manager.toml` when there is one, else none.
pub fn read_file(
    config_path: Option<&Path>,
) -> Result<(Option<std::path::PathBuf>, Option<String>)> {
    let path = match config_path {
        Some(p) => Some(p.to_path_buf()),
        None => {
            let default_path = Path::new("fcp-call-manager.toml");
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

/// Load configuration from file or use defaults: the file alone, without
/// the store (tests, and what a file on its own makes).
///
/// Priority:
/// 1. File specified via --config or FCP_CALL_MANAGER_CONFIG
/// 2. ./fcp-call-manager.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<CallManagerConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-call-manager.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            CallManagerConfig::default()
        }
    };

    // Validated by the caller after its overrides (`validate_config`),
    // so a secret from the environment counts.
    info!(
        node_id = %config.service.node_id,
        default_tenant_id = %config.service.default_tenant_id,
        udp_bind = %config.sip.udp_bind,
        tcp_bind = %config.sip.tcp_bind,
        registrar_enabled = config.registrar.enabled,
        auth_enabled = config.registrar.auth_enabled,
        realm = %config.registrar.realm,
        http_bind = %config.http.bind_address,
        max_calls = config.admission().max_concurrent_calls,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        trunks = config.trunks.len(),
        "Configuration loaded"
    );

    Ok(config)
}

pub fn validate_config(config: &CallManagerConfig) -> Result<()> {
    validate_http_config(&config.http)?;
    validate_node_file(config)
}

/// A call manager's own file as it imports it at its first start (C5):
/// [`validate_config`] without the HTTP token rule. The token on a public
/// bind is a secret a node commonly pins (`FCP_CALL_MANAGER_API_TOKEN`),
/// which the store never sees, and the node holds itself to the rule with
/// its pins at every start and in `--check-config`. Held to it, the
/// compose stack's seed (a public `[http] bind_address`) was refused as a
/// whole. A change made at the admin is still held to the whole rule.
pub fn validate_node_file(config: &CallManagerConfig) -> Result<()> {
    validate_events_config(&config.events)?;
    validate_registrar_config(&config.sip, &config.registrar)?;
    fcp_sip::auth_block::validate(
        config.sip.max_auth_failures_per_source,
        config.sip.auth_block_secs,
    )
    .map_err(|e| anyhow::anyhow!("[sip] {e}"))?;
    // A typo in the address list is a startup error, not a node that
    // quietly refuses everyone (`docs/EDGE_SECURITY.md` §2.4).
    config
        .security
        .validate()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    fcp_pbx::config::validate_config(&config.pbx).map_err(anyhow::Error::msg)?;
    fcp_sip::emergency::TrustedEdges::parse(&config.e911.trusted_edges)
        .map_err(|e| anyhow::anyhow!("[e911] {e}"))?;
    if let Some(push) = &config.push {
        push.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    Ok(())
}

/// A key that was parsed and never read is refused rather than kept: an
/// operator who set it expected it to do something.
fn validate_events_config(events: &EventsSection) -> Result<()> {
    for (key, value) in [
        ("redis_channel", &events.unread_redis_channel),
        ("redis_stream_key", &events.unread_redis_stream_key),
    ] {
        if value.is_some() {
            anyhow::bail!(
                "events.{key} is not a setting and was never read: the call manager publishes to \
                 fcp:events and fcp:event_stream, which the events server's [event_bus] \
                 redis_key_prefix and fcp-jobs' key_prefix (both \"fcp:\") name; remove it"
            );
        }
    }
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
            "http.api_token must be set when binding the call-manager HTTP API to a non-loopback address ({})",
            http.bind_address
        );
    }

    Ok(())
}

fn validate_registrar_config(sip: &SipSection, registrar: &RegistrarSection) -> Result<()> {
    if !registrar.enabled {
        return Ok(());
    }

    let public_udp = bind_is_public(&sip.udp_bind)
        .with_context(|| format!("Invalid SIP UDP bind address '{}'", sip.udp_bind))?;
    let public_tcp = bind_is_public(&sip.tcp_bind)
        .with_context(|| format!("Invalid SIP TCP bind address '{}'", sip.tcp_bind))?;
    let public_ws = sip
        .ws_bind
        .as_deref()
        .map(bind_is_public)
        .transpose()
        .with_context(|| format!("Invalid SIP WS bind address '{:?}'", sip.ws_bind))?
        .unwrap_or(false);
    let public_wss = sip
        .wss_bind
        .as_deref()
        .map(bind_is_public)
        .transpose()
        .with_context(|| format!("Invalid SIP WSS bind address '{:?}'", sip.wss_bind))?
        .unwrap_or(false);

    if (public_udp || public_tcp || public_ws || public_wss) && !registrar.auth_enabled {
        anyhow::bail!(
            "registrar.auth_enabled must be true when the call-manager registrar binds to a non-loopback SIP address (udp={}, tcp={}, ws={:?}, wss={:?})",
            sip.udp_bind,
            sip.tcp_bind,
            sip.ws_bind,
            sip.wss_bind
        );
    }

    if sip.wss_bind.is_some() && (sip.tls_cert_path.is_none() || sip.tls_key_path.is_none()) {
        anyhow::bail!("sip.wss_bind requires sip.tls_cert_path and sip.tls_key_path");
    }

    // On by default; turned off, it is said at every start
    // (`docs/EDGE_SECURITY.md` §2.1).
    if registrar.auth_enabled && !registrar.auth_invites {
        warn!(
            "registrar.auth_invites is off: an INVITE is authorised by the address it came from \
             and never asked to prove who placed it, so anything that can source packets from a \
             registered device's address — the same NAT, the same LAN, a compromised handset \
             beside it — places calls as that user. Remove registrar.auth_invites = false \
             (docs/EDGE_SECURITY.md §2.1)"
        );
    }

    Ok(())
}

fn bind_is_public(bind: &str) -> Result<bool> {
    let addr: std::net::SocketAddr = bind.parse()?;
    Ok(!addr.ip().is_loopback())
}

fn load_config_from_file(path: &Path) -> Result<CallManagerConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: CallManagerConfig = crate::parse_file("call-manager", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unread_events_keys_are_refused() {
        let config: CallManagerConfig = toml::from_str(
            r#"
[events]
redis_stream_key = "custom:stream"
"#,
        )
        .unwrap();
        let err = validate_events_config(&config.events)
            .unwrap_err()
            .to_string();
        assert!(err.contains("events.redis_stream_key"), "{err}");
        assert!(err.contains("fcp:event_stream"), "{err}");
        assert!(validate_events_config(&EventsSection::default()).is_ok());
        // Not carried into the database config store either.
        let json = serde_json::to_value(&config.events).unwrap();
        assert!(json.get("redis_stream_key").is_none());
    }

    #[test]
    fn test_default_config() {
        let config = CallManagerConfig::default();
        assert_eq!(config.service.service_type, "call-manager");
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.sip.udp_bind, "0.0.0.0:5060");
        assert_eq!(config.sip.tcp_bind, "0.0.0.0:5060");
        assert!(config.registrar.enabled);
        assert!(config.registrar.auth_enabled);
        assert_eq!(config.registrar.realm, "fcp.local");
        assert_eq!(config.registrar.default_expires, 3600);
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.http.bind_address, "127.0.0.1:8084".parse().unwrap());
        assert!(config.http.api_token.is_none());
        assert_eq!(config.calls.max_concurrent_calls, None);
        assert_eq!(config.admission().max_concurrent_calls, 0);
        assert_eq!(config.calls.call_timeout_seconds, 60);
        assert!(config.calls.enable_sdp);
        assert!(config.calls.enable_refer);
        assert_eq!(config.media.rtp_port_start, 10000);
        assert_eq!(config.media.rtp_port_end, 20000);
        // New sections
        assert!(config.routing.rules_file.is_none());
        assert!(!config.routing.hot_reload);
        assert!(config.events.server_url.is_none());
        assert!(config.events.webhooks.is_empty());
        assert!(config.trunks.is_empty());
        // PBX defaults (enabled by default)
        assert!(config.pbx.enabled);
        assert!(config.pbx.hunt_groups.is_empty());
        // Queue defaults
        assert!(!config.queue.enabled);
        assert!(config.queue.queues.is_empty());
    }

    #[test]
    fn test_public_http_bind_requires_token() {
        let http = HttpSection {
            bind_address: "0.0.0.0:8084".parse().unwrap(),
            api_token: None,
        };
        assert!(validate_http_config(&http).is_err());

        let http = HttpSection {
            bind_address: "0.0.0.0:8084".parse().unwrap(),
            api_token: Some("secret".to_string()),
        };
        assert!(validate_http_config(&http).is_ok());
    }

    #[test]
    fn test_public_registrar_bind_requires_auth() {
        let sip = SipSection {
            udp_bind: "0.0.0.0:5060".to_string(),
            tcp_bind: "0.0.0.0:5060".to_string(),
            local_ip: None,
            sips_bind: default_sips_bind(),
            tls_cert_path: None,
            tls_key_path: None,
            tls_ca_path: None,
            ws_bind: None,
            wss_bind: None,
            local_uri: None,
            ..SipSection::default()
        };
        let registrar = RegistrarSection {
            enabled: true,
            auth_enabled: false,
            realm: default_realm(),
            default_expires: default_expires(),
            min_expires: default_min_expires(),
            max_expires: default_max_expires(),
            domain_aliases: Vec::new(),
            provisioning_url: None,
            auth_invites: false,
            digest_uri_check: true,
            cache_ttl_secs: default_registration_cache_ttl(),
        };
        assert!(validate_registrar_config(&sip, &registrar).is_err());

        let registrar = RegistrarSection {
            auth_enabled: true,
            ..registrar
        };
        assert!(validate_registrar_config(&sip, &registrar).is_ok());
    }

    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[service]
service_type = "call-manager"
node_id = "cm-test-01"
default_tenant_id = "00000000-0000-0000-0000-000000000123"

[sip]
udp_bind = "0.0.0.0:5060"
tcp_bind = "0.0.0.0:5060"
local_ip = "192.168.1.100"

[registrar]
auth_enabled = true
realm = "test.local"
default_expires = 1800

[storage]
database_url = "postgresql://localhost/fcp"

[http]
bind_address = "0.0.0.0:9090"

[calls]
max_concurrent_calls = 500
call_timeout_seconds = 30
enable_sdp = true
enable_refer = false

[media]
rtp_port_start = 20000
rtp_port_end = 30000
codecs = ["PCMU", "PCMA", "G722"]

[logging]
level = "debug"
format = "pretty"

[routing]
rules_file = "/app/routing.yaml"
hot_reload = true

[events]
server_url = "http://fcp-events-server:8081/ingest"

[[events.webhooks]]
url = "https://hooks.example.com/queue-events"
event_types = ["queue"]
secret = "whsec_test123"

[[events.webhooks]]
url = "https://hooks.example.com/all-events"
"#;
        let config: CallManagerConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.service.node_id, "cm-test-01");
        assert_eq!(
            config.service.default_tenant_id,
            "00000000-0000-0000-0000-000000000123".parse().unwrap()
        );
        assert!(config.registrar.auth_enabled);
        assert_eq!(config.registrar.realm, "test.local");
        assert_eq!(config.registrar.default_expires, 1800);
        assert_eq!(config.http.bind_address.port(), 9090);
        assert_eq!(config.calls.max_concurrent_calls, Some(500));
        // An explicit [calls] limit is what the node now keeps.
        assert_eq!(config.admission().max_concurrent_calls, 500);
        assert!(!config.calls.enable_refer);
        assert_eq!(config.media.rtp_port_start, 20000);
        assert_eq!(config.media.codecs.len(), 3);
        assert_eq!(config.sip.local_ip.as_deref(), Some("192.168.1.100"));
        // New sections
        assert_eq!(
            config.routing.rules_file.as_deref(),
            Some("/app/routing.yaml")
        );
        assert!(config.routing.hot_reload);
        assert_eq!(
            config.events.server_url.as_deref(),
            Some("http://fcp-events-server:8081/ingest")
        );
        // Webhook config
        assert_eq!(config.events.webhooks.len(), 2);
        assert_eq!(
            config.events.webhooks[0].url,
            "https://hooks.example.com/queue-events"
        );
        assert_eq!(config.events.webhooks[0].event_types, vec!["queue"]);
        assert_eq!(
            config.events.webhooks[0].secret.as_deref(),
            Some("whsec_test123")
        );
        assert_eq!(
            config.events.webhooks[1].url,
            "https://hooks.example.com/all-events"
        );
        assert!(config.events.webhooks[1].event_types.is_empty());
        assert!(config.events.webhooks[1].secret.is_none());
    }
}
