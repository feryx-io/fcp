//! SNMP destinations (`docs/SNMP.md` §2.6): the managers traps are sent to,
//! how they are spoken to, and what each is sent. The protocol is
//! `fcp-snmp`'s; this is what is kept.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

use crate::TenantId;

/// The SNMP version a destination is spoken to in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum SnmpVersion {
    /// SNMPv2c with a community.
    V2c,
    /// SNMPv3 with a USM user (the default).
    #[default]
    V3,
}

/// How a v3 user's messages are authenticated. MD5 is not offered
/// (`docs/SNMP.md` §6 Q12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum SnmpAuth {
    Sha1,
    Sha224,
    #[default]
    Sha256,
    Sha384,
    Sha512,
}

/// How a v3 user's messages are encrypted; DES is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum SnmpPrivacy {
    /// authNoPriv: authenticated, not encrypted.
    None,
    #[default]
    Aes128,
    Aes192,
    Aes256,
}

/// A v3 user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpUser {
    pub name: String,
    #[serde(default)]
    pub auth: SnmpAuth,
    /// Opened: sealed at rest, never returned by the API.
    #[serde(default)]
    pub auth_password: String,
    #[serde(default)]
    pub privacy: SnmpPrivacy,
    /// Opened: sealed at rest, never returned by the API.
    #[serde(default)]
    pub privacy_password: String,
}

/// Whether a destination is sent traps or informs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum SnmpNotify {
    /// Sent once; nothing comes back.
    #[default]
    Trap,
    /// Acknowledged by the manager, and sent again until it is.
    Inform,
}

/// What a destination is sent (`docs/SNMP.md` §2.6). Empty, the default:
/// every alarm and every typed notification, and the generic notification
/// for every event outside the quiet families (call, media, registration,
/// presence, line, sip, ivr, flow).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SnmpFilter {
    /// The least severity sent: `critical`, `major`, `minor`, `warning`
    /// or `indeterminate`. A clear is sent when its raise was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_severity: Option<String>,
    /// Sent though the default leaves them out: event types (`call.ended`),
    /// families (`call.*`) or trap names (`fcpNodeStarted`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    /// Never sent, in the same forms. Exclusion wins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Only what concerns these tenants (and the platform's own, which
    /// concerns none). Empty: every tenant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tenants: Vec<TenantId>,
    /// Only what comes from these service kinds (`call-manager`, `sbc`).
    /// Empty: every kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_kinds: Vec<String>,
    /// Also what happens at the tenants' sites (`docs/SNMP.md` §2.8): their
    /// events and services, as they come up the link, marked `fcpSiteId`.
    /// Off: a cloud destination hears the cloud alone, a site's own NOC
    /// hearing its site.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sites: bool,
}

/// The severities a filter may name, most severe first.
pub const SEVERITIES: [&str; 5] = ["critical", "major", "minor", "warning", "indeterminate"];

/// Default traps a second per destination, and the burst above it.
pub const DEFAULT_RATE_PER_SEC: u32 = 50;
pub const DEFAULT_BURST: u32 = 200;
/// An inform's wait and tries (`docs/SNMP.md` §2.5).
pub const DEFAULT_TIMEOUT_MS: u32 = 5_000;
pub const DEFAULT_RETRIES: u32 = 3;
/// The shortest password USM allows (RFC 3414 §11.2).
pub const MIN_PASSWORD: usize = 8;

fn default_port() -> u16 {
    162
}
fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_MS
}
fn default_retries() -> u32 {
    DEFAULT_RETRIES
}
fn default_rate() -> u32 {
    DEFAULT_RATE_PER_SEC
}
fn default_burst() -> u32 {
    DEFAULT_BURST
}
fn yes() -> bool {
    true
}

/// A manager traps are sent to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpDestination {
    pub id: String,
    pub name: String,
    /// A host name or address.
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub version: SnmpVersion,
    /// v2c's community. Opened: sealed at rest, never returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community: Option<String>,
    /// v3's user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<SnmpUser>,
    #[serde(default)]
    pub notify: SnmpNotify,
    /// An inform's wait for its answer, each try.
    #[serde(default = "default_timeout")]
    pub timeout_ms: u32,
    /// How many times an unanswered inform is sent again.
    #[serde(default = "default_retries")]
    pub retries: u32,
    #[serde(default)]
    pub filter: SnmpFilter,
    #[serde(default = "default_rate")]
    pub rate_per_sec: u32,
    #[serde(default = "default_burst")]
    pub burst: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl SnmpDestination {
    /// Why this destination cannot be used, if it cannot.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("A destination needs a name".into());
        }
        if name.len() > 100 {
            return Err("A destination's name is at most 100 characters".into());
        }
        let host = self.host.trim();
        if host.is_empty() {
            return Err("A destination needs a host".into());
        }
        if host.contains(char::is_whitespace) || host.contains('/') {
            return Err(format!("{host} is not a host name or address"));
        }
        if self.port == 0 {
            return Err("A destination needs a port".into());
        }
        match self.version {
            SnmpVersion::V2c => {
                let community = self.community.as_deref().unwrap_or("");
                if community.is_empty() {
                    return Err("SNMPv2c needs a community".into());
                }
                if community.len() > 255 {
                    return Err("A community is at most 255 bytes".into());
                }
                if self.user.is_some() {
                    return Err("SNMPv2c takes a community, not a user".into());
                }
            }
            SnmpVersion::V3 => {
                let Some(user) = &self.user else {
                    return Err("SNMPv3 needs a user".into());
                };
                if self.community.is_some() {
                    return Err("SNMPv3 takes a user, not a community".into());
                }
                let n = user.name.trim();
                if n.is_empty() || n.len() > 32 {
                    return Err("A user's name is 1 to 32 characters".into());
                }
                if user.auth_password.len() < MIN_PASSWORD {
                    return Err(format!(
                        "The authentication password is at least {MIN_PASSWORD} characters"
                    ));
                }
                if user.privacy != SnmpPrivacy::None && user.privacy_password.len() < MIN_PASSWORD {
                    return Err(format!(
                        "The privacy password is at least {MIN_PASSWORD} characters"
                    ));
                }
            }
        }
        if !(100..=60_000).contains(&self.timeout_ms) {
            return Err("An inform's timeout is 100 to 60,000 ms".into());
        }
        if self.retries > 10 {
            return Err("An inform is retried at most 10 times".into());
        }
        if self.rate_per_sec == 0 || self.rate_per_sec > 10_000 {
            return Err("The rate is 1 to 10,000 traps a second".into());
        }
        if self.burst == 0 || self.burst > 100_000 {
            return Err("The burst is 1 to 100,000 traps".into());
        }
        if let Some(s) = &self.filter.min_severity {
            if !SEVERITIES.contains(&s.as_str()) {
                return Err(format!(
                    "{s} is not a severity: one of {}",
                    SEVERITIES.join(", ")
                ));
            }
        }
        for pattern in self.filter.include.iter().chain(&self.filter.exclude) {
            let p = pattern.trim();
            if p.is_empty() || p.contains(char::is_whitespace) {
                return Err(format!("{pattern:?} is not an event type, family or trap"));
            }
        }
        Ok(())
    }

    /// Trimmed, and secrets that belong to the other version dropped.
    pub fn normalized(mut self) -> Self {
        self.name = self.name.trim().to_string();
        self.host = self.host.trim().to_string();
        if let Some(user) = &mut self.user {
            user.name = user.name.trim().to_string();
            if user.privacy == SnmpPrivacy::None {
                user.privacy_password.clear();
            }
        }
        self.filter.include = clean(std::mem::take(&mut self.filter.include));
        self.filter.exclude = clean(std::mem::take(&mut self.filter.exclude));
        self.filter.service_kinds = clean(std::mem::take(&mut self.filter.service_kinds));
        self.filter.min_severity = self
            .filter
            .min_severity
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        self
    }
}

fn clean(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = list
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    out.dedup();
    out
}

/// A destination as kept.
#[derive(Debug, Clone)]
pub struct StoredDestination {
    pub destination: SnmpDestination,
    pub created_at: SystemTime,
    pub updated_by: Option<String>,
    pub updated_at: SystemTime,
}

/// The destinations as the admin delivers them to the nodes that send
/// their own traps (`docs/SNMP.md` §2.2, §2.9, N3): every destination with
/// its secrets opened, over the node's settings token, kept in the node's
/// last-known-good file beside its settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveredDestinations {
    /// What the list is at: a digest of it, so a node asks with `since`
    /// and is answered `304` while nothing changed.
    pub version: String,
    pub destinations: Vec<SnmpDestination>,
}

impl DeliveredDestinations {
    /// The list as delivered: by id, its version the SHA-256 of its JSON.
    pub fn of(mut destinations: Vec<SnmpDestination>) -> Self {
        use sha2::{Digest, Sha256};
        destinations.sort_by(|a, b| a.id.cmp(&b.id));
        let json = serde_json::to_vec(&destinations).unwrap_or_default();
        Self {
            version: hex::encode(Sha256::digest(&json)),
            destinations,
        }
    }
}

/// Where destinations are kept.
#[async_trait]
pub trait SnmpStore: Send + Sync {
    /// Every destination, by name, secrets opened.
    async fn list_snmp_destinations(&self) -> anyhow::Result<Vec<StoredDestination>>;
    async fn get_snmp_destination(&self, id: &str) -> anyhow::Result<Option<StoredDestination>>;
    /// Keep a destination, new or changed; secrets are sealed. A name
    /// another destination has is refused.
    async fn put_snmp_destination(
        &self,
        destination: &SnmpDestination,
        by: Option<&str>,
    ) -> anyhow::Result<()>;
    async fn delete_snmp_destination(&self, id: &str) -> anyhow::Result<bool>;

    /// A site's own destinations (§2.8), by name.
    async fn list_site_snmp_destinations(
        &self,
        site_id: &str,
    ) -> anyhow::Result<Vec<StoredDestination>>;
    /// Every destination of every site of `tenant`: the tenant's slice.
    async fn list_tenant_site_snmp_destinations(
        &self,
        tenant_id: &str,
    ) -> anyhow::Result<Vec<SiteDestination>>;
    /// A site's destination by id, whichever site it is.
    async fn get_site_snmp_destination(&self, id: &str) -> anyhow::Result<Option<SiteDestination>>;
    /// Keep a site's destination; a name another of the site's has is
    /// refused.
    async fn put_site_snmp_destination(
        &self,
        site: &SiteDestination,
        by: Option<&str>,
    ) -> anyhow::Result<()>;
    async fn delete_site_snmp_destination(&self, site_id: &str, id: &str) -> anyhow::Result<bool>;

    /// Raise an alarm (§2.1): what it did to the active alarm table.
    async fn raise_snmp_alarm(&self, alarm: &NewAlarm) -> anyhow::Result<RaiseOutcome>;
    /// Clear an alarm, unless it is flapping (§2.6): then it is held raised
    /// until `release_flapping_snmp_alarms` lets it go.
    async fn clear_snmp_alarm(
        &self,
        alarm_id: &str,
        damping: &Damping,
    ) -> anyhow::Result<ClearOutcome>;
    /// Clear the flapping alarms that have stayed clear for `quiet`; those
    /// cleared, each by one caller only.
    async fn release_flapping_snmp_alarms(&self, quiet: Duration)
        -> anyhow::Result<Vec<SnmpAlarm>>;
    /// The active alarms (`active`), or every alarm newest first, at most
    /// `limit`.
    async fn list_snmp_alarms(&self, active: bool, limit: u32) -> anyhow::Result<Vec<SnmpAlarm>>;
    /// Acknowledge an active alarm by its row id (`Some((by, note))`), or
    /// take its acknowledgement away (`None`); whether there was one active.
    async fn acknowledge_snmp_alarm(
        &self,
        id: i64,
        acknowledgement: Option<(&str, &str)>,
    ) -> anyhow::Result<bool>;
    /// Forget alarms cleared more than `older_than` ago; how many.
    async fn prune_snmp_alarms(&self, older_than: Duration) -> anyhow::Result<u64>;
    /// Keep what was sent.
    async fn record_snmp_deliveries(&self, deliveries: &[SnmpDelivery]) -> anyhow::Result<()>;
    /// What was sent to a destination, newest first, at most `limit`.
    async fn list_snmp_deliveries(
        &self,
        destination_id: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<SnmpDelivery>>;
    /// What was sent to every destination, newest first, at most `limit`.
    async fn list_recent_snmp_deliveries(&self, limit: u32) -> anyhow::Result<Vec<SnmpDelivery>>;
    /// Keep the newest `keep` deliveries of each destination; how many went.
    async fn prune_snmp_deliveries(&self, keep: u32) -> anyhow::Result<u64>;
}

/// A site's own destination (§2.8): made at the cloud on the site's page,
/// carried down the link, and sent to by the site's events server and nodes
/// as if it were the site's platform's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteDestination {
    pub site_id: String,
    pub tenant_id: String,
    /// Its secrets opened: the link carries them under mutual TLS and the
    /// site seals them again with its own key.
    pub destination: SnmpDestination,
}

/// An alarm in the table (§2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpAlarm {
    pub id: i64,
    /// `<raise trap>/<what>`: a raise and its clear name the same one.
    pub alarm_id: String,
    /// The raise's trap.
    pub trap: String,
    pub severity: String,
    pub text: String,
    pub node_id: String,
    pub service_kind: String,
    pub host: String,
    pub region: String,
    pub site_id: String,
    pub tenant_id: Option<String>,
    pub raised_at: SystemTime,
    /// The last raise or severity change.
    pub changed_at: SystemTime,
    pub cleared_at: Option<SystemTime>,
    pub flapping: bool,
    /// A flapping alarm's clear, held since.
    pub clear_pending_since: Option<SystemTime>,
    /// Acknowledged on the page (a note, never a trap): when, by whom, and
    /// what they wrote. A raise at another severity takes it away.
    pub acknowledged_at: Option<SystemTime>,
    pub acknowledged_by: Option<String>,
    pub acknowledged_note: String,
}

/// An alarm to raise.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewAlarm {
    pub alarm_id: String,
    pub trap: String,
    pub severity: String,
    pub text: String,
    pub node_id: String,
    pub service_kind: String,
    pub host: String,
    pub region: String,
    pub site_id: String,
    pub tenant_id: Option<String>,
}

/// What a raise did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RaiseOutcome {
    /// It was not raised: send the raise.
    Raised,
    /// It was raised at another severity: send the raise again.
    Changed { previous: String },
    /// It was raised already, or held raised while flapping: send nothing.
    Unchanged,
}

/// What a clear did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClearOutcome {
    /// Cleared: send the clear.
    Cleared(Box<SnmpAlarm>),
    /// Held raised, flapping: send nothing now.
    Held,
    /// It was not raised: send nothing.
    NotRaised,
}

/// When an alarm is flapping: raised more than `raises` times in `window`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damping {
    pub raises: u32,
    pub window: Duration,
}

/// One trap sent, dropped or failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpDelivery {
    pub destination_id: String,
    pub at: SystemTime,
    pub trap: String,
    pub event_type: Option<String>,
    pub alarm_id: Option<String>,
    /// `sent`, `acknowledged`, `failed` or `dropped`.
    pub outcome: String,
    pub attempts: u32,
    pub error: Option<String>,
    /// The events server that sent it.
    pub sender: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v3() -> SnmpDestination {
        SnmpDestination {
            id: "d".into(),
            name: "NOC".into(),
            host: "nms.example.com".into(),
            port: 162,
            version: SnmpVersion::V3,
            community: None,
            user: Some(SnmpUser {
                name: "fcp".into(),
                auth: SnmpAuth::Sha256,
                auth_password: "authpass1".into(),
                privacy: SnmpPrivacy::Aes128,
                privacy_password: "privpass1".into(),
            }),
            notify: SnmpNotify::Trap,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            retries: DEFAULT_RETRIES,
            filter: SnmpFilter::default(),
            rate_per_sec: DEFAULT_RATE_PER_SEC,
            burst: DEFAULT_BURST,
            enabled: true,
        }
    }

    #[test]
    fn a_destination_is_checked() {
        assert!(v3().validate().is_ok());
        let mut d = v3();
        d.user.as_mut().unwrap().auth_password = "short".into();
        assert!(d.validate().is_err());
        let mut d = v3();
        d.version = SnmpVersion::V2c;
        assert!(d.validate().unwrap_err().contains("community"));
        d.user = None;
        d.community = Some("public".into());
        assert!(d.validate().is_ok());
        let mut d = v3();
        d.filter.min_severity = Some("loud".into());
        assert!(d.validate().is_err());
        let mut d = v3();
        d.user.as_mut().unwrap().privacy = SnmpPrivacy::None;
        d.user.as_mut().unwrap().privacy_password.clear();
        assert!(d.validate().is_ok());
    }

    #[test]
    fn a_destination_without_fields_takes_the_defaults() {
        let d: SnmpDestination = serde_json::from_str(
            r#"{"id":"x","name":"n","host":"h","community":"public","version":"v2c"}"#,
        )
        .unwrap();
        assert_eq!(d.port, 162);
        assert_eq!(d.rate_per_sec, 50);
        assert!(d.enabled);
        assert_eq!(d.notify, SnmpNotify::Trap);
    }
}
