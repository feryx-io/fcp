//! Configuration loading and management for fcp-admin.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

/// `[sip]`: the realm digest hashes are computed in (`docs/SINGLE-NODE-SETUP.md`).
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SipConfig {
    /// The SIP realm digest hashes are made in: what the registrars' and call
    /// managers' `[registrar] realm` and the presence server's `[sip] realm`
    /// say. Each binary reads its own copy today, and this one is the realm the
    /// stored hashes are made in, again on a change; they must agree. Unset,
    /// the call managers' realm from the store, else `fcp.local`. At a site
    /// (`api.managed_by`) the users carry the cloud's hashes, which are left
    /// alone.
    #[setting(platform, live)]
    #[serde(default)]
    pub realm: Option<String>,
}

/// Admin API configuration
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminConfig {
    /// What this node calls itself, and the tenant an operation naming none is
    /// in.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceConfig,

    /// The admin API and UI: its listener, who may use it, sign-in,
    /// provisioning, firmware and captures.
    #[setting(section)]
    #[serde(default)]
    pub api: ApiConfig,

    /// The platform's PostgreSQL.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageConfig,

    /// The SIP realm digest hashes are made in (`docs/SINGLE-NODE-SETUP.md`).
    #[setting(section)]
    #[serde(default)]
    pub sip: SipConfig,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingConfig,

    /// The events server: where this admin's events, sites' events and people's
    /// presence are posted.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsConfig,

    /// The cluster's Redis: membership read for the Cluster page, the service
    /// beacon, the Services and Logs pages, rate limits and sign-in security.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterConfig,

    /// The record of every service (`docs/SERVICES.md`).
    #[setting(section)]
    #[serde(default)]
    pub services: ServicesConfig,

    /// Live room controls and browser join tokens, through a conference server.
    /// Without `server_url` the live endpoints answer 503.
    #[setting(section)]
    #[serde(default)]
    pub conference: ConferenceConfig,

    /// The call manager route previews, call supervision and call control are
    /// asked of (`docs/TENANT_TRUNKS.md` §12). Without `url`, a healthy call
    /// manager is found through `[cluster]`; with neither, they answer 503.
    #[setting(section)]
    #[serde(default)]
    pub call_manager: CallManagerConfig,

    /// Where voicemail greetings are uploaded to and served from: the directory
    /// the voicemail server and call managers read (`docs/VOICEMAIL.md`).
    /// Unset, `/tmp/fcp/voicemail/greetings`. Also swept for orphan files under
    /// `[retention]`.
    #[setting(
        node,
        restart = "the directory is handed to the API, the retention sweep and the disk measure at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub voicemail_greetings_dir: Option<String>,

    /// Where voicemail messages' audio is read from for playback. Unset,
    /// `/tmp/fcp/voicemail/recordings`.
    #[setting(
        node,
        restart = "the directory is handed to the API, the retention sweep and the disk measure at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub voicemail_recordings_dir: Option<String>,

    /// Where users' profile pictures are kept. Unset,
    /// `/tmp/fcp/profile-pictures`.
    #[setting(
        node,
        restart = "the directory is handed to the API, the retention sweep and the disk measure at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub profile_pictures_dir: Option<String>,

    /// Where audio prompts (IVR, voicemail, system prompts) are kept. Unset,
    /// `/tmp/fcp/audio/prompts`.
    #[setting(
        node,
        restart = "the directory is handed to the API, the retention sweep and the disk measure at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub prompts_dir: Option<String>,

    /// Where call recordings are, mounted at the path the recording hosts write
    /// under. Recordings are deleted by their rows; the reaper removes the
    /// files from here. Unset, the reaper removes no recording files here.
    #[setting(
        node,
        restart = "the directory is handed to the API, the retention sweep and the disk measure at startup", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub call_recordings_dir: Option<String>,

    /// Platform upkeep beside the tenants' retention
    /// (`docs/COMPLIANCE_FOLLOWUPS.md` §4).
    #[setting(section)]
    #[serde(default)]
    pub retention: RetentionConfig,

    /// Subject requests: where export bundles go and how long they stay
    /// (`docs/COMPLIANCE_FOLLOWUPS.md` §6).
    #[setting(section)]
    #[serde(default)]
    pub compliance: ComplianceConfig,

    /// Web sign-in lockout and password expiry; the lockout stored under System
    /// › Sign-in security wins over this one (`docs/SIGN_IN_SECURITY.md`).
    #[setting(section)]
    #[serde(default)]
    pub security: SecurityConfig,

    /// Speech for prompts: how prompt audio is synthesized and previewed, and
    /// recognition for tenants' previews. Unset, prompts cannot be spoken here.
    #[setting(section)]
    #[serde(default)]
    pub tts: Option<TtsSection>,

    /// The backup service, for its snapshots, downloads and restores
    /// (`docs/SCHEDULED_BACKUPS.md`); unset, the page lists none.
    #[setting(section)]
    #[serde(default)]
    pub backup: Option<BackupServiceSection>,

    /// Emergency calling: how E911 addresses are validated
    /// (`docs/E911_BLOCK_2.md` §7).
    #[setting(section)]
    #[serde(default)]
    pub e911: E911Section,

    /// What sites enroll to and heartbeat at (`docs/HYBRID_CONTROL_PLANE.md`
    /// §3): two listeners, `enroll_bind` over TLS where a link spends its
    /// one-time token, and `bind` under mutual TLS from the link CA this
    /// process keeps in `ca_dir` and signs every site's certificate with.
    #[setting(section)]
    #[serde(default)]
    pub link: LinkConfig,

    /// Tenants' webhooks: where a test or a replay may be sent
    /// (`docs/WEBHOOKS.md`). The events server delivers events.
    #[setting(section)]
    #[serde(default)]
    pub webhooks: WebhooksConfig,
    /// Cloud PSTN providers (`docs/CLOUD_PSTN_PROVIDERS.md`): where their APIs
    /// answer, FCP's edge as they reach it, and their signalling ranges.
    #[setting(section)]
    #[serde(default)]
    pub pstn: fcp_core::PstnConfig,

    /// How nodes fetch their settings from this admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5): bootstrap.
    #[setting(section)]
    #[serde(default)]
    pub settings: AdminSettingsSection,

    /// What the admin judges every service's process and certificates
    /// against (`docs/SNMP.md` §2.4).
    #[setting(section)]
    #[serde(default)]
    pub alarms: AlarmsConfig,

    /// The read-only SNMP agent (`docs/SNMP.md` §2.7): the admin's answers
    /// for the whole cluster and its active alarms.
    #[setting(section)]
    #[serde(default)]
    pub snmp_agent: crate::snmp_agent::SnmpAgentSection,
}

/// `[alarms]`: the thresholds the admin judges beacons against, raising
/// `system.process_resource_high` and `system.certificate_expiring`
/// (`docs/SNMP.md` §2.4).
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlarmsConfig {
    /// Every process's thresholds: CPU, memory and open files in percent of
    /// what it may use, threads, Tokio's queue, the hysteresis in percent of
    /// a threshold and how long it must be over, in seconds. 0 is off. By
    /// default CPU 90, memory 90, open files 80, threads off, the queue
    /// 1,000, a hysteresis of 10 and 120 seconds.
    #[setting(platform, live)]
    #[serde(default)]
    pub process: fcp_core::service_health::ProcessThresholds,
    /// A service kind's own thresholds in place of `process`'s, by kind
    /// (`call_manager`, `conference`, …).
    #[setting(platform, live)]
    #[serde(default)]
    pub process_by_kind:
        std::collections::BTreeMap<String, fcp_core::service_health::ProcessThresholds>,
    /// When a certificate is said: a warning within `warning_days` of its
    /// end, major within `major_days`, critical once it has ended.
    #[setting(platform, live)]
    #[serde(default)]
    pub certificates: fcp_core::service_health::CertificateThresholds,
    /// Numbers beacons report, judged by key (`key`, `kind`, `above`,
    /// `for_secs`, `hysteresis_percent`). By default: jobs queued over
    /// 10,000 and failed over 100, the CDR stream over 50,000 and any dead
    /// letter, a CDR spool's oldest record waiting over 300 seconds, the
    /// events server's stream (and SNMP's) over 5,000 behind, a replica over
    /// 30 seconds behind or unreachable. Every service also reports
    /// `log_errors_per_min`, which has no rule unless one is added.
    #[setting(platform, live)]
    #[serde(default = "fcp_core::service_health::LoadThreshold::defaults")]
    pub load: Vec<fcp_core::service_health::LoadThreshold>,
    /// The platform's registrations falling: by `drop_percent` of the most
    /// within `window_secs`, from at least `min_registrations`.
    #[setting(platform, live)]
    #[serde(default)]
    pub registrations: fcp_core::service_health::RegistrationThresholds,
    /// A trunk's calls failing: over `failure_percent` of those that started
    /// within `window_secs`, of at least `min_calls`.
    #[setting(platform, live)]
    #[serde(default)]
    pub trunks: fcp_core::service_health::TrunkThresholds,
    /// The cluster's Redis using over this share of its `maxmemory`, in
    /// percent; 0 is off. A Redis without `maxmemory` is not judged.
    #[setting(platform, live)]
    #[serde(default = "default_redis_memory_percent")]
    pub redis_memory_percent: u64,
}

fn default_redis_memory_percent() -> u64 {
    85
}

impl Default for AlarmsConfig {
    fn default() -> Self {
        Self {
            process: Default::default(),
            process_by_kind: Default::default(),
            certificates: Default::default(),
            load: fcp_core::service_health::LoadThreshold::defaults(),
            registrations: Default::default(),
            trunks: Default::default(),
            redis_memory_percent: default_redis_memory_percent(),
        }
    }
}

impl AlarmsConfig {
    /// The thresholds a kind is judged against.
    pub fn process_for(&self, kind: &str) -> fcp_core::service_health::ProcessThresholds {
        self.process_by_kind
            .get(kind)
            .copied()
            .unwrap_or(self.process)
    }
}

/// `[settings]`: what a node shows to fetch its settings and import its
/// file (`GET /internal/v1/settings`, `POST /internal/v1/settings/import`).
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminSettingsSection {
    /// The token every node's `[settings] token` must be to fetch its
    /// settings, secrets included. Unset, this admin delivers none (the
    /// internal routes answer 404). `FCP_ADMIN_SETTINGS_NODE_TOKEN` wins
    /// over the file.
    #[setting(bootstrap, secret)]
    #[serde(default)]
    pub node_token: Option<String>,

    /// Where this admin keeps the settings it last applied, to start on
    /// when what the store holds for it is refused (mode 600; it holds its
    /// secrets). Unset, `<node id>.settings.json` beside its configuration
    /// file, else in the working directory.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub cache_file: Option<String>,

    /// A file of the admin's settings imported with its own file at its
    /// first start, as a node's (`docs/CONFIGURATION_IN_DATABASE.md` C8b):
    /// the settings a deployment ships, so the admin's file holds only its
    /// bootstrap. `${NAME}` in it is the environment's value at that first
    /// start, imported as a value. A relative path is beside the admin's
    /// file.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub import_file: Option<String>,
}

impl AdminSettingsSection {
    /// The section as a node's, for the settings client: the admin reads
    /// its own store and needs no address of an admin.
    pub fn as_node_section(&self) -> crate::delivery::NodeSettingsSection {
        crate::delivery::NodeSettingsSection {
            admin_url: None,
            token: None,
            cache_file: self.cache_file.clone(),
            import_file: self.import_file.clone(),
        }
    }
}

/// The admin's file alone, at its first start: its token may be a pin (an
/// `FCP_ADMIN_*` variable) that the store never sees, and the link's
/// certificate and key are each node's own (set at the node, not the
/// kind), so the rules needing them are left to the admin, which checks
/// them with its pins at every start.
pub fn validate_node_file(config: &AdminConfig) -> Result<()> {
    let mut config = config.clone();
    if config.link.enabled {
        for value in [&mut config.link.cert, &mut config.link.key] {
            if value.as_deref().is_none_or(|v| v.trim().is_empty()) {
                *value = Some("set-at-the-node".into());
            }
        }
    }
    if config
        .api
        .auth_token
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        config.api.auth_token = Some(format!("pinned-{}", uuid::Uuid::new_v4().simple()));
    }
    validate_config(&config)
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhooksConfig {
    /// Let a tenant's webhook URL be a loopback, private or link-local address,
    /// for its tests and replays here: for a lab, never a deployment tenants
    /// use. Off by default. The events server's `[webhook]
    /// allow_private_targets` decides the same for deliveries; set both alike.
    #[setting(platform, live)]
    #[serde(default)]
    pub allow_private_targets: bool,
    /// Seconds a test delivery or replay may take. Default: 10.
    #[setting(platform, live)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkConfig {
    /// Let sites enroll here and keep their links. Off by default. On, `cert`
    /// and `key` must be set.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,
    /// Where links enroll, over TLS. Default: `127.0.0.1:8446`.
    #[setting(node, live = "connections", format = "address")]
    #[serde(default = "default_link_enroll_bind")]
    pub enroll_bind: SocketAddr,
    /// Where enrolled links heartbeat, sync and ship records, under mutual TLS.
    /// Default: `127.0.0.1:8447`.
    #[setting(node, live = "connections", format = "address")]
    #[serde(default = "default_link_bind")]
    pub bind: SocketAddr,
    /// The link listeners' certificate (PEM). Required when `enabled`.
    #[setting(node, live = "connections", format = "path")]
    #[serde(default)]
    pub cert: Option<String>,
    /// The link listeners' private key (PEM). Required when `enabled`.
    #[setting(node, live = "connections", format = "path")]
    #[serde(default)]
    pub key: Option<String>,
    /// Where the link CA lives (`link-ca.crt`, `link-ca.key`), made on first
    /// start when absent. Every admin serving links must hold the same CA.
    /// Default: `/var/lib/fcp/link-ca`.
    #[setting(
        node,
        restart = "the link CA is loaded, or made, from it: the sites' certificates are signed by it", because = directory, format = "path"
    )]
    #[serde(default = "default_link_ca_dir")]
    pub ca_dir: String,
    /// Days a site's certificate is good for. Default: 365; at least 1.
    #[setting(platform, live)]
    #[serde(default = "default_link_certificate_days")]
    pub certificate_days: u32,
    /// Seconds links are told to heartbeat every. Default: 30.
    #[setting(platform, live)]
    #[serde(default = "default_link_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
    /// Seconds without a heartbeat after which a site's link is down. Default:
    /// 90; more than `heartbeat_interval_secs`.
    #[setting(platform, live)]
    #[serde(default = "default_link_heartbeat_stale_secs")]
    pub heartbeat_stale_secs: u64,
    /// Where a site's calls reach the cloud: the cloud SBC's SIP-over-TLS
    /// address, `host:port`, as the site's call manager dials it
    /// (`docs/HYBRID_CONTROL_PLANE.md` §3.6). Set, every site enrolled here is
    /// given a link trunk to it; unset, sites sync configuration and carry no
    /// calls across.
    #[setting(platform, live)]
    #[serde(default)]
    pub sip_host: Option<String>,
    /// The realm the cloud SBC challenges a site's registration with: its
    /// `external_domain`. The link trunk's credentials are made in it. Default:
    /// `fcp.local`.
    #[setting(platform, live)]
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
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct E911Section {
    /// Which validator answers `POST …/e911/validate`.
    #[setting(section)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidatorConfig {
    /// `basic` (completeness and structure, no external call; the default) or
    /// `http`.
    #[setting(platform, live)]
    #[serde(default = "default_validator_provider")]
    pub provider: String,

    /// What a validated address is marked by; the provider's name by default,
    /// so several deployments' answers stay distinguishable.
    #[setting(platform, live)]
    #[serde(default)]
    pub name: Option<String>,

    /// Where `http` posts the address. Required with `provider = "http"`.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub url: Option<String>,

    /// The bearer token for that URL. A value sealed with the deployment's
    /// encryption at rest (`enc:v1:…`, from `POST
    /// /api/v1/system/encryption/seal`) is opened at startup.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub token: Option<String>,

    /// A file holding that token instead (a mounted secret). Wins over `token`;
    /// its contents may also be sealed.
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub token_file: Option<String>,

    /// Seconds to wait for the provider; an administrator is waiting. Default:
    /// 5; at least 1.
    #[setting(platform, live)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComplianceConfig {
    /// Where subject export bundles are written; the API serves them from here,
    /// so every admin replica mounts the same directory. Default:
    /// `/var/lib/fcp/exports`.
    #[setting(
        node,
        restart = "the subject-request runner is started with it", because = directory,
        format = "path"
    )]
    #[serde(default = "default_exports_dir")]
    pub exports_dir: String,
    /// Days a finished export's bundle can be downloaded.
    #[setting(platform, live)]
    #[serde(default = "default_export_ttl_days")]
    pub export_ttl_days: u32,
    /// Seconds between looks for subject requests to run. Default: 30; at least
    /// 5.
    #[setting(service, live)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetentionConfig {
    /// Remove files in the recordings, voicemail, greetings and profile picture
    /// directories (and `extra_file_roots`) that no row names once they are
    /// this many days old. Unset leaves them.
    #[setting(platform, live)]
    #[serde(default)]
    pub orphan_files_days: Option<u32>,
    /// Remove SIP traces of no tenant's call after this many days: 7
    /// unset, kept for good at 0. Left unbounded, a D8 server's table
    /// grew to 30 GB from a scanner's REGISTERs and filled the disk.
    #[setting(platform, live)]
    #[serde(default = "default_system_trace_days")]
    pub system_trace_days: Option<u32>,
    /// Remove a tenant's own SIP and flow traces after this many days when
    /// its compliance policy sets no window of its own: 30 unset, kept for
    /// good at 0. Before v0.25.638 a tenant's traces were kept until it
    /// set one, so one busy tenant could fill the disk as the scanner did.
    #[setting(platform, live)]
    #[serde(default = "default_tenant_trace_days")]
    pub tenant_trace_days: Option<u32>,
    /// Days after a user deleted a voicemail message before it is removed.
    /// Default: 7.
    #[setting(platform, live)]
    #[serde(default = "default_deleted_voicemail_grace_days")]
    pub deleted_voicemail_grace_days: u32,
    /// More directories orphan files may be removed from (a queue's recording
    /// directory mounted here, a voicemail server's).
    #[setting(node, live)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TtsSection {
    /// The shared TTS server (`fcp-tts-server`, e.g. `http://127.0.0.1:8093`):
    /// prompts are spoken and previewed there, in the voices calls hear, and
    /// tenants' recognition previews heard. Wins over `engine`.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub remote_url: Option<String>,

    /// The TTS server's bearer token; `FCP_ADMIN_TTS_AUTH_TOKEN` wins.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,

    /// A TTS engine run in this process (e.g. `kokoro`), when there is no
    /// `remote_url`.
    #[setting(service, live)]
    #[serde(default)]
    pub engine: Option<String>,

    /// The Python interpreter `engine` runs under (e.g. `.venv/bin/python3`);
    /// unset, the engine's default.
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub python_path: Option<String>,

    /// Where synthesized prompt audio is cached. Default: `/tmp/fcp/tts_cache`.
    #[setting(
        node,
        restart = "the speech services are made at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_tts_cache_dir")]
    pub cache_dir: String,

    /// The voice prompts are spoken in when none is asked for; unset, the
    /// engine's default.
    #[setting(service, live)]
    #[serde(default)]
    pub voice: Option<String>,
}

fn default_tts_cache_dir() -> String {
    "/tmp/fcp/tts_cache".to_string()
}

/// Security policy configuration for login protection.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecurityConfig {
    /// Failed web sign-ins before an account is locked, when System › Sign-in
    /// security has stored none. Default: 5.
    #[setting(platform, live)]
    #[serde(default = "default_max_failed_attempts")]
    pub max_failed_attempts: u32,

    /// Seconds an account stays locked, when System › Sign-in security has
    /// stored none. Default: 1800.
    #[setting(platform, live)]
    #[serde(default = "default_lockout_duration_secs")]
    pub lockout_duration_secs: u64,

    /// Days a password lasts before it must be changed; unset or 0, for ever.
    #[setting(platform, live)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// This node's id: its row on the Services page, its layer in the store,
    /// and the actor its sweeps are recorded as.
    #[setting(bootstrap, default = "admin-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,

    /// The tenant an operation naming none is taken to be in, and whose trunks
    /// the health probe watches: the nil tenant unless set.
    #[setting(
        platform,
        restart = "where an operation naming no tenant is filed: what is already under it stays there", because = store
    )]
    #[serde(default = "default_tenant_id")]
    pub default_tenant_id: fcp_core::TenantId,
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
            node_id: default_node_id(),
            default_tenant_id: default_tenant_id(),
        }
    }
}

/// API configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    /// Where the API and UI listen. Loopback by default (`127.0.0.1:8080`); a
    /// non-loopback bind needs `auth_enabled` and `auth_token`.
    #[setting(node, restart = "the socket is bound at startup", because = lifeline, format = "address")]
    #[serde(default = "default_bind_address")]
    pub bind_address: SocketAddr,

    /// Require a token or a signed-in session on the API. On by default; must
    /// be on for a non-loopback bind, and needs `auth_token`.
    #[setting(
        service,
        restart = "a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use", because = lifeline
    )]
    #[serde(default = "default_true")]
    pub auth_enabled: bool,

    /// The static platform-administrator token. Required while `auth_enabled`;
    /// with no `[api]` table at all, a random one is made at each start.
    /// Sessions are signed with a key derived from it while `[api.session]
    /// signing_key` is unset. `FCP_ADMIN_AUTH_TOKEN` wins.
    #[setting(
        platform,
        restart = "a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use", because = lifeline,
        secret
    )]
    #[serde(default)]
    pub auth_token: Option<String>,

    /// Serve provisioning only over HTTPS (as `X-Forwarded-Proto` says): its
    /// responses may carry SIP credentials. On by default;
    /// `FCP_ADMIN_PROVISIONING_NO_HTTPS` turns it off.
    #[setting(platform, live)]
    #[serde(default = "default_true")]
    pub provisioning_require_https: bool,

    /// Let anyone sign a new tenant up at `/api/v1/auth/signup`. Off by
    /// default; needs `auth_token`.
    #[setting(platform, live)]
    #[serde(default)]
    pub allow_public_signup: bool,

    /// Which permissions exist: `carrier` (routing and trunking for an ITSP),
    /// `service_provider` (many tenants, with the carrier's features) or
    /// `enterprise` (one organization's PBX, the default).
    #[setting(platform, live)]
    #[serde(default)]
    pub deployment_mode: fcp_core::permissions::DeploymentMode,

    /// The cloud this admin is a site of (`docs/HYBRID_CONTROL_PLANE.md` §4):
    /// the address of the cloud's admin, shown when a write to an object the
    /// link keeps in sync — the tenant, users, devices, numbers, routes,
    /// trunks, flows and the rest — is refused here. Unset at the cloud and in
    /// a deployment that is nobody's site.
    #[setting(
        platform,
        restart = "a deployment becomes, or stops being, a site at a restart: what its admin refuses and the realm it keeps are set up then", because = store, format = "url"
    )]
    #[serde(default)]
    pub managed_by: Option<String>,

    /// Requests a minute per API token and per tenant
    /// (`docs/DEVELOPER_SURFACE.md` §3, phase 2), counted in the cluster's
    /// Redis when `[cluster] redis_url` is set, else in this process.
    #[setting(section)]
    #[serde(default)]
    pub rate_limit: fcp_core::ApiRateLimitConfig,

    /// Sign-in sessions: the signing key, the keys a rotation replaced, and the
    /// session's and access token's lifetimes (`docs/IDENTITY_AND_DEVICES.md`
    /// phase 1).
    #[setting(section)]
    #[serde(default)]
    pub session: fcp_core::ApiSessionConfig,

    /// Sign-in through tenants' identity providers: the public address
    /// providers send browsers back to, and whether an issuer may be a private
    /// address (`docs/SSO.md`).
    #[setting(section)]
    #[serde(default)]
    pub sso: fcp_core::ApiSsoConfig,

    /// What provisioned phones are told: the SIP server, port and transport,
    /// the time server, the public address (`docs/PROVISIONING.md` §5).
    #[setting(section)]
    #[serde(default)]
    pub provisioning: fcp_core::ApiProvisioningConfig,

    /// Where vendors' redirection services answer (`docs/PROVISIONING.md` §10);
    /// the vendors' own by default.
    #[setting(section)]
    #[serde(default)]
    pub redirection: fcp_core::ApiRedirectionConfig,

    /// Where uploaded firmware images are kept and how large one may be
    /// (`docs/PROVISIONING.md` §11); unset, none can be uploaded.
    #[setting(section)]
    #[serde(default)]
    pub firmware: fcp_core::ApiFirmwareConfig,

    /// Where captures uploaded by apps are kept (`docs/CALL_DIAGNOSTICS.md`
    /// §3); unset, no app may capture.
    #[setting(section)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    /// The platform's PostgreSQL; `FCP_ADMIN_DATABASE_URL` wins.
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
    #[setting(service, live)]
    #[serde(default = "default_max_replica_lag_secs")]
    pub max_replica_lag_secs: u64,

    /// Connections to PostgreSQL the admin may hold. Read from its file or
    /// environment: the pool is made before the admin can read its own
    /// settings (`docs/SETTINGS_AUDIT.md` §2.6). Default: 50.
    #[setting(bootstrap)]
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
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

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            database_url: default_database_url(),
            read_replica_url: None,
            max_replica_lag_secs: default_max_replica_lag_secs(),
            max_connections: default_max_connections(),
        }
    }
}

/// Logging configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingConfig {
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

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

/// Events configuration
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsConfig {
    /// The events server's ingest endpoint
    /// (`http://fcp-events-server:8081/ingest`): this admin's events, people's
    /// presence, the Services page's up and down, and sites' events and records
    /// are posted there, and the Events pages read from it. Unset, they stay in
    /// this process, and sites' events are not forwarded.
    /// `FCP_ADMIN_EVENTS_SERVER_URL` wins: an admin on another network than
    /// the services pins its own (the compose stack's bridge).
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub server_url: Option<String>,

    /// The events server's `[auth] token`; `FCP_ADMIN_EVENTS_AUTH_TOKEN` wins.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// Cluster monitoring configuration.
///
/// When `redis_url` is set, the admin API connects to Redis to read
/// cluster heartbeat keys written by other FCP services. When absent,
/// cluster monitoring is disabled and the UI shows setup instructions.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterConfig {
    /// The cluster's Redis: membership for the Cluster page, the service beacon
    /// and the Services and Logs pages, rate limits counted across admins, and
    /// sign-in security sent to every node. Unset, all of those are off here.
    /// Read once the admin has its settings, so it may be kept in the store
    /// as this node's own.
    #[setting(
        node,
        restart = "the membership, beacon and limits connect to it at startup",
        because = store,
        secret,
        format = "url"
    )]
    #[serde(default)]
    pub redis_url: Option<String>,

    /// The nodes' Redis key prefix. Default: `fcp:`; the other nodes' must be
    /// the same.
    #[setting(platform, restart = "the Redis connection is made with it at startup", because = store)]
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
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServicesConfig {
    /// Days a service may be down before its record is dropped from the
    /// Services page. Default: 7.
    #[setting(platform, live)]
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

/// The call manager the route preview asks what it would do with a call
/// (`docs/TENANT_TRUNKS.md` §12, phase 6d). Without `url`, a healthy,
/// non-draining call manager is found through `[cluster]`; with neither,
/// the preview answers 503.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallManagerConfig {
    /// A call manager's HTTP API (`http://fcp-call-manager:8084`). Unset, a
    /// healthy, non-draining call manager is found through `[cluster]`.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub url: Option<String>,

    /// That call manager's `[http] api_token`;
    /// `FCP_ADMIN_CALL_MANAGER_AUTH_TOKEN` wins.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// Live room controls (video layout, pin, spotlight, participant video,
/// dial-out) are proxied to one conference server's HTTP API. Any
/// conference node will do: it applies an operation when it hosts the
/// room and otherwise forwards to the hosting nodes itself. When
/// `server_url` is absent the live endpoints answer 503.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConferenceConfig {
    /// A conference server's HTTP API (`http://fcp-conference-server:8090`).
    /// Any conference node will do: it applies an operation when it hosts the
    /// room and otherwise forwards it to the nodes that do.
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub server_url: Option<String>,

    /// That API's bearer token, when it has `http.auth_enabled`.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,

    /// The secret browser join tokens are signed with: every conference
    /// server's `conference.join_secret` must be the same, and theirs is what
    /// checks a token. Without it the join-token endpoints answer 503.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub join_secret: Option<String>,

    /// The WebRTC gateway's public base URL (`https://meet.example.com`). With
    /// it, a minted token comes with the link to the gateway's join page, and
    /// the UI's "Join in browser" opens it.
    #[setting(platform, live, format = "url")]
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

    let config: AdminConfig = crate::parse_file("admin", &contents)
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
        assert_eq!(config.service.default_tenant_id, fcp_core::TenantId::nil());
        assert_eq!(config.api.bind_address.port(), 8080);
        assert!(config.api.bind_address.ip().is_loopback());
        assert!(config.api.auth_enabled);
        assert!(config
            .api
            .auth_token
            .as_deref()
            .is_some_and(|token| !token.is_empty()));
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
#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupServiceSection {
    /// The backup service's API (`http://fcp-backup:8096`).
    #[setting(platform, live, format = "url")]
    pub url: String,
    /// Its `[http] token`; `FCP_ADMIN_BACKUP_TOKEN` wins.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub token: Option<String>,
}
