//! Sign-in security (`docs/SIGN_IN_SECURITY.md`): the limits on SIP
//! authentication failures, the blocks they make, and the allow and deny
//! rules — shared by the node that blocks (`fcp_sip::auth_block`), the
//! loop that keeps nodes in step through Redis (`fcp_cluster::auth_blocks`)
//! and the admin.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::SystemTime;

/// The shortest and longest window failures may be counted over.
pub const WINDOW_SECS: std::ops::RangeInclusive<u64> = 10..=3600;
/// The shortest and longest block.
pub const BLOCK_SECS: std::ops::RangeInclusive<u64> = 60..=86_400;
/// The shortest and longest time a source's earlier blocks are remembered
/// for escalation: an hour to a week.
pub const REPEAT_WINDOW_SECS: std::ops::RangeInclusive<u64> = 3600..=604_800;
/// The shortest and longest automatic deny: an hour to 90 days.
pub const DENY_SECS: std::ops::RangeInclusive<u64> = 3600..=7_776_000;
/// Who an automatic deny rule names as its maker.
pub const AUTOMATIC_RULE_MAKER: &str = "sign-in security";

fn default_repeat_window_secs() -> u64 {
    86_400
}
fn default_true() -> bool {
    true
}
fn default_deny_after_blocks() -> u32 {
    3
}
fn default_deny_secs() -> u64 {
    604_800
}
fn default_max_unanswered() -> u32 {
    30
}
fn default_unanswered_window_secs() -> u64 {
    600
}
/// The shortest and longest window unanswered challenges are counted over.
pub const UNANSWERED_WINDOW_SECS: std::ops::RangeInclusive<u64> = 60..=3600;

/// How a node blocks a source that keeps failing SIP authentication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SipBlockSettings {
    /// Off: nothing is counted or blocked (deny rules still refuse).
    pub enabled: bool,
    /// Failures from one source within `window_secs` that block it.
    pub max_failures: u32,
    pub window_secs: u64,
    pub block_secs: u64,
    /// A block made on any node applies on every node.
    pub cluster_wide: bool,
    /// How long a source's blocks are remembered: a block made within this
    /// of earlier ones is a repeat.
    #[serde(default = "default_repeat_window_secs")]
    pub repeat_window_secs: u64,
    /// Each repeat within the window doubles the block, up to a day.
    #[serde(default = "default_true")]
    pub escalate: bool,
    /// A source blocked this many times within the window is given a deny
    /// rule by the admin; 0 never.
    #[serde(default = "default_deny_after_blocks")]
    pub deny_after_blocks: u32,
    /// How long an automatic deny rule lasts.
    #[serde(default = "default_deny_secs")]
    pub deny_secs: u64,
    /// Challenges a source leaves unanswered within
    /// `unanswered_window_secs` that block it (§2.2): requests with no
    /// credentials, or with a nonce this node never issued, from a source
    /// that has not signed in since. 0 is off.
    #[serde(default = "default_max_unanswered")]
    pub max_unanswered: u32,
    #[serde(default = "default_unanswered_window_secs")]
    pub unanswered_window_secs: u64,
}

impl Default for SipBlockSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_failures: 20,
            window_secs: 60,
            block_secs: 900,
            cluster_wide: true,
            repeat_window_secs: default_repeat_window_secs(),
            escalate: true,
            deny_after_blocks: default_deny_after_blocks(),
            deny_secs: default_deny_secs(),
            max_unanswered: default_max_unanswered(),
            unanswered_window_secs: default_unanswered_window_secs(),
        }
    }
}

impl SipBlockSettings {
    /// From a node's TOML: `max_auth_failures_per_source` (0 is off) and
    /// `auth_block_secs`, the minute window they always meant.
    pub fn from_toml(max_failures: u32, block_secs: u64) -> Self {
        Self {
            enabled: max_failures > 0,
            max_failures: max_failures.max(1),
            window_secs: 60,
            block_secs: block_secs.clamp(1, *BLOCK_SECS.end()),
            ..Self::default()
        }
    }

    /// How long a block lasts when `repeat` blocks of the same source came
    /// before it within the window: doubled for each when escalating, never
    /// past a day, and never shorter than the setting.
    pub fn block_secs_for(&self, repeat: u32) -> u64 {
        let base = self.block_secs.clamp(1, *BLOCK_SECS.end());
        if !self.escalate || repeat == 0 {
            return base;
        }
        base.saturating_mul(1u64 << repeat.min(32))
            .min(*BLOCK_SECS.end())
            .max(base)
    }

    /// Whether `blocks` within the window (this one included) earn the
    /// source a deny rule.
    pub fn denies_after(&self, blocks: u32) -> bool {
        self.deny_after_blocks > 0 && blocks >= self.deny_after_blocks
    }

    /// Whether the settings are ones a node can use.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_failures == 0 || self.max_failures > 10_000 {
            return Err("max_failures is 1 to 10000".into());
        }
        if !WINDOW_SECS.contains(&self.window_secs) {
            return Err(format!(
                "window_secs is {} to {}",
                WINDOW_SECS.start(),
                WINDOW_SECS.end()
            ));
        }
        if !BLOCK_SECS.contains(&self.block_secs) {
            return Err(format!(
                "block_secs is {} to {}",
                BLOCK_SECS.start(),
                BLOCK_SECS.end()
            ));
        }
        if !REPEAT_WINDOW_SECS.contains(&self.repeat_window_secs) {
            return Err(format!(
                "repeat_window_secs is {} to {}",
                REPEAT_WINDOW_SECS.start(),
                REPEAT_WINDOW_SECS.end()
            ));
        }
        if self.deny_after_blocks == 1 || self.deny_after_blocks > 100 {
            return Err("deny_after_blocks is 0 (never) or 2 to 100".into());
        }
        if self.max_unanswered > 10_000 {
            return Err("max_unanswered is 0 (off) to 10000".into());
        }
        if !UNANSWERED_WINDOW_SECS.contains(&self.unanswered_window_secs) {
            return Err(format!(
                "unanswered_window_secs is {} to {}",
                UNANSWERED_WINDOW_SECS.start(),
                UNANSWERED_WINDOW_SECS.end()
            ));
        }
        if !DENY_SECS.contains(&self.deny_secs) {
            return Err(format!(
                "deny_secs is {} to {}",
                DENY_SECS.start(),
                DENY_SECS.end()
            ));
        }
        Ok(())
    }
}

/// What an allow or deny rule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum RuleAction {
    /// Never counted, blocked or rate-limited: an office's NAT address.
    Allow,
    /// Refused at the transport, always.
    Deny,
}

/// An allow or deny rule on an address or a network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRule {
    pub network: ipnetwork::IpNetwork,
    pub action: RuleAction,
    /// After this (unix seconds) the rule no longer applies; `None` is
    /// permanent.
    #[serde(default)]
    pub expires_at: Option<u64>,
}

impl SourceRule {
    /// Whether the rule applies to `ip` at `now`.
    pub fn matches(&self, ip: IpAddr, now: SystemTime) -> bool {
        self.expires_at.is_none_or(|end| unix(now) < end) && self.network.contains(ip)
    }
}

/// Why a node blocked a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BlockReason {
    /// Wrong credentials, answering a challenge this node issued.
    #[default]
    WrongCredentials,
    /// Challenges it never answered: a scanner probing without a password.
    Unanswered,
    /// INVITEs from an address no trunk names, refused by a node that admits
    /// by source address (an SBC). Counted like unanswered challenges but
    /// never denied automatically: a carrier whose address is missing from
    /// its trunk recovers when the trunk is fixed (§2.3).
    NoTrunk,
}

impl BlockReason {
    pub fn as_str(self) -> &'static str {
        match self {
            BlockReason::WrongCredentials => "wrong_credentials",
            BlockReason::Unanswered => "unanswered",
            BlockReason::NoTrunk => "no_trunk",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "unanswered" => BlockReason::Unanswered,
            "no_trunk" => BlockReason::NoTrunk,
            _ => BlockReason::WrongCredentials,
        }
    }
}

/// A block one node made, as every node and the admin hear of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRecord {
    pub source: IpAddr,
    /// The node that blocked it (its service id), filled in by the loop.
    #[serde(default)]
    pub node: String,
    pub failures: u32,
    /// The distinct usernames tried in the window, most recent last.
    #[serde(default)]
    pub usernames: Vec<String>,
    #[serde(default)]
    pub realm: Option<String>,
    /// When it was made and when it ends, unix seconds.
    pub at: u64,
    pub until: u64,
    /// How many blocks of this source the node knew of within the repeat
    /// window before this one (0 for a first block).
    #[serde(default)]
    pub repeat: u32,
    #[serde(default)]
    pub reason: BlockReason,
}

/// Unix seconds of `t` (the epoch for anything before it).
pub fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What the Redis loop asks of a node's block table.
pub trait AuthBlockControl: Send + Sync {
    /// New limits, keeping the blocks and counts there are.
    fn configure(&self, settings: &SipBlockSettings);
    /// The blocks this node made since it was last asked.
    fn take_new_blocks(&self) -> Vec<BlockRecord>;
    /// The blocks every node made, still running: each source is refused
    /// until its time.
    fn set_shared(&self, blocked: &[(IpAddr, u64)]);
    /// Lift a block early, and forget the source's count.
    fn unblock(&self, source: IpAddr);
    /// The allow and deny rules in force, replacing those before.
    fn set_rules(&self, rules: &[SourceRule]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_checked_and_read_from_toml() {
        assert!(SipBlockSettings::default().validate().is_ok());
        let off = SipBlockSettings::from_toml(0, 900);
        assert!(!off.enabled && off.validate().is_ok());
        let short = SipBlockSettings {
            window_secs: 5,
            ..SipBlockSettings::default()
        };
        assert!(short.validate().is_err());
        let long = SipBlockSettings {
            block_secs: 90_000,
            ..SipBlockSettings::default()
        };
        assert!(long.validate().is_err());
        let once = SipBlockSettings {
            deny_after_blocks: 1,
            ..SipBlockSettings::default()
        };
        assert!(once.validate().is_err());
        // A row stored before escalation reads with its defaults.
        let old: SipBlockSettings = serde_json::from_str(
            r#"{"enabled":true,"max_failures":20,"window_secs":60,"block_secs":900,"cluster_wide":true}"#,
        )
        .unwrap();
        assert_eq!(old, SipBlockSettings::default());
    }

    #[test]
    fn a_repeat_block_doubles_up_to_a_day() {
        let s = SipBlockSettings::default();
        assert_eq!(s.block_secs_for(0), 900);
        assert_eq!(s.block_secs_for(1), 1800);
        assert_eq!(s.block_secs_for(2), 3600);
        assert_eq!(s.block_secs_for(7), 86_400);
        assert_eq!(s.block_secs_for(40), 86_400);
        let flat = SipBlockSettings {
            escalate: false,
            ..s.clone()
        };
        assert_eq!(flat.block_secs_for(5), 900);
        assert!(!s.denies_after(2) && s.denies_after(3));
        let never = SipBlockSettings {
            deny_after_blocks: 0,
            ..s
        };
        assert!(!never.denies_after(50));
    }

    #[test]
    fn a_rule_matches_its_network_until_it_expires() {
        let now = SystemTime::now();
        let rule = SourceRule {
            network: "203.0.113.0/24".parse().unwrap(),
            action: RuleAction::Allow,
            expires_at: Some(unix(now) + 60),
        };
        assert!(rule.matches("203.0.113.9".parse().unwrap(), now));
        assert!(!rule.matches("198.51.100.9".parse().unwrap(), now));
        assert!(!rule.matches(
            "203.0.113.9".parse().unwrap(),
            now + std::time::Duration::from_secs(61)
        ));
    }
}

/// How the web and API lock an account that keeps failing sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebLockoutSettings {
    pub max_failed_attempts: u32,
    pub lockout_secs: u64,
    /// Failed sign-ins from one address, whatever names it tries, within
    /// `source_window_secs` that block it for `source_block_secs`; 0 turns
    /// the limit off.
    #[serde(default = "default_max_failed_per_source")]
    pub max_failed_per_source: u32,
    #[serde(default = "default_source_window_secs")]
    pub source_window_secs: u64,
    #[serde(default = "default_source_block_secs")]
    pub source_block_secs: u64,
}

fn default_max_failed_per_source() -> u32 {
    20
}
fn default_source_window_secs() -> u64 {
    900
}
fn default_source_block_secs() -> u64 {
    1800
}

impl Default for WebLockoutSettings {
    fn default() -> Self {
        Self {
            max_failed_attempts: 5,
            lockout_secs: 1800,
            max_failed_per_source: default_max_failed_per_source(),
            source_window_secs: default_source_window_secs(),
            source_block_secs: default_source_block_secs(),
        }
    }
}

impl WebLockoutSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.max_failed_attempts) {
            return Err("max_failed_attempts is 1 to 100".into());
        }
        if !(60..=604_800).contains(&self.lockout_secs) {
            return Err("lockout_secs is 60 to 604800 (a week)".into());
        }
        if self.max_failed_per_source > 1000 {
            return Err("max_failed_per_source is 0 (off) to 1000".into());
        }
        if !(60..=86_400).contains(&self.source_window_secs) {
            return Err("source_window_secs is 60 to 86400 (a day)".into());
        }
        if !(60..=604_800).contains(&self.source_block_secs) {
            return Err("source_block_secs is 60 to 604800 (a week)".into());
        }
        Ok(())
    }
}

/// What a web sign-in lockout locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum LockoutKind {
    /// An account, after `max_failed_attempts` wrong passwords or codes.
    Account,
    /// A username that names no account, locked the same way.
    UnknownAccount,
    /// An address, after `max_failed_per_source` failures of any names.
    Source,
    /// A voicemail mailbox, after its policy's wrong PINs across calls
    /// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.3): the extension as the name,
    /// the calling numbers as the addresses.
    VoicemailPin,
    /// A user's hoteling PIN (`*88`), the same way (§2.8): the username as
    /// the name, the host phones as the addresses.
    HotelingPin,
}

impl LockoutKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::UnknownAccount => "unknown_account",
            Self::Source => "source",
            Self::VoicemailPin => "voicemail_pin",
            Self::HotelingPin => "hoteling_pin",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "account" => Some(Self::Account),
            "unknown_account" => Some(Self::UnknownAccount),
            "source" => Some(Self::Source),
            "voicemail_pin" => Some(Self::VoicemailPin),
            "hoteling_pin" => Some(Self::HotelingPin),
            _ => None,
        }
    }
}

/// A web sign-in lockout as it happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockoutRecord {
    pub kind: LockoutKind,
    pub tenant_id: Option<crate::TenantId>,
    pub user_id: Option<uuid::Uuid>,
    /// The name locked (accounts), else none.
    pub username: Option<String>,
    /// The addresses the failures came from, most recent last; for a source
    /// lockout, the one address.
    pub source_ips: Vec<String>,
    /// For a source lockout, the names it tried, most recent last.
    pub usernames: Vec<String>,
    pub attempts: u32,
    /// Unix seconds.
    pub locked_at: u64,
    /// None: until someone unlocks it (a PIN policy's `lockout_secs` of 0).
    pub locked_until: Option<u64>,
}

/// A lockout as kept, with who lifted it early.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedLockout {
    pub id: i64,
    pub record: LockoutRecord,
    pub unlocked_at: Option<u64>,
    pub unlocked_by: Option<String>,
    /// The site it happened at, for one shipped up its link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
}

/// An account's, a name's or an address's lockouts taken together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockoutSummary {
    pub kind: LockoutKind,
    pub tenant_id: Option<crate::TenantId>,
    /// The name (accounts) or the address (sources).
    pub subject: String,
    pub times: u64,
    pub last_locked_at: u64,
    /// Every address seen across them.
    pub source_ips: Vec<String>,
    /// For an address, every name it tried.
    pub usernames: Vec<String>,
}

/// The platform's sign-in security: one row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SignInSecuritySettings {
    pub sip: SipBlockSettings,
    pub web: WebLockoutSettings,
}

/// An allow or deny rule as kept: who made it and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRule {
    pub id: uuid::Uuid,
    pub rule: SourceRule,
    pub note: Option<String>,
    pub created_by: Option<String>,
    /// Unix seconds.
    pub created_at: u64,
    /// The service whose SIP port this is an access rule for (`sbc`,
    /// `call-manager`); none is a sign-in rule
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C9d2). An access rule's deny
    /// refuses the address at that port; its allow only admits it — it
    /// never exempts the address from blocking, and the nodes' sign-in
    /// checks never see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
}

/// The services an access rule may name (`StoredRule::service`).
pub const ACCESS_RULE_SERVICES: &[&str] = &["sbc", "call-manager"];

impl StoredRule {
    /// A sign-in rule: the nodes' blocking and exemptions go by it.
    pub fn is_sign_in(&self) -> bool {
        self.service.is_none()
    }
}

/// A block as the admin recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedBlock {
    pub id: i64,
    pub record: BlockRecord,
    pub site_id: Option<String>,
    /// Unix seconds, when someone lifted it early.
    pub unblocked_at: Option<u64>,
    pub unblocked_by: Option<String>,
}

/// Where the settings, rules and history are kept (Postgres).
#[async_trait::async_trait]
pub trait SignInSecurityStore: Send + Sync {
    async fn get_sign_in_security(&self) -> anyhow::Result<Option<SignInSecuritySettings>>;
    async fn put_sign_in_security(
        &self,
        settings: &SignInSecuritySettings,
        by: Option<&str>,
    ) -> anyhow::Result<()>;

    async fn list_source_rules(&self) -> anyhow::Result<Vec<StoredRule>>;
    async fn put_source_rule(&self, rule: &StoredRule) -> anyhow::Result<()>;
    async fn delete_source_rule(&self, id: &uuid::Uuid) -> anyhow::Result<bool>;
    /// Add `rules` all or none (a node's access rules moved, C9d2).
    async fn add_source_rules(&self, rules: &[StoredRule]) -> anyhow::Result<()> {
        for rule in rules {
            self.put_source_rule(rule).await?;
        }
        Ok(())
    }

    /// Record a block from the stream, by its stream id: `false` when that
    /// entry was recorded already (by this admin or another).
    async fn record_block(
        &self,
        stream_id: &str,
        record: &BlockRecord,
        site_id: Option<&str>,
    ) -> anyhow::Result<bool>;
    /// The last stream id recorded, to read on from.
    async fn last_recorded_stream_id(&self) -> anyhow::Result<Option<String>>;
    /// Blocks newest first, optionally one source's, before `before_id`.
    async fn list_blocks(
        &self,
        source: Option<&str>,
        before_id: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<RecordedBlock>>;
    /// Mark a source's running blocks as lifted by `by`.
    async fn mark_unblocked(&self, source: &str, by: Option<&str>) -> anyhow::Result<u64>;
    /// How many blocks `list_blocks` would page through.
    async fn count_blocks(&self, source: Option<&str>) -> anyhow::Result<u64>;
    /// Forget blocks made before `before` (unix seconds).
    async fn sweep_blocks(&self, before: u64) -> anyhow::Result<u64>;

    /// Keep a web sign-in lockout; its id.
    async fn record_lockout(&self, record: &LockoutRecord) -> anyhow::Result<i64>;
    /// Lockouts newest first: of one kind, one name (any case) or one
    /// address, before `before_id`.
    async fn list_lockouts(
        &self,
        kind: Option<LockoutKind>,
        subject: Option<&str>,
        before_id: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<RecordedLockout>>;
    /// How many lockouts `list_lockouts` would page through.
    async fn count_lockouts(
        &self,
        kind: Option<LockoutKind>,
        subject: Option<&str>,
    ) -> anyhow::Result<u64>;
    /// Lockouts taken together by what was locked, most recently locked
    /// first, `offset` of them skipped.
    async fn lockout_summary(&self, offset: i64, limit: i64)
        -> anyhow::Result<Vec<LockoutSummary>>;
    /// How many entries `lockout_summary` has.
    async fn count_lockout_summary(&self) -> anyhow::Result<u64>;
    /// Mark an account's (by name and tenant) or an address's running
    /// lockouts lifted by `by`.
    async fn mark_lockout_lifted(
        &self,
        kind: LockoutKind,
        tenant_id: Option<&crate::TenantId>,
        subject: &str,
        by: Option<&str>,
    ) -> anyhow::Result<u64>;
    /// Forget lockouts made before `before` (unix seconds).
    async fn sweep_lockouts(&self, before: u64) -> anyhow::Result<u64>;

    /// Replace every sign-in rule with these (a site, from its cloud); the
    /// site's own access rules (`service` set) stand.
    async fn replace_source_rules(&self, rules: &[StoredRule]) -> anyhow::Result<()>;
    /// This deployment's own blocks recorded since `after` (a `ship_seq`),
    /// oldest first, with their stream ids: what a site's link ships up.
    async fn blocks_after(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<(i64, String, BlockRecord)>>;
    /// This deployment's own lockouts written or lifted since `after` (a
    /// `ship_seq`), oldest first: what a site's link ships up
    /// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7).
    async fn lockouts_after(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<(i64, RecordedLockout)>> {
        let _ = (after, limit);
        Ok(Vec::new())
    }
    /// Keep a site's lockout under its own id there, or bring a kept one
    /// up to date (lifted since).
    async fn record_site_lockout(
        &self,
        site_id: &str,
        lockout: &RecordedLockout,
    ) -> anyhow::Result<()> {
        let _ = (site_id, lockout);
        anyhow::bail!("lockouts are not kept here")
    }
}

/// What a site's link is told of the platform's sign-in security with each
/// heartbeat (`docs/SIGN_IN_SECURITY.md` S4): the settings and the rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInSecurityDown {
    pub settings: SignInSecuritySettings,
    pub rules: Vec<StoredRule>,
}
