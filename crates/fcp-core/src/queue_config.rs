//! Queue configuration record types for persistent queue CRUD management.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::time::SystemTime;
use uuid::Uuid;

/// Unique identifier for a queue configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QueueConfigId(String);

impl QueueConfigId {
    /// Create a new random queue config ID.
    pub fn new() -> Self {
        Self(format!("qcfg-{}", Uuid::new_v4()))
    }

    /// Create a queue config ID from a string.
    pub fn from_string(s: String) -> Self {
        Self(s)
    }
}

impl Default for QueueConfigId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for QueueConfigId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for QueueConfigId {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(Self(s.to_string()))
    }
}

/// A persistent queue configuration record stored in the database.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueConfigRecord {
    /// Unique identifier
    pub id: QueueConfigId,

    /// Tenant this queue belongs to
    pub tenant_id: crate::identifiers::TenantId,

    /// Human-readable queue name (e.g., "Sales", "Support")
    pub name: String,

    /// Queue extension number (e.g., "6000")
    pub extension: String,

    /// Distribution strategy (e.g., "round_robin", "longest_idle")
    pub strategy: String,

    /// Maximum time a caller can wait in the queue (seconds)
    pub max_wait_time_secs: i32,

    /// Maximum number of callers that can wait simultaneously
    pub max_queue_depth: i32,

    /// Where to send calls when the queue overflows
    pub overflow_destination: Option<String>,

    /// Music-on-hold class name
    pub moh_class: Option<String>,

    /// Whether to periodically announce the caller's position
    pub announce_position: bool,

    /// Interval between position announcements (seconds)
    pub announce_interval_secs: i32,

    /// Whether to return the caller to queue when agent doesn't answer
    pub retry_on_no_answer: bool,

    /// Static agent extensions that belong to this queue
    pub agents: Vec<String>,

    /// Queue priority (lower = higher priority)
    pub priority: i32,

    /// Skills required for this queue
    pub required_skills: Vec<String>,

    /// Enable automatic call recording
    pub record_calls: bool,

    /// Enable callback / virtual queueing
    pub callback_enabled: bool,

    /// IANA timezone name for schedule evaluation
    pub timezone: String,

    /// Whether the queue is enabled
    pub enabled: bool,

    /// The queue's hours (`docs/ENTERPRISE_CALLING.md` §3.5): outside them a
    /// caller goes to `closed_target`, or is told 480.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<crate::ScheduleId>,

    /// Where a caller goes when the queue's schedule is not open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_target: Option<crate::CallTarget>,

    /// A group whose members are the queue's agents besides `agents`
    /// (`docs/USERS.md` §5): any of them may log in to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_group_id: Option<crate::GroupId>,

    /// Everything else a queue does: the fields a file's queue always had
    /// and the table did not (`docs/CONFIGURATION_IN_DATABASE.md` C9b),
    /// kept in one column.
    #[serde(default)]
    pub options: QueueOptions,

    /// Created timestamp
    pub created_at: SystemTime,

    /// Last modified timestamp
    pub updated_at: SystemTime,
}

impl QueueConfigRecord {
    /// Create a new queue config record with defaults.
    pub fn new(name: String, extension: String, tenant_id: crate::identifiers::TenantId) -> Self {
        let now = SystemTime::now();
        Self {
            id: QueueConfigId::new(),
            tenant_id,
            name,
            extension,
            strategy: "round_robin".to_string(),
            max_wait_time_secs: 300,
            max_queue_depth: 50,
            overflow_destination: None,
            moh_class: None,
            announce_position: true,
            announce_interval_secs: 30,
            retry_on_no_answer: true,
            agents: vec![],
            priority: 0,
            required_skills: vec![],
            record_calls: false,
            callback_enabled: false,
            timezone: "UTC".to_string(),
            enabled: true,
            schedule_id: None,
            closed_target: None,
            agent_group_id: None,
            options: QueueOptions::default(),
            created_at: now,
            updated_at: now,
        }
    }
}

/// One weekly window a queue is open in, by its own `timezone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct QueueHours {
    /// Days of the week, 0 = Monday … 6 = Sunday.
    pub days: Vec<u8>,
    /// `HH:MM`, 24-hour.
    pub opens: String,
    /// `HH:MM`, 24-hour.
    pub closes: String,
}

/// What a queue does beyond its name, number, strategy and agents: the
/// fields a node's `[queue.queues.*]` always had, kept with the queue in
/// the table since C9b (`docs/CONFIGURATION_IN_DATABASE.md`). Every field
/// has the file's default, so `{}` is a queue as it always ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default, deny_unknown_fields)]
pub struct QueueOptions {
    /// What the queue is called on screens and in announcements; unset,
    /// its name.
    pub display_name: Option<String>,
    /// Where an overflowing caller is sent, tried in order after
    /// `overflow_destination` (`queue:<name>`, `voicemail:<box>`, an
    /// extension or a SIP URI).
    pub overflow_destinations: Vec<String>,
    /// Announce the estimated wait with the position.
    pub announce_eta: bool,
    /// Each static agent's skills, by extension.
    pub agent_skills: BTreeMap<String, Vec<String>>,
    /// A digit a waiting caller presses to leave, and where it takes them.
    pub dtmf_exit_options: BTreeMap<String, String>,
    /// The digit that asks for a callback, with `callback_enabled`.
    pub callback_digit: Option<String>,
    /// Callback attempts before giving up; 0 is no limit.
    pub callback_max_attempts: u32,
    /// Seconds between callback attempts.
    pub callback_retry_delay_secs: u32,
    /// An agent's priority in this queue, by agent (lower first).
    pub agent_priorities: BTreeMap<String, u32>,
    /// An agent's weight for the `weighted` strategy, by agent.
    pub agent_weights: BTreeMap<String, u32>,
    /// Seconds after which a waiting call's priority rises by one; 0 never.
    pub priority_escalation_secs: u32,
    /// The weekly windows the queue is open in, by `timezone`; empty is
    /// always (a tenant's `schedule_id` is checked before the queue).
    pub hours: Vec<QueueHours>,
    /// Where a caller goes outside `hours`; unset, the overflow.
    pub closed_destination: Option<String>,
    /// A prompt file played as a caller enters, under the node's
    /// `[queue] queue_audio_dir`.
    pub entry_prompt: Option<String>,
    /// A prompt file played to the caller when an agent answers.
    pub connect_prompt: Option<String>,
    /// `wav` or `opus`, with `record_calls`.
    pub recording_format: String,
    /// The service level, in per cent, under which a warning is raised; 0
    /// raises none.
    pub sla_warning_threshold_pct: f64,
    /// The announcements' language (`en` when unset or missing).
    pub announcement_language: Option<String>,
    /// Dial out for the queue's agents (a progressive or predictive
    /// campaign).
    pub campaign_enabled: bool,
    /// Calls placed per available agent: 1 progressive, more predictive.
    pub campaign_dial_ratio: f64,
    /// Seconds an answered campaign call waits for an agent.
    pub campaign_abandon_timeout_secs: u32,
}

impl Default for QueueOptions {
    fn default() -> Self {
        Self {
            display_name: None,
            overflow_destinations: Vec::new(),
            announce_eta: false,
            agent_skills: BTreeMap::new(),
            dtmf_exit_options: BTreeMap::new(),
            callback_digit: None,
            callback_max_attempts: 3,
            callback_retry_delay_secs: 60,
            agent_priorities: BTreeMap::new(),
            agent_weights: BTreeMap::new(),
            priority_escalation_secs: 0,
            hours: Vec::new(),
            closed_destination: None,
            entry_prompt: None,
            connect_prompt: None,
            recording_format: "wav".to_string(),
            sla_warning_threshold_pct: 0.0,
            announcement_language: None,
            campaign_enabled: false,
            campaign_dial_ratio: 1.0,
            campaign_abandon_timeout_secs: 30,
        }
    }
}

impl QueueOptions {
    /// What is wrong with these options, if anything: each problem a line.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let hhmm = |t: &str| {
            let mut parts = t.split(':');
            matches!(
                (parts.next().map(str::parse::<u8>), parts.next().map(str::parse::<u8>), parts.next()),
                (Some(Ok(h)), Some(Ok(m)), None) if h < 24 && m < 60
            ) && t.len() == 5
        };
        for (i, h) in self.hours.iter().enumerate() {
            if h.days.is_empty() || h.days.iter().any(|d| *d > 6) {
                out.push(format!("hours[{i}]: days are 0 (Monday) to 6 (Sunday)"));
            }
            if !hhmm(&h.opens) || !hhmm(&h.closes) {
                out.push(format!("hours[{i}]: times are HH:MM"));
            }
        }
        let digit = |d: &str| {
            d.len() == 1
                && d.chars()
                    .all(|c| c.is_ascii_digit() || c == '*' || c == '#')
        };
        for (key, to) in &self.dtmf_exit_options {
            if !digit(key) {
                out.push(format!(
                    "dtmf_exit_options: {key:?} is not one key (0-9, * or #)"
                ));
            }
            if to.trim().is_empty() {
                out.push(format!("dtmf_exit_options: {key:?} goes nowhere"));
            }
        }
        if let Some(d) = &self.callback_digit {
            if !digit(d) {
                out.push(format!(
                    "callback_digit: {d:?} is not one key (0-9, * or #)"
                ));
            } else if self.dtmf_exit_options.contains_key(d) {
                out.push(format!("callback_digit: {d:?} is also an exit"));
            }
        }
        if !matches!(self.recording_format.as_str(), "wav" | "opus") {
            out.push(format!(
                "recording_format: {:?} is not wav or opus",
                self.recording_format
            ));
        }
        if !(0.0..=100.0).contains(&self.sla_warning_threshold_pct) {
            out.push("sla_warning_threshold_pct: from 0 to 100".to_string());
        }
        if !(1.0..=10.0).contains(&self.campaign_dial_ratio) {
            out.push("campaign_dial_ratio: from 1 (progressive) to 10".to_string());
        }
        if self
            .overflow_destinations
            .iter()
            .any(|d| d.trim().is_empty())
        {
            out.push("overflow_destinations: an empty destination".to_string());
        }
        out
    }
}
