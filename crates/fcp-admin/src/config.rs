//! Configuration loading and management for fcp-admin.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// `[sip]`: the realm digest hashes are computed in (`docs/SINGLE-NODE-SETUP.md`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SipConfig {
    /// The realm the call managers' and registrars' `[registrar] realm`
    /// says. Unset, the call managers' realm from the operational
    /// configuration, else `fcp.local`.
    #[serde(default)]
    pub realm: Option<String>,
}

/// Admin API configuration
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdminConfig {
    /// Service configuration
    #[serde(default)]
    pub service: ServiceConfig,

    /// API configuration
    #[serde(default)]
    pub api: ApiConfig,

    /// Storage configuration
    #[serde(default)]
    pub storage: StorageConfig,

    /// `[sip]`: the realm the deployment's registrars challenge with, which
    /// the admin computes digest hashes in.
    #[serde(default)]
    pub sip: SipConfig,

    /// Logging configuration
    #[serde(default)]
    pub logging: LoggingConfig,

    /// Events configuration
    #[serde(default)]
    pub events: EventsConfig,

    /// Cluster monitoring configuration
    #[serde(default)]
    pub cluster: ClusterConfig,

    /// The record of every service (`docs/SERVICES.md`).
    #[serde(default)]
    pub services: ServicesConfig,

    /// Conference server used for live room controls
    #[serde(default)]
    pub conference: ConferenceConfig,

    /// The call manager a route preview is asked of
    #[serde(default)]
    pub call_manager: CallManagerConfig,

    /// Directory for voicemail greetings (used by greeting upload/download endpoints)
    #[serde(default)]
    pub voicemail_greetings_dir: Option<String>,

    /// Directory for voicemail recordings (used by message audio playback)
    #[serde(default)]
    pub voicemail_recordings_dir: Option<String>,

    /// Directory for user profile pictures
    #[serde(default)]
    pub profile_pictures_dir: Option<String>,

    /// Directory for audio prompt files (IVR, voicemail, system prompts)
    #[serde(default)]
    pub prompts_dir: Option<String>,

    /// Directory holding call recordings, mounted at the path the
    /// recording hosts write under. Recordings are deleted by their rows;
    /// the reaper removes the files from here.
    #[serde(default)]
    pub call_recordings_dir: Option<String>,

    /// Platform upkeep beside the tenants' retention
    /// (`docs/COMPLIANCE_FOLLOWUPS.md` §4).
    #[serde(default)]
    pub retention: RetentionConfig,

    /// Subject requests: where export bundles go and how long they stay
    /// (`docs/COMPLIANCE_FOLLOWUPS.md` §6).
    #[serde(default)]
    pub compliance: ComplianceConfig,

    /// Security policy configuration (account lockout, password expiration)
    #[serde(default)]
    pub security: SecurityConfig,

    /// TTS configuration for prompt audio synthesis
    #[serde(default)]
    pub tts: Option<TtsSection>,

    /// The backup service, for its snapshots and downloads
    /// (`docs/SCHEDULED_BACKUPS.md` B3a); unset, the page lists none.
    #[serde(default)]
    pub backup: Option<BackupServiceSection>,

    /// Emergency calling: how E911 addresses are validated
    /// (`docs/E911_BLOCK_2.md` §7).
    #[serde(default)]
    pub e911: E911Section,

    #[serde(default)]
    pub link: LinkConfig,

    /// Tenants' webhooks: where a test or a replay may be sent
    /// (docs/DEVELOPER_SURFACE.md §3, phase 5).
    #[serde(default)]
    pub webhooks: WebhooksConfig,
    /// Cloud PSTN providers (`docs/CLOUD_PSTN_PROVIDERS.md`): where their
    /// APIs answer (`[pstn.providers]`), FCP's edge as they reach it
    /// (`edge_uris`, `tls`) and their signalling ranges (`[pstn.ranges]`).
    #[serde(default)]
    pub pstn: fcp_core::PstnConfig,
}

/// `[webhooks]`: how the admin sends a tenant's test deliveries and
/// replays. The events server delivers events; set
/// `allow_private_targets` the same on both.
///
/// ```toml
/// [webhooks]
/// allow_private_targets = false  # true only in a lab: webhooks may then reach loopback and private addresses
/// request_timeout_secs = 10
/// ```
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebhooksConfig {
    #[serde(default)]
    pub allow_private_targets: bool,
    #[serde(default = "default_webhook_timeout")]
    pub request_timeout_secs: u64,
}

fn default_webhook_timeout() -> u64 {
    10
}

impl Default for WebhooksConfig {
    fn default() -> Self {
        Self {
            allow_private_targets: false,
            request_timeout_secs: default_webhook_timeout(),
        }
    }
}

/// `[link]`: what sites enroll to and heartbeat at
/// (`docs/HYBRID_CONTROL_PLANE.md` §3). Two listeners: `enroll_bind`
/// over TLS, where a link spends its one-time token, and `bind` under
/// mutual TLS from the link CA this process keeps in `ca_dir` and signs
/// every site's certificate with.
///
/// ```toml
/// [link]
/// enabled = true
/// enroll_bind = "0.0.0.0:8446"
/// bind = "0.0.0.0:8447"
/// cert = "/var/lib/fcp/certs/fcp-admin.crt"   # the listeners' own certificate
/// key = "/var/lib/fcp/certs/fcp-admin.key"
/// ca_dir = "/app/data/link-ca"                # link-ca.crt and link-ca.key, made here once
/// certificate_days = 365
/// heartbeat_interval_secs = 30
/// heartbeat_stale_secs = 90
/// ```
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LinkConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_link_enroll_bind")]
    pub enroll_bind: SocketAddr,
    #[serde(default = "default_link_bind")]
    pub bind: SocketAddr,
    /// The listeners' certificate and key (PEM). Required when enabled.
    #[serde(default)]
    pub cert: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// Where the link CA lives; made on first start when absent.
    #[serde(default = "default_link_ca_dir")]
    pub ca_dir: String,
    /// How long a site's certificate is good for.
    #[serde(default = "default_link_certificate_days")]
    pub certificate_days: u32,
    /// What links are told to heartbeat every.
    #[serde(default = "default_link_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
    /// After this long without a heartbeat a site's link is down.
    #[serde(default = "default_link_heartbeat_stale_secs")]
    pub heartbeat_stale_secs: u64,
    /// Where a site's calls reach the cloud: the cloud SBC's SIP-over-TLS
    /// address, `host:port`, as the site's call manager dials it
    /// (`docs/HYBRID_CONTROL_PLANE.md` §3.6). Set, every site enrolled
    /// here is given a link trunk to it; unset, sites sync configuration
    /// and carry no calls across.
    #[serde(default)]
    pub sip_host: Option<String>,
    /// The realm the cloud SBC challenges a site's registration with: its
    /// `external_domain`. The link trunk's credentials are made in it.
    #[serde(default = "default_link_sip_realm")]
    pub sip_realm: String,
}

fn default_link_enroll_bind() -> SocketAddr {
    "127.0.0.1:8446".parse().unwrap()
}
fn default_link_bind() -> SocketAddr {
    "127.0.0.1:8447".parse().unwrap()
}
fn default_link_ca_dir() -> String {
    "/var/lib/fcp/link-ca".to_string()
}
fn default_link_certificate_days() -> u32 {
    365
}
fn default_link_heartbeat_interval_secs() -> u64 {
    30
}
fn default_link_sip_realm() -> String {
    "fcp.local".to_string()
}

fn default_link_heartbeat_stale_secs() -> u64 {
    90
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            enroll_bind: default_link_enroll_bind(),
            bind: default_link_bind(),
            cert: None,
            key: None,
            ca_dir: default_link_ca_dir(),
            certificate_days: default_link_certificate_days(),
            heartbeat_interval_secs: default_link_heartbeat_interval_secs(),
            heartbeat_stale_secs: default_link_heartbeat_stale_secs(),
            sip_host: None,
            sip_realm: default_link_sip_realm(),
        }
    }
}

/// The `[e911]` section.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct E911Section {
    #[serde(default)]
    pub validator: ValidatorConfig,
}

/// `[e911.validator]`: which validator answers
/// `POST …/e911/validate`.
///
/// ```toml
/// [e911.validator]
/// provider = "http"
/// name = "acme-msag"              # what validated addresses are marked by
/// url = "https://validate.example.net/e911"
/// token = "enc:v1:…"              # sealed with POST /v1/system/encryption/seal
/// # token_file = "/run/secrets/e911-validator"
/// timeout_secs = 5
/// ```
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ValidatorConfig {
    /// `basic` (completeness and structure, no external call) or `http`.
    #[serde(default = "default_validator_provider")]
    pub provider: String,

    /// What a validated address is marked by; the provider's name by
    /// default, so several deployments' answers stay distinguishable.
    #[serde(default)]
    pub name: Option<String>,

    /// Where `http` posts the address.
    #[serde(default)]
    pub url: Option<String>,

    /// The bearer token for that URL. A value sealed with the deployment's
    /// encryption at rest (`enc:v1:…`, from
    /// `POST /api/v1/system/encryption/seal`) is opened at startup.
    #[serde(default)]
    pub token: Option<String>,

    /// A file holding that token instead (a mounted secret). Takes
    /// precedence over `token`; its contents may also be sealed.
    #[serde(default)]
    pub token_file: Option<String>,

    /// How long to wait for the provider; an administrator is waiting.
    #[serde(default = "default_validator_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_validator_provider() -> String {
    "basic".to_string()
}

fn default_validator_timeout_secs() -> u64 {
    5
}

impl Default for ValidatorConfig {
    fn default() -> Self {
        Self {
            provider: default_validator_provider(),
            name: None,
            url: None,
            token: None,
            token_file: None,
            timeout_secs: default_validator_timeout_secs(),
        }
    }
}

/// The `[compliance]` section.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceConfig {
    /// Where subject export bundles are written; the API serves them from
    /// here, so every admin replica mounts the same directory.
    #[serde(default = "default_exports_dir")]
    pub exports_dir: String,
    /// Days a finished export's bundle can be downloaded.
    #[serde(default = "default_export_ttl_days")]
    pub export_ttl_days: u32,
    /// How often the worker looks for requests.
    #[serde(default = "default_subject_poll_secs")]
    pub poll_secs: u64,
}

fn default_exports_dir() -> String {
    "/var/lib/fcp/exports".to_string()
}

fn default_export_ttl_days() -> u32 {
    fcp_core::subject_request::DEFAULT_EXPORT_TTL_DAYS
}

fn default_subject_poll_secs() -> u64 {
    30
}

impl Default for ComplianceConfig {
    fn default() -> Self {
        Self {
            exports_dir: default_exports_dir(),
            export_ttl_days: default_export_ttl_days(),
            poll_secs: default_subject_poll_secs(),
        }
    }
}

/// The `[retention]` section: what the platform tidies whatever the
/// tenants' policies say.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionConfig {
    /// Remove files in the recordings, voicemail and profile picture
    /// directories that no row names once they are this many days old.
    /// Unset leaves them.
    #[serde(default)]
    pub orphan_files_days: Option<u32>,
    /// Remove SIP traces of no tenant's call after this many days: 7
    /// unset, kept for good at 0. Left unbounded, a D8 server's table
    /// grew to 30 GB from a scanner's REGISTERs and filled the disk.
    #[serde(default = "default_system_trace_days")]
    pub system_trace_days: Option<u32>,
    /// Remove a tenant's own SIP and flow traces after this many days when
    /// its compliance policy sets no window of its own: 30 unset, kept for
    /// good at 0. Before v0.25.638 a tenant's traces were kept until it
    /// set one, so one busy tenant could fill the disk as the scanner did.
    #[serde(default = "default_tenant_trace_days")]
    pub tenant_trace_days: Option<u32>,
    /// Remove voicemail messages this many days after a user deleted them.
    #[serde(default = "default_deleted_voicemail_grace_days")]
    pub deleted_voicemail_grace_days: u32,
    /// More directories files may be removed from (a queue's recording
    /// directory mounted here, a voicemail server's).
    #[serde(default)]
    pub extra_file_roots: Vec<String>,
}

fn default_deleted_voicemail_grace_days() -> u32 {
    7
}

fn default_system_trace_days() -> Option<u32> {
    Some(7)
}

fn default_tenant_trace_days() -> Option<u32> {
    Some(30)
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            orphan_files_days: None,
            system_trace_days: default_system_trace_days(),
            tenant_trace_days: default_tenant_trace_days(),
            deleted_voicemail_grace_days: default_deleted_voicemail_grace_days(),
            extra_file_roots: Vec::new(),
        }
    }
}

/// TTS configuration for synthesizing prompt audio.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TtsSection {
    /// The shared TTS server (`fcp-tts-server`, e.g.
    /// `http://127.0.0.1:8093`): prompts are spoken and previewed there, in
    /// the voices calls hear. Wins over `engine`.
    #[serde(default)]
    pub remote_url: Option<String>,

    /// The TTS server's bearer token; `FCP_ADMIN_TTS_AUTH_TOKEN` wins.
    #[serde(default)]
    pub auth_token: Option<String>,

    /// A TTS engine run in this process (e.g., "kokoro"), when there is no
    /// `remote_url`.
    #[serde(default)]
    pub engine: Option<String>,

    /// Path to Python interpreter (e.g., ".venv/bin/python3")
    #[serde(default)]
    pub python_path: Option<String>,

    /// TTS cache directory
    #[serde(default = "default_tts_cache_dir")]
    pub cache_dir: String,

    /// Default voice
    #[serde(default)]
    pub voice: Option<String>,
}

fn default_tts_cache_dir() -> String {
    "/tmp/fcp/tts_cache".to_string()
}

/// Security policy configuration for login protection.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityConfig {
    /// Maximum failed login attempts before lockout (default: 5)
    #[serde(default = "default_max_failed_attempts")]
    pub max_failed_attempts: u32,

    /// Lockout duration in seconds (default: 1800 = 30 minutes)
    #[serde(default = "default_lockout_duration_secs")]
    pub lockout_duration_secs: u64,

    /// Password expiration in days (None/0 = disabled)
    #[serde(default)]
    pub password_expiration_days: Option<u32>,
}

fn default_max_failed_attempts() -> u32 {
    5
}

fn default_lockout_duration_secs() -> u64 {
    1800
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            max_failed_attempts: default_max_failed_attempts(),
            lockout_duration_secs: default_lockout_duration_secs(),
            password_expiration_days: None,
        }
    }
}

/// Service configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// Service type (always "admin")
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// Node identifier
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// Default tenant scope for tenant-scoped admin operations.
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,
}

fn default_service_type() -> String {
    "admin".to_string()
}

fn default_node_id() -> String {
    format!("admin-{}", uuid::Uuid::new_v4())
}

fn default_tenant_id() -> fcp_core::TenantId {
    fcp_core::TenantId::nil()
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
            default_tenant_id: default_tenant_id(),
        }
    }
}

/// API configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    /// Bind address (internal only, behind gateway)
    #[serde(default = "default_bind_address")]
    pub bind_address: SocketAddr,

    /// Enable authentication
    #[serde(default = "default_true")]
    pub auth_enabled: bool,

    /// Bearer authentication token
    #[serde(default)]
    pub auth_token: Option<String>,

    /// The old provisioning route's shared token: read by nothing since
    /// v0.25.323 (`docs/PROVISIONING.md` §9), accepted for one release so
    /// a configuration that still sets it starts, with a warning.
    #[serde(default)]
    pub provisioning_auth_token: Option<String>,

    /// Require HTTPS for the provisioning endpoint (checked via
    /// `X-Forwarded-Proto`).  Defaults to `true` because provisioning
    /// responses may contain SIP digest credentials.
    #[serde(default = "default_true")]
    pub provisioning_require_https: bool,

    /// Allow unauthenticated tenant self-service signup.
    #[serde(default)]
    pub allow_public_signup: bool,

    /// Deployment mode for permission evaluation
    #[serde(default)]
    pub deployment_mode: fcp_core::permissions::DeploymentMode,

    /// The cloud this admin is a site of (`docs/HYBRID_CONTROL_PLANE.md`
    /// §4): the address of the cloud's admin, shown when a write to an
    /// object the link keeps in sync — the tenant, users, devices, numbers,
    /// routes, trunks, flows and the rest — is refused here. Unset at the
    /// cloud and in a deployment that is nobody's site.
    #[serde(default)]
    pub managed_by: Option<String>,

    /// `[api.rate_limit]`: requests a minute per API token and per tenant
    /// (docs/DEVELOPER_SURFACE.md §3, phase 2), counted in the cluster's
    /// Redis when `[cluster] redis_url` is set, else in this process.
    #[serde(default)]
    pub rate_limit: fcp_core::ApiRateLimitConfig,

    /// `[api.session]`: sign-in sessions — the signing key, the keys a
    /// rotation replaced, and the session's and access token's lifetimes
    /// (`docs/IDENTITY_AND_DEVICES.md` phase 1).
    #[serde(default)]
    pub session: fcp_core::ApiSessionConfig,

    /// `[api.sso]`: sign-in through tenants' identity providers — the
    /// public address providers send browsers back to, and whether an
    /// issuer may be a private address (phase 3).
    #[serde(default)]
    pub sso: fcp_core::ApiSsoConfig,

    /// `[api.provisioning]`: what provisioned phones are told — the SIP
    /// server, port and transport, the time server, the public address
    /// (`docs/PROVISIONING.md` §5).
    #[serde(default)]
    pub provisioning: fcp_core::ApiProvisioningConfig,

    /// `[api.redirection]`: where vendors' redirection services answer
    /// (`docs/PROVISIONING.md` §10); the vendors' own by default.
    #[serde(default)]
    pub redirection: fcp_core::ApiRedirectionConfig,

    /// `[api.firmware]`: where uploaded firmware images are kept and how
    /// large one may be (`docs/PROVISIONING.md` §11); unset, none can be.
    #[serde(default)]
    pub firmware: fcp_core::ApiFirmwareConfig,

    /// `[api.captures]`: where captures uploaded by apps are kept
    /// (`docs/CALL_DIAGNOSTICS.md` §3); unset, no app may capture.
    #[serde(default)]
    pub captures: fcp_core::ApiCapturesConfig,
}

fn default_bind_address() -> SocketAddr {
    "127.0.0.1:8080".parse().unwrap()
}

fn default_true() -> bool {
    true
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            bind_address: default_bind_address(),
            auth_enabled: true,
            auth_token: Some(uuid::Uuid::new_v4().to_string()),
            provisioning_auth_token: None,
            provisioning_require_https: true,
            allow_public_signup: false,
            deployment_mode: fcp_core::permissions::DeploymentMode::default(),
            managed_by: None,
            rate_limit: fcp_core::ApiRateLimitConfig::default(),
            session: fcp_core::ApiSessionConfig::default(),
            sso: fcp_core::ApiSsoConfig::default(),
            provisioning: fcp_core::ApiProvisioningConfig::default(),
            redirection: fcp_core::ApiRedirectionConfig::default(),
            firmware: fcp_core::ApiFirmwareConfig::default(),
            captures: fcp_core::ApiCapturesConfig::default(),
        }
    }
}

/// Storage configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    /// PostgreSQL connection URL
    #[serde(default = "default_database_url")]
    pub database_url: String,

    /// Streaming read replica (hot standby) that configuration reads are
    /// served from while it is healthy; writes always go to `database_url`.
    /// See `docs/MULTI_REGION.md`.
    #[serde(default)]
    pub read_replica_url: Option<String>,

    /// Replication lag (seconds) beyond which reads return to the primary;
    /// also the read-after-write window. Default: 5.
    #[serde(default = "default_max_replica_lag_secs")]
    pub max_replica_lag_secs: u64,

    /// Maximum database connections
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,

    /// Minimum database connections
    #[serde(default = "default_min_connections")]
    pub min_connections: u32,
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

fn default_min_connections() -> u32 {
    5
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            database_url: default_database_url(),
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            max_connections: default_max_connections(),
            min_connections: default_min_connections(),
        }
    }
}

/// Logging configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingConfig {
    /// Log level
    #[serde(default = "default_log_level")]
    pub level: String,

    /// Log format (json, pretty, compact)
    #[serde(default = "default_log_format")]
    pub format: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_format() -> String {
    "json".to_string()
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

/// Events configuration
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EventsConfig {
    /// URL of fcp-events-server ingest endpoint (optional)
    /// Example: "http://fcp-events-server:8081/ingest"
    #[serde(default)]
    pub server_url: Option<String>,

    /// Optional bearer token for authenticating to fcp-events-server.
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// Cluster monitoring configuration.
///
/// When `redis_url` is set, the admin API connects to Redis to read
/// cluster heartbeat keys written by other FCP services. When absent,
/// cluster monitoring is disabled and the UI shows setup instructions.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterConfig {
    /// Redis connection URL (e.g. "redis://localhost:6379").
    /// When None, cluster monitoring is disabled.
    #[serde(default)]
    pub redis_url: Option<String>,

    /// Key prefix for Redis keys (default: "fcp:").
    #[serde(default = "default_key_prefix")]
    pub key_prefix: String,
}

fn default_key_prefix() -> String {
    "fcp:".to_string()
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            redis_url: None,
            key_prefix: default_key_prefix(),
        }
    }
}

/// `[services]`: how long a service that is down stays on the Services
/// page before it is forgotten.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServicesConfig {
    /// Days a service may be down before its record is dropped (default 7).
    #[serde(default = "default_forget_after_days")]
    pub forget_after_days: u64,
}

fn default_forget_after_days() -> u64 {
    7
}

impl Default for ServicesConfig {
    fn default() -> Self {
        Self {
            forget_after_days: default_forget_after_days(),
        }
    }
}

/// Conference server configuration.
///
/// The call manager the route preview asks what it would do with a call
/// (`docs/TENANT_TRUNKS.md` §12, phase 6d). Without `url`, a healthy,
/// non-draining call manager is found through `[cluster]`; with neither,
/// the preview answers 503.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CallManagerConfig {
    /// Base URL of a call manager's HTTP API
    /// Example: "http://fcp-call-manager:8080"
    #[serde(default)]
    pub url: Option<String>,

    /// Its `[http] api_token`, when it has one — the preview is behind it.
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// Live room controls (video layout, pin, spotlight, participant video,
/// dial-out) are proxied to one conference server's HTTP API. Any
/// conference node will do: it applies an operation when it hosts the
/// room and otherwise forwards to the hosting nodes itself. When
/// `server_url` is absent the live endpoints answer 503.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConferenceConfig {
    /// Base URL of a conference server's HTTP API
    /// Example: "http://fcp-conference-server:8090"
    #[serde(default)]
    pub server_url: Option<String>,

    /// Bearer token for that API, when it has `http.auth_enabled`.
    #[serde(default)]
    pub auth_token: Option<String>,

    /// The secret browser join tokens are signed with; every conference
    /// server must carry the same value as `conference.join_secret`.
    /// Without it the join-token endpoints answer 503.
    #[serde(default)]
    pub join_secret: Option<String>,

    /// The WebRTC gateway's public base URL (e.g. "https://meet.example.com").
    /// With it, a minted token comes with the link to the gateway's join
    /// page, and the admin UI's "Join in browser" opens it.
    #[serde(default)]
    pub gateway_url: Option<String>,
}

/// Load configuration from file or use defaults.
///
/// Configuration priority:
/// 1. File specified via --config or FCP_ADMIN_CONFIG
/// 2. ./fcp-admin.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<AdminConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-admin.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            AdminConfig::default()
        }
    };

    info!(
        bind_address = %config.api.bind_address,
        auth_enabled = config.api.auth_enabled,
        "Configuration loaded successfully; validation deferred until after overrides"
    );

    Ok(config)
}

pub fn validate_config(config: &AdminConfig) -> Result<()> {
    config
        .api
        .session
        .validate(config.api.auth_token.as_deref())
        .map_err(anyhow::Error::msg)?;
    config.api.sso.validate().map_err(anyhow::Error::msg)?;
    config
        .api
        .provisioning
        .validate()
        .map_err(anyhow::Error::msg)?;
    config
        .api
        .redirection
        .validate()
        .map_err(anyhow::Error::msg)?;
    config.api.firmware.validate().map_err(anyhow::Error::msg)?;
    config.api.captures.validate().map_err(anyhow::Error::msg)?;
    config
        .pstn
        .providers
        .validate()
        .map_err(anyhow::Error::msg)?;
    config.pstn.validate().map_err(anyhow::Error::msg)?;
    if let Some(cloud) = &config.api.managed_by {
        let cloud = cloud.trim();
        if !(cloud.starts_with("https://") || cloud.starts_with("http://")) {
            anyhow::bail!("api.managed_by must be the cloud admin's http(s):// address");
        }
    }
    if config.link.enabled {
        for (name, value) in [
            ("link.cert", &config.link.cert),
            ("link.key", &config.link.key),
        ] {
            if value.as_deref().map(str::trim).is_none_or(str::is_empty) {
                anyhow::bail!("{name} must be set when link.enabled = true");
            }
        }
        if config.link.heartbeat_stale_secs <= config.link.heartbeat_interval_secs {
            anyhow::bail!(
                "link.heartbeat_stale_secs must be greater than link.heartbeat_interval_secs"
            );
        }
        if config.link.certificate_days == 0 {
            anyhow::bail!("link.certificate_days must be greater than zero");
        }
    }
    match config.e911.validator.provider.as_str() {
        "basic" => {}
        "http" => {
            if config
                .e911
                .validator
                .url
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            {
                anyhow::bail!(
                    "e911.validator.url must be set when e911.validator.provider = \"http\""
                );
            }
            if config.e911.validator.timeout_secs == 0 {
                anyhow::bail!("e911.validator.timeout_secs must be greater than zero");
            }
        }
        other => {
            anyhow::bail!("e911.validator.provider must be \"basic\" or \"http\" (got {other:?})")
        }
    }

    let public_bind = !config.api.bind_address.ip().is_loopback();
    let has_token = config
        .api
        .auth_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|token| !token.is_empty());

    if config.api.auth_enabled && !has_token {
        anyhow::bail!("api.auth_token must be set when api.auth_enabled = true");
    }

    if config.api.allow_public_signup && !has_token {
        anyhow::bail!("api.auth_token must be set when api.allow_public_signup = true");
    }

    if public_bind && !config.api.auth_enabled {
        anyhow::bail!(
            "api.auth_enabled must be true when binding the admin API to a non-loopback address ({})",
            config.api.bind_address
        );
    }

    if public_bind && !has_token {
        anyhow::bail!(
            "api.auth_token must be set when binding the admin API to a non-loopback address ({})",
            config.api.bind_address
        );
    }

    Ok(())
}

/// Load configuration from a specific file.
fn load_config_from_file(path: &Path) -> Result<AdminConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: AdminConfig = fcp_core::config::parse_toml(&contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unattributed_sip_traces_are_kept_a_week_unless_said() {
        let config: AdminConfig = toml::from_str("").unwrap();
        assert_eq!(config.retention.system_trace_days, Some(7));
        assert_eq!(RetentionConfig::default().system_trace_days, Some(7));
        let config: AdminConfig = toml::from_str("[retention]\nsystem_trace_days = 0").unwrap();
        assert_eq!(config.retention.system_trace_days, Some(0), "0 keeps them");
        assert_eq!(RetentionConfig::default().tenant_trace_days, Some(30));
        let config: AdminConfig = toml::from_str("[retention]\ntenant_trace_days = 0").unwrap();
        assert_eq!(config.retention.tenant_trace_days, Some(0), "0 keeps them");
    }

    #[test]
    fn test_default_config() {
        let config = AdminConfig::default();
        assert_eq!(config.service.service_type, "admin");
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.api.bind_address.port(), 8080);
        assert!(config.api.bind_address.ip().is_loopback());
        assert!(config.api.auth_enabled);
        assert!(config
            .api
            .auth_token
            .as_deref()
            .is_some_and(|token| !token.is_empty()));
        assert!(config.api.provisioning_auth_token.is_none());
        assert!(!config.api.allow_public_signup);
        assert_eq!(config.storage.database_url, "postgresql://localhost/fcp");
        assert_eq!(config.logging.level, "info");
    }

    #[test]
    fn conference_section_is_optional_and_parses() {
        let config: AdminConfig = toml::from_str("").unwrap();
        assert!(config.conference.server_url.is_none());
        let config: AdminConfig = toml::from_str(
            "[conference]\nserver_url = \"http://conf-a:8090\"\nauth_token = \"s3cret\"\n",
        )
        .unwrap();
        assert_eq!(
            config.conference.server_url.as_deref(),
            Some("http://conf-a:8090")
        );
        assert_eq!(config.conference.auth_token.as_deref(), Some("s3cret"));
    }

    #[test]
    fn test_load_default_config() {
        // Should not fail when no config file exists
        let result = load_config(None);
        assert!(result.is_ok());
    }

    #[test]
    fn test_public_bind_requires_auth() {
        let mut config = AdminConfig::default();
        config.api.bind_address = "0.0.0.0:8080".parse().unwrap();
        config.api.auth_enabled = false;
        assert!(validate_config(&config).is_err());

        config.api.auth_enabled = true;
        config.api.auth_token = None;
        assert!(validate_config(&config).is_err());

        config.api.auth_token = Some("secret".to_string());
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_public_signup_requires_token() {
        let mut config = AdminConfig::default();
        config.api.allow_public_signup = true;
        config.api.auth_token = None;
        assert!(validate_config(&config).is_err());

        config.api.auth_token = Some("secret".to_string());
        assert!(validate_config(&config).is_ok());
    }
}

/// `[backup]`: where `fcp-backup`'s API is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupServiceSection {
    /// `http://fcp-backup:8096`.
    pub url: String,
    /// Its `[http] token`; `FCP_ADMIN_BACKUP_TOKEN` wins.
    #[serde(default)]
    pub token: Option<String>,
}
