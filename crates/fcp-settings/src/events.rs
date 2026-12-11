//! Configuration loading and management for fcp-events-server.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tracing::info;

/// Events server configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsConfig {
    /// What this node calls itself.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceConfig,

    /// The HTTP and WebSocket listener: events to clients, ingest, queries, and
    /// how batches are sent.
    #[setting(section)]
    #[serde(default)]
    pub websocket: WebSocketConfig,

    /// Where events come from: this process alone, or the cluster's Redis
    /// stream, and the regions they are forwarded to.
    #[setting(section)]
    #[serde(default)]
    pub event_bus: EventBusConfig,

    /// WebSocket connections this node accepts.
    #[setting(section)]
    #[serde(default)]
    pub limits: LimitsConfig,

    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingConfig,

    /// Other services this server would ask.
    #[setting(section)]
    #[serde(default)]
    pub upstream: UpstreamConfig,

    /// Tenants' webhooks delivered from here (`docs/WEBHOOKS.md`), and the
    /// database this server opens for them, emergency notification and
    /// voicemail by email.
    #[setting(section)]
    #[serde(default)]
    pub webhook: WebhookConfig,

    /// Cluster membership, and the Redis the service beacon is written to
    /// (`docs/SERVICES.md`).
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterConfig,

    /// Who may use this server: the static token and signed-in browsers'
    /// sessions.
    #[setting(section)]
    #[serde(default)]
    pub auth: AuthConfig,

    /// On-site notification of emergency calls (`docs/E911_BLOCK_2.md` §8): the
    /// channels and the retry policy.
    #[setting(section)]
    #[serde(default)]
    pub notifications: NotificationsConfig,

    /// Voicemail by email (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6).
    #[setting(section)]
    #[serde(default)]
    pub voicemail_email: VoicemailEmailConfig,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,
}

/// `[voicemail_email]`: a message left in a mailbox that asks for email is
/// sent to its owner through the tenant's relay (System › Email), with the
/// transcription and the audio when the mailbox asks. Runs wherever this
/// server opens its database (`[webhook] database_url`).
///
/// ```toml
/// [voicemail_email]
/// admin_url = "http://fcp-admin:8080"     # the audio, fetched with [auth] token
/// public_url = "https://pbx.example.com"  # links and the tenant's logo
/// ```
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoicemailEmailConfig {
    /// Email voicemail from this server to the mailboxes that ask for it. On by
    /// default; it runs only where this server opens its database
    /// (`webhook.database_url`, with webhooks or notifications on).
    #[setting(
        service,
        restart = "the voicemail mailer is started, or not, at startup", because = not_yet_live
    )]
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// The admin, whose internal route serves a message's audio to this
    /// server's `[auth] token`. Unset, the audio is read from the path the
    /// message names, which needs the voicemail volume mounted here.
    #[setting(platform, restart = "the voicemail mailer is made at startup with it", because = not_yet_live)]
    #[serde(default)]
    pub admin_url: Option<String>,
    /// Where people reach the admin (`https://pbx.example.com`): the email
    /// links to the user's voicemail page and shows the tenant's logo from it.
    /// The platform's public URL: in the settings store the admin's
    /// `api.sso.public_url`, one setting (`docs/CONFIGURATION_IN_DATABASE.md`
    /// §2.10). Unset, the email has no links.
    #[setting(platform, restart = "the voicemail mailer is made at startup with it", because = not_yet_live)]
    #[serde(default)]
    pub public_url: Option<String>,
    /// Seconds an email waits for its message's transcription before it goes
    /// without one. Default: 60.
    #[setting(platform, restart = "the voicemail mailer is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_transcription_wait_secs")]
    pub transcription_wait_secs: u64,
    /// Seconds between looks for the emails that are due. Default: 2.
    #[setting(
        service,
        restart = "the voicemail mailer is started at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_voicemail_email_interval_secs")]
    pub interval_secs: u64,
}

impl Default for VoicemailEmailConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            admin_url: None,
            public_url: None,
            transcription_wait_secs: default_transcription_wait_secs(),
            interval_secs: default_voicemail_email_interval_secs(),
        }
    }
}

fn default_transcription_wait_secs() -> u64 {
    60
}

fn default_voicemail_email_interval_secs() -> u64 {
    2
}

/// `[notifications]`: on-site notification of emergency calls (Kari's
/// Law, `docs/E911_BLOCK_2.md` §8). The notifier runs here, beside the
/// webhook dispatcher, and reads the same PostgreSQL storage.
///
/// ```toml
/// [notifications]
/// enabled = true
/// max_attempts = 5
///
/// [notifications.smtp]
/// host = "smtp.example.com"
/// port = 587
/// from = "fcp@example.com"
/// username = "fcp"
/// password = "enc:v1:…"        # sealed with encryption at rest
///
/// [notifications.sms]
/// url = "https://sms.example.net/send"
/// token = "enc:v1:…"
/// from = "+15185550100"
///
/// [notifications.call]
/// call_manager_url = "http://fcp-call-manager:8080"
/// auth_token = "enc:v1:…"
/// from = "sip:alerts@pbx.example.com"
/// ```
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotificationsConfig {
    /// Deliver emergency notifications from this server. On by default; it runs
    /// only with a channel (`smtp`, `sms`, `call`, or webhooks on) and the
    /// database.
    #[setting(service, restart = "the notifier is started, or not, at startup", because = not_yet_live)]
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Attempts per contact, the first included. Default: 5.
    #[setting(platform, restart = "the notifier is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_notify_attempts")]
    pub max_attempts: u32,

    /// Seconds before the second attempt; it doubles from there. Default: 30.
    #[setting(platform, restart = "the notifier is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_notify_base_delay_secs")]
    pub base_retry_delay_secs: u64,

    /// The longest a delay grows to, in seconds. Default: 300.
    #[setting(platform, restart = "the notifier is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_notify_max_delay_secs")]
    pub max_retry_delay_secs: u64,

    /// Seconds after the call was placed past which nothing is retried: a
    /// notice an hour late tells nobody anything useful. Default: 1800.
    #[setting(platform, restart = "the notifier is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_notify_give_up_secs")]
    pub give_up_after_secs: u64,

    /// Seconds between looks for due retries. Default: 20.
    #[setting(
        service,
        restart = "the notifier's retries are started at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_notify_retry_interval_secs")]
    pub retry_interval_secs: u64,

    /// The mail relay for email contacts, used where the database holds no
    /// relay (System › Email, `docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5): the
    /// tenant's relay, then the platform's, win over it. Voicemail by email
    /// goes out the same way.
    #[setting(section)]
    #[serde(default)]
    pub smtp: Option<SmtpConfig>,

    /// The SMS provider, for SMS contacts.
    #[setting(section)]
    #[serde(default)]
    pub sms: Option<SmsConfig>,

    /// The call manager that rings extensions and speaks the notice.
    #[setting(section)]
    #[serde(default)]
    pub call: Option<CallNotifyConfig>,
}

fn default_true() -> bool {
    true
}

fn default_notify_attempts() -> u32 {
    5
}

fn default_notify_base_delay_secs() -> u64 {
    30
}

fn default_notify_max_delay_secs() -> u64 {
    300
}

fn default_notify_give_up_secs() -> u64 {
    1800
}

fn default_notify_retry_interval_secs() -> u64 {
    20
}

impl NotificationsConfig {
    /// Whether this deployment has anywhere to deliver to of its own. A
    /// server with none still notifies webhook contacts when the webhook
    /// dispatcher is running.
    pub fn has_channel(&self) -> bool {
        self.smtp.is_some() || self.sms.is_some() || self.call.is_some()
    }
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            max_attempts: default_notify_attempts(),
            base_retry_delay_secs: default_notify_base_delay_secs(),
            max_retry_delay_secs: default_notify_max_delay_secs(),
            give_up_after_secs: default_notify_give_up_secs(),
            retry_interval_secs: default_notify_retry_interval_secs(),
            smtp: None,
            sms: None,
            call: None,
        }
    }
}

/// `[notifications.smtp]`.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SmtpConfig {
    /// The mail relay's host name.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    pub host: String,
    /// Its port. Default: 587.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_smtp_port")]
    pub port: u16,
    /// `starttls` (the default), `tls`, or `none`.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_smtp_encryption")]
    pub encryption: String,
    /// The relay's user name; unset, mail is sent without signing in.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default)]
    pub username: Option<String>,
    /// The relay's password. May be sealed with encryption at rest
    /// (`enc:v1:…`).
    #[setting(
        platform,
        restart = "the notifier's channels are made at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub password: Option<String>,
    /// The address notices come from.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    pub from: String,
    /// Seconds a send may take. Default: 20.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_smtp_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_smtp_port() -> u16 {
    587
}

fn default_smtp_encryption() -> String {
    "starttls".to_string()
}

fn default_smtp_timeout_secs() -> u64 {
    20
}

/// `[notifications.sms]`.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SmsConfig {
    /// Where the text is posted.
    #[setting(
        platform,
        restart = "the notifier's channels are made at startup", because = not_yet_live,
        format = "url"
    )]
    pub url: String,
    /// The provider's bearer token, sealed (`enc:v1:…`) or plain.
    #[setting(
        platform,
        restart = "the notifier's channels are made at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub token: Option<String>,
    /// The number texts come from, when the provider wants one.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default)]
    pub from: Option<String>,
    /// Seconds a post may take. Default: 10.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_sms_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_sms_timeout_secs() -> u64 {
    10
}

/// `[notifications.call]`.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallNotifyConfig {
    /// A call manager's HTTP API (`http://fcp-call-manager:8080`), asked to
    /// ring each contact's extension and speak the notice.
    #[setting(
        platform,
        restart = "the notifier's channels are made at startup", because = not_yet_live,
        format = "url"
    )]
    pub call_manager_url: String,
    /// That call manager's `[http] api_token`, sealed (`enc:v1:…`) or plain;
    /// `FCP_EVENTS_NOTIFY_CALL_TOKEN` wins.
    #[setting(
        platform,
        restart = "the notifier's channels are made at startup", because = not_yet_live,
        secret
    )]
    #[serde(default)]
    pub auth_token: Option<String>,
    /// Who the call comes from, a SIP URI; unset, the call manager's own.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default)]
    pub from: Option<String>,
    /// Seconds a contact's phone rings. Default: 30.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_call_ring_secs")]
    pub ring_timeout_secs: u64,
    /// Times the notice is spoken once the call is answered. Default: 2.
    #[setting(platform, restart = "the notifier's channels are made at startup", because = not_yet_live)]
    #[serde(default = "default_call_repeat")]
    pub repeat: u32,
}

fn default_call_ring_secs() -> u64 {
    30
}

fn default_call_repeat() -> u32 {
    2
}

/// Upstream services configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpstreamConfig {
    /// Call manager URL for registration data.
    #[setting(
        unused = "nothing here asks a call manager: registrations and calls are kept from the events this server receives"
    )]
    #[serde(default = "default_call_manager_url")]
    pub call_manager_url: String,
}

fn default_call_manager_url() -> String {
    "http://localhost:8084".to_string()
}

impl Default for UpstreamConfig {
    fn default() -> Self {
        Self {
            call_manager_url: default_call_manager_url(),
        }
    }
}

/// Webhook dispatcher configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// Deliver tenants' webhooks from this server. Off by default. On,
    /// `database_url` must open, or the server refuses to start.
    #[setting(
        service,
        restart = "the webhook dispatcher is started, or not, at startup", because = not_yet_live
    )]
    #[serde(default)]
    pub enabled: bool,

    /// Seconds a delivery may take. Default: 10. The admin's `[webhooks]
    /// request_timeout_secs` is the same for its test deliveries and replays.
    #[setting(
        platform,
        restart = "the webhook dispatcher is made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_webhook_request_timeout")]
    pub request_timeout_secs: u64,

    /// Times a failed delivery is tried again. Default: 5.
    #[setting(
        platform,
        restart = "the webhook dispatcher is made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_webhook_max_retries")]
    pub max_retries: u32,

    /// Seconds before a failed delivery's first retry, doubled each time.
    /// Default: 30.
    #[setting(
        platform,
        restart = "the webhook dispatcher is made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_webhook_base_retry_delay")]
    pub base_retry_delay_secs: u64,

    /// The longest wait between retries, in seconds. Default: 3600.
    #[setting(
        platform,
        restart = "the webhook dispatcher is made at startup with it", because = not_yet_live
    )]
    #[serde(default = "default_webhook_max_retry_delay")]
    pub max_retry_delay_secs: u64,

    /// Deliveries this node makes at once. Default: 50.
    #[setting(service, restart = "the webhook dispatcher is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_webhook_max_concurrent")]
    pub max_concurrent: usize,

    /// Seconds between looks for due retries. Default: 60.
    #[setting(service, restart = "the webhook dispatcher is made at startup with it", because = not_yet_live)]
    #[serde(default = "default_webhook_retry_interval")]
    pub retry_interval_secs: u64,

    /// The platform's PostgreSQL, opened when webhooks or notifications are on:
    /// the webhooks, notification contacts, mail relays and voicemail are read
    /// there; `FCP_EVENTS_WEBHOOK_DATABASE_URL` wins.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "default_webhook_database_url")]
    pub database_url: String,

    /// Deliver to loopback, private and link-local addresses too: for a lab,
    /// never a deployment tenants use. Off by default. The admin's `[webhooks]
    /// allow_private_targets` decides the same for the URLs a tenant may save,
    /// its tests and replays; set both alike.
    #[setting(
        platform,
        restart = "the webhook dispatcher is made at startup with it", because = not_yet_live
    )]
    #[serde(default)]
    pub allow_private_targets: bool,
}

fn default_webhook_request_timeout() -> u64 {
    10
}
fn default_webhook_max_retries() -> u32 {
    5
}
fn default_webhook_base_retry_delay() -> u64 {
    30
}
fn default_webhook_max_retry_delay() -> u64 {
    3600
}
fn default_webhook_max_concurrent() -> usize {
    50
}
fn default_webhook_retry_interval() -> u64 {
    60
}
fn default_webhook_database_url() -> String {
    "postgresql://localhost/fcp".to_string()
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            request_timeout_secs: default_webhook_request_timeout(),
            max_retries: default_webhook_max_retries(),
            base_retry_delay_secs: default_webhook_base_retry_delay(),
            max_retry_delay_secs: default_webhook_max_retry_delay(),
            max_concurrent: default_webhook_max_concurrent(),
            retry_interval_secs: default_webhook_retry_interval(),
            database_url: default_webhook_database_url(),
            allow_private_targets: false,
        }
    }
}

/// Authentication configuration for the events server.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// The bearer token for ingest, queries and WebSocket clients (also
    /// `?token=` on the WebSocket); the admin's and every node's `[events]
    /// auth_token` is this. Required for a non-loopback bind.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub token: Option<String>,

    /// The admin's `[api.session] signing_key`, so a signed-in browser's access
    /// token is accepted here too (`docs/IDENTITY_AND_DEVICES.md` phase 1). In
    /// the settings store it is that one sealed platform secret,
    /// `api.session.signing_key` (`docs/CONFIGURATION_IN_DATABASE.md` §2.10);
    /// in a file it must say the same. Unset, the key is derived from `token`,
    /// which works while the admin derives its key from the same token.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub session_signing_key: Option<String>,

    /// The admin's `[api.session] previous_signing_keys`: tokens they signed
    /// are still accepted. In the settings store that one platform secret,
    /// `api.session.previous_signing_keys`; in a file, the same as the
    /// admin's.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub previous_session_signing_keys: Vec<String>,
}

/// Cluster configuration.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterConfig {
    /// Join cluster membership, so the admin and peers see this node. Off by
    /// default; the service beacon is written either way.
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

    /// The Redis membership heartbeats into and the service beacon is written
    /// to. Unset, `event_bus.redis_url`; with neither, the node is not listed.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,

    /// Seconds between this node's membership heartbeats. Default: 5.
    #[setting(service, restart = "membership is joined at startup with it", because = not_yet_live)]
    #[serde(default = "default_cluster_heartbeat_interval")]
    pub heartbeat_interval_secs: u64,

    /// Seconds a heartbeat stays valid: a node silent for longer is taken to be
    /// gone. Default: 15; keep it a few heartbeats long.
    #[setting(service, restart = "membership is joined at startup with it", because = not_yet_live)]
    #[serde(default = "default_cluster_heartbeat_ttl")]
    pub heartbeat_ttl_secs: u64,
}

fn default_cluster_heartbeat_interval() -> u64 {
    5
}
fn default_cluster_heartbeat_ttl() -> u64 {
    15
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            redis_url: None,
            heartbeat_interval_secs: default_cluster_heartbeat_interval(),
            heartbeat_ttl_secs: default_cluster_heartbeat_ttl(),
        }
    }
}

/// Service configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// The kind of service this node is in cluster membership, `events`: leave
    /// it unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,

    /// This node's id: its row on the Services page, its layer in the store,
    /// and its consumer on the event stream unless `event_bus.consumer_name`
    /// says another.
    #[setting(bootstrap, default = "events-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,
}

fn default_service_type() -> String {
    "events".to_string()
}

fn default_node_id() -> String {
    format!("events-{}", uuid::Uuid::new_v4())
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
        }
    }
}

/// WebSocket configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebSocketConfig {
    /// Where the HTTP API and WebSockets listen. Loopback by default
    /// (`127.0.0.1:8081`); a non-loopback bind needs `auth.token`.
    #[setting(node, restart = "the socket is bound at startup", because = not_yet_live, format = "address")]
    #[serde(default = "default_bind_address")]
    pub bind_address: SocketAddr,

    /// Seconds between pings to each WebSocket client. Default: 30.
    #[setting(service, restart = "the connection manager is made at startup with it", because = not_yet_live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_heartbeat_interval_secs", with = "serde_duration")]
    pub heartbeat_interval: Duration,

    /// Seconds a WebSocket client may be silent before it is dropped. Default:
    /// 60.
    #[setting(service, restart = "the connection manager is made at startup with it", because = not_yet_live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_client_timeout_secs", with = "serde_duration")]
    pub client_timeout: Duration,

    /// Max message size (bytes).
    #[setting(unused = "nothing passes it to the WebSocket; messages are not limited by it")]
    #[serde(default = "default_max_message_size")]
    pub max_message_size: usize,

    /// Events sent to a client in one message at most. Default: 10.
    #[setting(service, live)]
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,

    /// Milliseconds a batch waits to fill before it is sent. Default: 100.
    #[setting(service, live)]
    #[schemars(with = "u64")]
    #[serde(default = "default_batch_timeout_ms", with = "serde_duration_millis")]
    pub batch_timeout: Duration,
}

fn default_bind_address() -> SocketAddr {
    "127.0.0.1:8081".parse().unwrap()
}

fn default_heartbeat_interval_secs() -> Duration {
    Duration::from_secs(30)
}

fn default_client_timeout_secs() -> Duration {
    Duration::from_secs(60)
}

fn default_max_message_size() -> usize {
    1024 * 1024 // 1MB
}

fn default_batch_size() -> usize {
    10
}

fn default_batch_timeout_ms() -> Duration {
    Duration::from_millis(100)
}

impl Default for WebSocketConfig {
    fn default() -> Self {
        Self {
            bind_address: default_bind_address(),
            heartbeat_interval: default_heartbeat_interval_secs(),
            client_timeout: default_client_timeout_secs(),
            max_message_size: default_max_message_size(),
            batch_size: default_batch_size(),
            batch_timeout: default_batch_timeout_ms(),
        }
    }
}

/// Event bus configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventBusConfig {
    /// `in-memory` (the default: only what this server is posted) or `redis`:
    /// the cluster's event stream, read under `consumer_group`, with `/ingest`
    /// written to it.
    #[setting(service, restart = "the event bus is built at startup", because = not_yet_live)]
    #[serde(default = "default_event_bus_type")]
    pub bus_type: String,

    /// Buffer size for event streams.
    #[setting(unused = "the in-memory bus is made without a size")]
    #[serde(default = "default_buffer_size")]
    pub buffer_size: usize,

    /// The cluster's Redis, the event stream's; needed with `bus_type =
    /// "redis"`.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,

    /// The nodes' Redis key prefix; the stream is `<prefix>event_stream`.
    /// Default: `fcp:`, which the call managers' prefix is: another loses their
    /// events.
    #[setting(platform, restart = "the event stream is opened at startup", because = store)]
    #[serde(default = "default_redis_key_prefix")]
    pub redis_key_prefix: String,

    /// The consumer group the events servers read the stream in: each event is
    /// taken by one server of the group. Default: `fcp-events-server`.
    #[setting(service, restart = "the event stream is opened at startup", because = not_yet_live)]
    #[serde(default = "default_consumer_group")]
    pub consumer_group: String,

    /// This server's consumer within the group, unique per instance; the node
    /// id when unset. It names one instance, so it is read from the file only
    /// and never stored with the section: a value stored once would be every
    /// server's sharing the database, and a default made at each start rewrote
    /// the section at each start (#341). A node's own key
    /// (`fcp_core::config_store::is_node_key`).
    #[setting(node, restart = "the event stream is opened at startup", because = not_yet_live)]
    #[serde(default)]
    pub consumer_name: Option<String>,

    /// Seconds an event handed to a consumer may go unacknowledged before
    /// another takes it over, or this server when it starts again: the consumer
    /// that had it has gone (`docs/DEEP_TESTING.md` D5b). Default: 60.
    #[setting(service, restart = "the stream consumer is started at startup with it", because = not_yet_live)]
    #[serde(default = "default_claim_idle_secs")]
    pub claim_idle_secs: u64,

    /// Other regions' Redis instances this region's events are forwarded to
    /// (`[[event_bus.peer_regions]]`, cross-region fan-out,
    /// `docs/MULTI_REGION.md`). Needs `bus_type = "redis"`. Every region should
    /// list every other region.
    #[setting(section)]
    #[serde(default)]
    pub peer_regions: Vec<PeerRegionConfig>,
}

impl EventBusConfig {
    /// The name this server reads the stream under: `consumer_name`, else
    /// the node id, so a server keeps its pending entries across restarts.
    pub fn consumer<'a>(&'a self, node_id: &'a str) -> &'a str {
        self.consumer_name.as_deref().unwrap_or(node_id)
    }
}

/// One peer region for the event bridge.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeerRegionConfig {
    /// The peer's `[cluster] region` label.
    #[setting(node, restart = "the event bridge is started at startup", because = not_yet_live)]
    pub region: String,
    /// The peer region's Redis.
    #[setting(
        node,
        restart = "the event bridge is started at startup", because = not_yet_live,
        secret,
        format = "url"
    )]
    pub redis_url: String,
    /// The key prefix the peer's nodes use; unset, this server's
    /// `redis_key_prefix`.
    #[setting(node, restart = "the event bridge is started at startup", because = store)]
    #[serde(default)]
    pub key_prefix: Option<String>,
}

fn default_event_bus_type() -> String {
    "in-memory".to_string()
}

fn default_buffer_size() -> usize {
    1000
}

fn default_redis_key_prefix() -> String {
    "fcp:".to_string()
}

fn default_consumer_group() -> String {
    "fcp-events-server".to_string()
}

fn default_claim_idle_secs() -> u64 {
    60
}

impl Default for EventBusConfig {
    fn default() -> Self {
        Self {
            bus_type: default_event_bus_type(),
            buffer_size: default_buffer_size(),
            redis_url: None,
            redis_key_prefix: default_redis_key_prefix(),
            consumer_group: default_consumer_group(),
            consumer_name: None,
            claim_idle_secs: default_claim_idle_secs(),
            peer_regions: Vec::new(),
        }
    }
}

/// Connection limits configuration
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LimitsConfig {
    /// WebSocket connections this node holds at most. Default: 10000.
    #[setting(service, live)]
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,

    /// WebSocket connections one tenant may hold on this node. Default: 100.
    #[setting(service, live)]
    #[serde(default = "default_max_connections_per_tenant")]
    pub max_connections_per_tenant: usize,
}

fn default_max_connections() -> usize {
    10000
}

fn default_max_connections_per_tenant() -> usize {
    100
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_connections: default_max_connections(),
            max_connections_per_tenant: default_max_connections_per_tenant(),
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

/// Helper module for serializing/deserializing Duration as seconds
mod serde_duration {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(duration.as_secs())
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let secs = u64::deserialize(deserializer)?;
        Ok(Duration::from_secs(secs))
    }
}

/// Helper module for serializing/deserializing Duration as milliseconds
mod serde_duration_millis {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(duration.as_millis() as u64)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let millis = u64::deserialize(deserializer)?;
        Ok(Duration::from_millis(millis))
    }
}

/// What the events server refuses to start on: a listener off the loopback
/// with no `[auth] token`.
pub fn validate_config(config: &EventsConfig) -> Result<()> {
    if !config.websocket.bind_address.ip().is_loopback()
        && config
            .auth
            .token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .is_none()
    {
        anyhow::bail!(
            "Refusing to bind fcp-events-server to {} without auth.token configured",
            config.websocket.bind_address
        );
    }
    validate_node_file(config)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C8): [`validate_config`] without "`auth.token` on a public bind", a
/// token the node commonly pins (`FCP_EVENTS_AUTH_TOKEN`) and the store
/// may not have yet. The node holds itself to the whole rule with its pins
/// at every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(_config: &EventsConfig) -> Result<()> {
    Ok(())
}

/// Load configuration from file or use defaults.
///
/// Configuration priority:
/// 1. File specified via --config or FCP_EVENTS_CONFIG
/// 2. ./fcp-events-server.toml in current directory
/// 3. Default configuration
pub fn load_config(config_path: Option<&Path>) -> Result<EventsConfig> {
    let config = if let Some(path) = config_path {
        load_config_from_file(path)?
    } else {
        let default_path = Path::new("fcp-events-server.toml");
        if default_path.exists() {
            info!("Loading configuration from {}", default_path.display());
            load_config_from_file(default_path)?
        } else {
            info!("No configuration file found, using defaults");
            EventsConfig::default()
        }
    };

    info!(
        bind_address = %config.websocket.bind_address,
        max_connections = config.limits.max_connections,
        event_bus_type = %config.event_bus.bus_type,
        "Configuration loaded successfully"
    );

    Ok(config)
}

/// Load configuration from a specific file.
fn load_config_from_file(path: &Path) -> Result<EventsConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;

    let config: EventsConfig = crate::parse_file("events", &contents)
        .with_context(|| format!("Failed to parse config file: {}", path.display()))?;

    info!("Configuration loaded from {}", path.display());
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = EventsConfig::default();
        assert_eq!(config.service.service_type, "events");
        assert!(config.websocket.bind_address.ip().is_loopback());
        assert_eq!(config.websocket.bind_address.port(), 8081);
        assert_eq!(config.event_bus.bus_type, "in-memory");
        assert_eq!(config.limits.max_connections, 10000);
        assert!(!config.webhook.enabled);
        assert_eq!(config.webhook.max_retries, 5);
        assert!(config.auth.token.is_none());
    }

    #[test]
    fn peer_regions_parse_with_optional_prefix() {
        let toml_src = r#"
[event_bus]
bus_type = "redis"
redis_url = "redis://us:6379"

[[event_bus.peer_regions]]
region = "eu-west"
redis_url = "redis://eu:6379"

[[event_bus.peer_regions]]
region = "ap-south"
redis_url = "redis://ap:6379"
key_prefix = "fcp-ap:"
"#;
        let config: EventsConfig = toml::from_str(toml_src).unwrap();
        assert_eq!(config.event_bus.peer_regions.len(), 2);
        assert_eq!(config.event_bus.peer_regions[0].region, "eu-west");
        assert_eq!(config.event_bus.peer_regions[0].key_prefix, None);
        assert_eq!(
            config.event_bus.peer_regions[1].key_prefix.as_deref(),
            Some("fcp-ap:")
        );
        assert!(EventsConfig::default().event_bus.peer_regions.is_empty());
    }

    #[test]
    fn the_stored_event_bus_section_is_the_same_at_every_start() {
        // #341: what is reconciled with the database must not change
        // between two starts of the same file.
        let a = serde_json::to_value(EventBusConfig::default()).unwrap();
        let b = serde_json::to_value(EventBusConfig::default()).unwrap();
        assert_eq!(a, b);
        let (shared, _) = fcp_core::split_section(&a);
        assert!(shared.get("consumer_name").is_none(), "{shared}");

        let config: EventsConfig = toml::from_str(
            r#"
[service]
node_id = "events-01"

[event_bus]
consumer_name = "worker-a"
"#,
        )
        .unwrap();
        assert_eq!(config.event_bus.consumer("events-01"), "worker-a");
        // Stored without it: each server keeps its own from its file.
        let (stored, own) =
            fcp_core::split_section(&serde_json::to_value(&config.event_bus).unwrap());
        assert!(stored.get("consumer_name").is_none(), "{stored}");
        assert_eq!(own["consumer_name"], "worker-a");
        assert_eq!(EventBusConfig::default().consumer("events-01"), "events-01");
    }

    #[test]
    fn test_load_default_config() {
        // Should not fail when no config file exists
        let result = load_config(None);
        assert!(result.is_ok());
    }
}
