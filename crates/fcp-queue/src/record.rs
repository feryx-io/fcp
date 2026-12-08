//! A queue as the `queue_configs` table keeps it ([`QueueConfigRecord`])
//! and as a node runs it ([`QueueConfig`]), both ways: a stored queue is
//! run, and a node's `[queue.queues.*]` is moved to the table at its first
//! start (`docs/CONFIGURATION_IN_DATABASE.md` C9b). The two say the same,
//! so a queue moved and read back runs as the file's did.

use crate::config::{DistributionStrategy, QueueConfig, ScheduleEntry};
use fcp_core::{QueueConfigRecord, QueueHours, QueueOptions, TenantId};

/// A strategy as the table writes it.
pub fn strategy_name(strategy: DistributionStrategy) -> &'static str {
    match strategy {
        DistributionStrategy::RoundRobin => "round_robin",
        DistributionStrategy::LongestIdle => "longest_idle",
        DistributionStrategy::FewestCalls => "fewest_calls",
        DistributionStrategy::Random => "random",
        DistributionStrategy::Linear => "linear",
        DistributionStrategy::SkillsBased => "skills_based",
        DistributionStrategy::Weighted => "weighted",
    }
}

/// A strategy the table names; any other is round robin.
pub fn parse_strategy(strategy: &str) -> DistributionStrategy {
    match strategy.trim().to_ascii_lowercase().as_str() {
        "longest_idle" => DistributionStrategy::LongestIdle,
        "fewest_calls" => DistributionStrategy::FewestCalls,
        "random" => DistributionStrategy::Random,
        "linear" => DistributionStrategy::Linear,
        "skills_based" => DistributionStrategy::SkillsBased,
        "weighted" => DistributionStrategy::Weighted,
        _ => DistributionStrategy::RoundRobin,
    }
}

fn clamp(v: i32) -> u32 {
    v.max(0) as u32
}

impl QueueConfig {
    /// The queue a stored record runs as.
    pub fn from_record(record: &QueueConfigRecord) -> Self {
        let o = &record.options;
        QueueConfig {
            name: o
                .display_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| record.name.clone()),
            extension: record.extension.clone(),
            strategy: parse_strategy(&record.strategy),
            max_wait_time_secs: clamp(record.max_wait_time_secs),
            max_queue_depth: record.max_queue_depth.max(0) as usize,
            overflow_destination: record.overflow_destination.clone(),
            overflow_destinations: o.overflow_destinations.clone(),
            moh_class: record.moh_class.clone(),
            announce_position: record.announce_position,
            announce_interval_secs: clamp(record.announce_interval_secs),
            announce_eta: o.announce_eta,
            retry_on_no_answer: record.retry_on_no_answer,
            agents: record.agents.clone(),
            agent_group_id: record.agent_group_id.map(|id| id.to_string()),
            priority: clamp(record.priority),
            required_skills: record.required_skills.clone(),
            agent_skills: o.agent_skills.clone().into_iter().collect(),
            dtmf_exit_options: o.dtmf_exit_options.clone().into_iter().collect(),
            callback_enabled: record.callback_enabled,
            callback_digit: o.callback_digit.clone(),
            agent_priorities: o.agent_priorities.clone().into_iter().collect(),
            agent_weights: o.agent_weights.clone().into_iter().collect(),
            priority_escalation_secs: o.priority_escalation_secs,
            schedule: o
                .hours
                .iter()
                .map(|h| ScheduleEntry {
                    days: h.days.clone(),
                    start_time: h.opens.clone(),
                    end_time: h.closes.clone(),
                })
                .collect(),
            closed_destination: o.closed_destination.clone(),
            timezone: if record.timezone.trim().is_empty() {
                "UTC".to_string()
            } else {
                record.timezone.clone()
            },
            entry_prompt: o.entry_prompt.clone(),
            connect_prompt: o.connect_prompt.clone(),
            record_calls: record.record_calls,
            recording_format: o.recording_format.clone(),
            callback_max_attempts: o.callback_max_attempts,
            callback_retry_delay_secs: o.callback_retry_delay_secs,
            sla_warning_threshold_pct: o.sla_warning_threshold_pct,
            announcement_language: o.announcement_language.clone(),
            campaign_enabled: o.campaign_enabled,
            campaign_dial_ratio: o.campaign_dial_ratio as f32,
            campaign_abandon_timeout_secs: o.campaign_abandon_timeout_secs,
        }
    }

    /// This queue, kept in the file under `name`, as a record of `tenant`:
    /// its name is the file's key (what `queue:<name>`, agents' log-ins and
    /// statistics name it by), its `name` the display name.
    pub fn to_record(&self, name: &str, tenant: TenantId) -> QueueConfigRecord {
        let mut record = QueueConfigRecord::new(name.to_string(), self.extension.clone(), tenant);
        record.strategy = strategy_name(self.strategy).to_string();
        record.max_wait_time_secs = self.max_wait_time_secs.min(i32::MAX as u32) as i32;
        record.max_queue_depth = self.max_queue_depth.min(i32::MAX as usize) as i32;
        record.overflow_destination = self.overflow_destination.clone();
        record.moh_class = self.moh_class.clone();
        record.announce_position = self.announce_position;
        record.announce_interval_secs = self.announce_interval_secs.min(i32::MAX as u32) as i32;
        record.retry_on_no_answer = self.retry_on_no_answer;
        record.agents = self.agents.clone();
        record.agent_group_id = self
            .agent_group_id
            .as_deref()
            .and_then(|id| id.parse().ok());
        record.priority = self.priority.min(i32::MAX as u32) as i32;
        record.required_skills = self.required_skills.clone();
        record.record_calls = self.record_calls;
        record.callback_enabled = self.callback_enabled;
        record.timezone = self.timezone.clone();
        record.options = QueueOptions {
            display_name: (self.name != name && !self.name.trim().is_empty())
                .then(|| self.name.clone()),
            overflow_destinations: self.overflow_destinations.clone(),
            announce_eta: self.announce_eta,
            agent_skills: self.agent_skills.clone().into_iter().collect(),
            dtmf_exit_options: self.dtmf_exit_options.clone().into_iter().collect(),
            callback_digit: self.callback_digit.clone(),
            callback_max_attempts: self.callback_max_attempts,
            callback_retry_delay_secs: self.callback_retry_delay_secs,
            agent_priorities: self.agent_priorities.clone().into_iter().collect(),
            agent_weights: self.agent_weights.clone().into_iter().collect(),
            priority_escalation_secs: self.priority_escalation_secs,
            hours: self
                .schedule
                .iter()
                .map(|e| QueueHours {
                    days: e.days.clone(),
                    opens: e.start_time.clone(),
                    closes: e.end_time.clone(),
                })
                .collect(),
            closed_destination: self.closed_destination.clone(),
            entry_prompt: self.entry_prompt.clone(),
            connect_prompt: self.connect_prompt.clone(),
            recording_format: self.recording_format.clone(),
            sla_warning_threshold_pct: self.sla_warning_threshold_pct,
            announcement_language: self.announcement_language.clone(),
            campaign_enabled: self.campaign_enabled,
            campaign_dial_ratio: f64::from(self.campaign_dial_ratio),
            campaign_abandon_timeout_secs: self.campaign_abandon_timeout_secs,
        };
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_queue_moved_and_read_back_runs_as_it_did() {
        let file: crate::QueueSystemConfig = toml::from_str(
            r#"
[queues.sales]
name = "Sales Line"
extension = "6000"
strategy = "weighted"
overflow_destination = "voicemail:6000"
overflow_destinations = ["queue:support", "sip:op@example.com"]
announce_eta = true
agents = ["100", "101"]
agent_weights = { "100" = 40, "101" = 20 }
agent_priorities = { "100" = 1 }
agent_skills = { "100" = ["spanish"] }
dtmf_exit_options = { "1" = "voicemail:6000" }
callback_enabled = true
callback_digit = "2"
priority_escalation_secs = 60
timezone = "America/New_York"
closed_destination = "voicemail:6000"
entry_prompt = "welcome.wav"
connect_prompt = "connect.wav"
record_calls = true
recording_format = "opus"
sla_warning_threshold_pct = 80.0
announcement_language = "es"
campaign_enabled = true
campaign_dial_ratio = 1.5
campaign_abandon_timeout_secs = 12

[[queues.sales.schedule]]
days = [0, 1, 2, 3, 4]
start_time = "09:00"
end_time = "17:00"
"#,
        )
        .unwrap();
        let queue = &file.queues["sales"];
        let record = queue.to_record("sales", TenantId::nil());
        assert_eq!(record.name, "sales");
        assert_eq!(record.options.display_name.as_deref(), Some("Sales Line"));
        assert!(
            record.options.problems().is_empty(),
            "{:?}",
            record.options.problems()
        );
        let back = QueueConfig::from_record(&record);
        assert_eq!(
            serde_json::to_value(&back).unwrap(),
            serde_json::to_value(queue).unwrap()
        );
        // Through the table's JSON too.
        let stored: QueueConfigRecord =
            serde_json::from_value(serde_json::to_value(&record).unwrap()).unwrap();
        assert_eq!(stored.options, record.options);
    }

    #[test]
    fn a_queue_as_the_table_always_kept_it_runs_as_it_did() {
        let record = QueueConfigRecord::new("support".into(), "6001".into(), TenantId::nil());
        let queue = QueueConfig::from_record(&record);
        assert_eq!(queue.name, "support");
        assert_eq!(queue.recording_format, "wav");
        assert_eq!(queue.callback_max_attempts, 3);
        assert_eq!(queue.campaign_abandon_timeout_secs, 30);
        assert!(queue.schedule.is_empty());
    }
}
