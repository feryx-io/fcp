//! fcp-link's configuration: where the cloud is, what to enroll with,
//! where to keep what enrollment gave, and what to look at here.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkFileConfig {
    /// This link.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceConfig,
    /// How the link reaches the cloud and keeps what enrollment gave it.
    #[setting(section)]
    #[serde(default)]
    pub link: LinkConfig,
    /// The site's own stores, and what the link carries between them and the cloud.
    #[setting(section)]
    #[serde(default)]
    pub site: SiteConfig,
    /// The health endpoint.
    #[setting(section)]
    #[serde(default)]
    pub health: HealthConfig,
    /// Logging, until settings arrive.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingConfig,
    /// Voicemail by email from the site.
    #[setting(section)]
    #[serde(default)]
    pub voicemail_email: VoicemailEmailConfig,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

/// Voicemail by email at the site (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7):
/// the link sends the site's own, read from its event stream and database,
/// through the relay the cloud gave it, whether or not the cloud is
/// reachable. Needs `[site] redis_url` and `database_url`.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoicemailEmailConfig {
    /// Send the site's voicemail email from this link.
    #[setting(service, restart = "the mailer is started at startup", because = not_yet_live)]
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Where people reach the site's admin, for the email's link and logo: in
    /// the site's settings store its admin's `api.sso.public_url`, the
    /// platform's one public URL (`docs/CONFIGURATION_IN_DATABASE.md` §2.10).
    #[setting(
        platform,
        restart = "the mailer is made at startup with it", because = not_yet_live,
        format = "url"
    )]
    #[serde(default)]
    pub public_url: Option<String>,
    /// How long an email waits for the message's transcription.
    #[setting(service, restart = "the mailer is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_transcription_wait_secs")]
    pub transcription_wait_secs: u64,
    /// How often due emails are sent.
    #[setting(service, restart = "the mailer is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_mail_interval_secs")]
    pub interval_secs: u64,
    /// The directory the call managers write messages under, as they name
    /// it (their `/app/data`)...
    #[setting(
        node,
        restart = "the mailer is made at startup with it", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub files_from: Option<String>,
    /// ...and where this link reads it. Both unset, a message's path is
    /// read as it is.
    #[setting(
        node,
        restart = "the mailer is made at startup with it", because = not_yet_live,
        format = "path"
    )]
    #[serde(default)]
    pub files_at: Option<String>,
}

fn default_transcription_wait_secs() -> u64 {
    60
}
fn default_mail_interval_secs() -> u64 {
    2
}

impl Default for VoicemailEmailConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            public_url: None,
            transcription_wait_secs: default_transcription_wait_secs(),
            interval_secs: default_mail_interval_secs(),
            files_from: None,
            files_at: None,
        }
    }
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// This link's id: its row on the Services page.
    #[setting(bootstrap)]
    #[serde(default = "default_node_id")]
    pub node_id: String,
}

fn default_node_id() -> String {
    "link-01".to_string()
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            node_id: default_node_id(),
        }
    }
}

/// `[link]`: the cloud, and the token and state of this site's enrollment.
///
/// ```toml
/// [link]
/// cloud_url = "https://cloud.example.com:8446"   # the enroll listener
/// link_url = "https://cloud.example.com:8447"    # the heartbeat listener (mutual TLS)
/// enrollment_token_file = "/run/secrets/fcp-enrollment-token"
/// state_dir = "/var/lib/fcp/link"                # the key, the certificate, the secret
/// cloud_ca = "/var/lib/fcp/certs/cloud-ca.crt"   # what signs the cloud's listeners, if not a public CA
/// ```
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkConfig {
    /// The cloud's enrollment listener, reached over TLS to enroll.
    #[setting(bootstrap, format = "url")]
    #[serde(default)]
    pub cloud_url: String,
    /// The cloud's link listener, reached under mutual TLS once enrolled: heartbeats, the change feed and records shipped up.
    #[setting(bootstrap, format = "url")]
    #[serde(default)]
    pub link_url: String,
    /// The one-time token, in the file or as `${NAME}` from the
    /// environment; needed only until the state directory holds a
    /// certificate.
    #[setting(bootstrap, secret)]
    #[serde(default)]
    pub enrollment_token: Option<String>,
    /// A file holding the one-time token, in place of `enrollment_token`.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub enrollment_token_file: Option<String>,
    /// Where enrollment's key, certificate and secret are kept, and the sync cursor.
    #[setting(bootstrap, format = "path")]
    #[serde(default = "default_state_dir")]
    pub state_dir: String,
    /// A CA to trust for the cloud's listeners, beside the system's.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub cloud_ca: Option<String>,
    /// Seconds between heartbeats until the cloud says otherwise.
    #[setting(
        service,
        restart = "the heartbeat's first interval is set at startup; the cloud's then rules", because = not_yet_live
    )]
    #[serde(default = "default_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
    /// Seconds a request to the cloud may take.
    #[setting(
        service,
        restart = "the clients to the cloud are made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_request_timeout_secs")]
    pub request_timeout_secs: u64,
}

fn default_state_dir() -> String {
    "/var/lib/fcp/link".to_string()
}
fn default_heartbeat_interval_secs() -> u64 {
    30
}
fn default_request_timeout_secs() -> u64 {
    10
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            cloud_url: String::new(),
            link_url: String::new(),
            enrollment_token: None,
            enrollment_token_file: None,
            state_dir: default_state_dir(),
            cloud_ca: None,
            heartbeat_interval_secs: default_heartbeat_interval_secs(),
            request_timeout_secs: default_request_timeout_secs(),
        }
    }
}

/// `[site]`: what the link looks at and writes to here. With the site's
/// Redis, the heartbeat carries every node of the site's cluster and its
/// release. With the site's Postgres, the link keeps it a copy of the
/// tenant's configuration from the cloud (`docs/HYBRID_CONTROL_PLANE.md`
/// §3.2): a snapshot first, then every change as the cloud journals it.
/// Secrets arrive over the link and are sealed under the site's own key,
/// which this process reads as every binary does (`FCP_ENCRYPTION_PROVIDER`,
/// `FCP_MASTER_KEY`, `docs/ENCRYPTION.md`).
///
/// ```toml
/// [site]
/// database_url = "postgresql://fcp:${FCP_DB_PASSWORD}@postgres/fcp"
/// redis_url = "redis://redis:6379"
/// ```
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// The site's Redis: its services' beacons and event stream.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,
    /// Seconds a site service's beacon is believed without a new one.
    #[setting(
        service,
        restart = "the site's cluster reader is made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_heartbeat_ttl_secs")]
    pub heartbeat_ttl_secs: u64,
    /// The site's Postgres; without it the link carries no configuration.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub database_url: Option<String>,
    /// Connections to the site's Postgres the link may hold.
    #[setting(node, restart = "the pool is sized when it is made", because = pool)]
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
    /// Seconds the change feed is held open by the cloud before answering
    /// empty; the link asks again at once.
    #[setting(service, restart = "the sync is started at startup with it", because = not_yet_live)]
    #[serde(default = "default_feed_wait_secs")]
    pub feed_wait_secs: u64,
    /// How often the site's records are looked at for shipping, when
    /// nothing was found to ship (`docs/HYBRID_CONTROL_PLANE.md` §3.3).
    #[setting(service, restart = "the shipper is started at startup with it", because = not_yet_live)]
    #[serde(default = "default_ship_interval_secs")]
    pub ship_interval_secs: u64,
    /// Records per batch sent up.
    #[setting(service, restart = "the shipper is started at startup with it", because = not_yet_live)]
    #[serde(default = "default_ship_batch")]
    pub ship_batch: usize,
    /// The directories holding the site's recordings and voicemail — what
    /// the link may send up, or remove, at the cloud's request. A path
    /// outside them is refused. Empty: no file leaves or goes.
    #[setting(
        node,
        restart = "the cloud's requests are taken by a task started with them", because = not_yet_live
    )]
    #[serde(default)]
    pub file_roots: Vec<String>,
    /// Forward the site's events (from its Redis stream) to the cloud, so
    /// the tenant's webhooks fire there.
    #[setting(
        service,
        restart = "the event forwarder is started, or not, at startup", because = not_yet_live
    )]
    #[serde(default = "default_true")]
    pub forward_events: bool,
    /// Carry the site's services' warnings and errors to the cloud, so the
    /// platform sees a site's trouble on its Logs page
    /// (`docs/LOG_VIEWER.md` §5). Needs `redis_url`.
    #[setting(service, restart = "the log forwarder is started, or not, at startup", because = not_yet_live)]
    #[serde(default = "default_true")]
    pub forward_logs: bool,
    /// Where the firmware images the tenant's targets name are kept, fetched
    /// from the cloud: the site admin's `[api.firmware] directory`
    /// (`docs/PROVISIONING.md` §11). Unset, the site's phones get no
    /// firmware.
    #[setting(
        node,
        restart = "the firmware cache is started at startup, and the beacon measures it", because = directory,
        format = "path"
    )]
    #[serde(default)]
    pub firmware_dir: Option<String>,
    /// What the site's call managers carry to the link's `/push` (their
    /// `[push.relay] token`), whose pushes the link sends up for the cloud
    /// to send (`docs/PUSH.md` §2.4). Unset, the link relays none.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub push_token: Option<String>,
}

fn default_heartbeat_ttl_secs() -> u64 {
    15
}
fn default_max_connections() -> u32 {
    4
}
fn default_feed_wait_secs() -> u64 {
    25
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            redis_url: None,
            heartbeat_ttl_secs: default_heartbeat_ttl_secs(),
            database_url: None,
            max_connections: default_max_connections(),
            feed_wait_secs: default_feed_wait_secs(),
            ship_interval_secs: default_ship_interval_secs(),
            ship_batch: default_ship_batch(),
            file_roots: Vec::new(),
            forward_events: true,
            forward_logs: true,
            firmware_dir: None,
            push_token: None,
        }
    }
}

fn default_ship_interval_secs() -> u64 {
    5
}

fn default_ship_batch() -> usize {
    200
}

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HealthConfig {
    /// Bind address for `/health` and `/ready`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_health_bind")]
    pub bind_address: SocketAddr,
}

fn default_health_bind() -> SocketAddr {
    "127.0.0.1:8096".parse().unwrap()
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            bind_address: default_health_bind(),
        }
    }
}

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
    "compact".to_string()
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

pub fn load_config(path: Option<&Path>) -> Result<LinkFileConfig> {
    let Some(path) = path else {
        info!("No configuration file given; using defaults");
        return Ok(LinkFileConfig::default());
    };
    let contents =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let config: LinkFileConfig = crate::parse_file("link", &contents)
        .with_context(|| format!("parsing {}", path.display()))?;
    info!(path = %path.display(), "Configuration loaded");
    Ok(config)
}

/// What must hold before the link runs.
pub fn validate_config(config: &LinkFileConfig) -> Result<()> {
    for (name, value) in [
        ("link.cloud_url", &config.link.cloud_url),
        ("link.link_url", &config.link.link_url),
    ] {
        let value = value.trim();
        if value.is_empty() {
            anyhow::bail!("{name} must be set (or FCP_LINK_CLOUD_URL / FCP_LINK_LINK_URL)");
        }
        if !value.starts_with("https://") {
            anyhow::bail!("{name} must be an https:// URL; the link never speaks plain HTTP");
        }
    }
    validate_node_file(config)
}

/// A link's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C8): [`validate_config`] without the cloud's two addresses, which are
/// bootstrap (the file's or `FCP_LINK_*`'s) and never in the store.
pub fn validate_node_file(config: &LinkFileConfig) -> Result<()> {
    if config.link.heartbeat_interval_secs == 0 {
        anyhow::bail!("link.heartbeat_interval_secs must be greater than zero");
    }
    if config.site.max_connections == 0 {
        anyhow::bail!("site.max_connections must be greater than zero");
    }
    if config
        .site
        .push_token
        .as_deref()
        .is_some_and(|t| t.trim().is_empty())
    {
        anyhow::bail!("site.push_token is empty: set it, or leave it out to relay no pushes");
    }
    if config.site.feed_wait_secs > 30 {
        anyhow::bail!("site.feed_wait_secs is at most 30, the longest the cloud holds the feed");
    }
    Ok(())
}

fn default_true() -> bool {
    true
}
