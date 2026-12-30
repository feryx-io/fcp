//! What the SBC records to SIPREC (RFC 7866), and when: its policy and
//! selective rules over the platform's servers and its file's
//! (`docs/SIPREC.md` S3). The recording itself is `fcp_sip::recording`'s,
//! as on a call manager: the call's two legs forked at the relay, each
//! leg's packets as they arrived, labelled streams and RFC 7865 metadata,
//! hold, transfers, failover, `required` and SRTP over TLS.

use dashmap::DashMap;
use fcp_core::CallId;
use fcp_events::CallDirection;
use fcp_sbc_core::siprec::{
    RecordingPolicy, RecordingServer, SelectiveRecordingRule, SiprecConfig,
};
use fcp_sip::recording::{CallRecorder, Destinations, RecordingError, RecordingPath};
use regex::Regex;
use std::sync::{Arc, OnceLock};
use tracing::{debug, info, warn};

/// A pre-compiled selective recording rule ready for matching.
pub(crate) struct CompiledRecordingRule {
    #[allow(dead_code)]
    name: String,
    caller_regex: Option<Regex>,
    callee_regex: Option<Regex>,
    trunk_names: Option<Vec<String>>,
    direction: Option<CallDirection>,
}

/// The servers calls are recorded to and the rules that select them, as
/// this SBC runs them (`docs/CONFIGURATION_IN_DATABASE.md` C9d3): the
/// platform's `siprec` rows and, of the file's, those of names no row has —
/// the file's until they move, none after. Replaced whole when the rows
/// change, shared by the SIPREC recorder and local capture.
pub struct Targets {
    /// The settings as they are now: the policy, and the file's servers
    /// and rules (`docs/LIVE_SETTINGS.md` L4).
    config: std::sync::RwLock<SiprecConfig>,
    /// The platform's rows as last read, to merge again on a change.
    stored: std::sync::RwLock<Vec<fcp_core::siprec::StoredSiprec>>,
    current: std::sync::RwLock<Arc<Compiled>>,
}

struct Compiled {
    servers: Vec<RecordingServer>,
    rules: Vec<SelectiveRecordingRule>,
    compiled: Vec<CompiledRecordingRule>,
}

impl Compiled {
    fn new(config: &SiprecConfig) -> Self {
        Self {
            servers: config.servers.clone(),
            rules: config.rules.clone(),
            compiled: compile_rules(&config.rules),
        }
    }
}

impl Targets {
    /// The file's servers and rules alone, until the rows are read.
    pub fn new(config: SiprecConfig) -> Self {
        let current = Arc::new(Compiled::new(&config));
        Self {
            config: std::sync::RwLock::new(config),
            stored: std::sync::RwLock::new(Vec::new()),
            current: std::sync::RwLock::new(current),
        }
    }

    fn config(&self) -> SiprecConfig {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Take `[core.siprec]` as it is now: the policy at once, the file's
    /// servers and rules merged again with the platform's rows.
    pub fn set_config(&self, config: SiprecConfig) {
        let stored = self
            .stored
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (servers, rules) = fcp_core::siprec::split(&stored);
        let merged = config.with_stored(&servers, &rules);
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = config;
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(Compiled::new(&merged));
    }

    fn current(&self) -> Arc<Compiled> {
        Arc::clone(&self.current.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Take the platform's rows as read; `true` when what runs changed.
    pub fn set_stored(&self, rows: &[fcp_core::siprec::StoredSiprec]) -> bool {
        *self.stored.write().unwrap_or_else(|e| e.into_inner()) = rows.to_vec();
        let (servers, rules) = fcp_core::siprec::split(rows);
        let merged = self.config().with_stored(&servers, &rules);
        let mut held = self.current.write().unwrap_or_else(|e| e.into_inner());
        if held.servers == merged.servers && held.rules == merged.rules {
            return false;
        }
        *held = Arc::new(Compiled::new(&merged));
        true
    }

    /// The policy as it is now.
    pub fn policy(&self) -> RecordingPolicy {
        self.config.read().unwrap_or_else(|e| e.into_inner()).policy
    }

    /// Whether a call is to be recorded: every call under `All`, one an
    /// enabled rule matches under `Selective`.
    pub fn should_record(
        &self,
        from: &str,
        to: &str,
        direction: &CallDirection,
        trunk_name: Option<&str>,
    ) -> bool {
        match self.policy() {
            RecordingPolicy::None => false,
            RecordingPolicy::All => true,
            RecordingPolicy::Selective => self
                .current()
                .compiled
                .iter()
                .any(|rule| rule_matches(rule, from, to, direction, trunk_name)),
        }
    }

    /// Every server as this SBC runs them: the platform's rows and its
    /// file's of other names.
    pub fn servers(&self) -> Vec<RecordingServer> {
        self.current().servers.clone()
    }

    /// The enabled server of the lowest priority.
    pub fn select_server(&self) -> Option<RecordingServer> {
        self.current()
            .servers
            .iter()
            .filter(|s| s.enabled)
            .min_by_key(|s| s.priority)
            .cloned()
    }

    /// The servers and rules as this SBC runs them, for its admin API.
    pub fn view(&self) -> serde_json::Value {
        let current = self.current();
        serde_json::json!({
            "policy": format!("{:?}", self.policy()),
            "servers": current.servers,
            "rules": current.rules,
        })
    }
}

/// The enabled rules, their patterns compiled; a pattern that does not
/// compile is left out of its rule (logged), as before.
fn compile_rules(rules: &[SelectiveRecordingRule]) -> Vec<CompiledRecordingRule> {
    rules
        .iter()
        .filter(|r| r.enabled)
        .map(|r| {
            let caller_regex = r.caller_pattern.as_ref().and_then(|p| {
                Regex::new(p)
                    .map_err(|e| warn!(rule = %r.name, pattern = %p, error = %e, "invalid caller_pattern regex"))
                    .ok()
            });
            let callee_regex = r.callee_pattern.as_ref().and_then(|p| {
                Regex::new(p)
                    .map_err(|e| warn!(rule = %r.name, pattern = %p, error = %e, "invalid callee_pattern regex"))
                    .ok()
            });
            let direction = r.direction.as_deref().and_then(|d| match d {
                "inbound" => Some(CallDirection::Inbound),
                "outbound" => Some(CallDirection::Outbound),
                _ => {
                    warn!(rule = %r.name, direction = %d, "invalid direction in recording rule");
                    None
                }
            });
            CompiledRecordingRule {
                name: r.name.clone(),
                caller_regex,
                callee_regex,
                trunk_names: r.trunk_names.clone(),
                direction,
            }
        })
        .collect()
}

/// Records the calls the policy picks to SIPREC, through the SIP handler's
/// recorder.
pub struct SiprecRecorder {
    targets: Arc<Targets>,
    /// The handler's recorder, once the handler is made (the hooks are
    /// made before it).
    recorder: OnceLock<Arc<CallRecorder>>,
    /// The calls the policy picked when they started, to record once
    /// answered.
    picked: DashMap<CallId, ()>,
}

impl SiprecRecorder {
    /// Under the policy `None` it records nothing; the policy is live
    /// (`docs/LIVE_SETTINGS.md` L4). The servers may come later (the
    /// platform's rows, C9d3): a call answered while there is none is
    /// logged and not recorded.
    pub fn new(targets: Arc<Targets>) -> Self {
        if targets.policy() != RecordingPolicy::None && targets.select_server().is_none() {
            warn!("SIPREC policy set but no enabled recording server yet: calls are not recorded until one is (System › SIPREC)");
        }
        Self {
            targets,
            recorder: OnceLock::new(),
            picked: DashMap::new(),
        }
    }

    /// Record through `recorder`, to the servers this SBC runs.
    pub fn attach(&self, recorder: Arc<CallRecorder>) {
        let targets = Arc::clone(&self.targets);
        recorder.set_siprec_servers(Arc::new(move || targets.servers()));
        let _ = self.recorder.set(recorder);
    }

    /// Check whether a call should be recorded based on the configured policy.
    pub fn should_record(
        &self,
        from: &str,
        to: &str,
        direction: &CallDirection,
        trunk_name: Option<&str>,
    ) -> bool {
        self.targets.should_record(from, to, direction, trunk_name)
    }

    /// A call started: kept to be recorded once answered when the policy
    /// picks it (under `Selective`, when an enabled rule matches).
    pub fn on_call_initiated(
        &self,
        call_id: &CallId,
        from: &str,
        to: &str,
        direction: &CallDirection,
        trunk_name: Option<&str>,
    ) {
        if self.should_record(from, to, direction, trunk_name) {
            self.picked.insert(*call_id, ());
        }
    }

    /// A picked call was answered: record it to SIPREC. A failure is
    /// logged; a server marked `required` that no server replaces ends the
    /// call, as on any node.
    pub async fn start_recording(&self, call_id: &CallId) {
        if self.picked.remove(call_id).is_none() {
            return;
        }
        let Some(recorder) = self.recorder.get() else {
            warn!(call_id = %call_id, "No recorder yet: the call is not recorded");
            return;
        };
        let b2bua_call = fcp_sip::CallId::from_uuid(*call_id.as_uuid());
        let to_siprec = Destinations {
            file: false,
            siprec: true,
        };
        match recorder
            .start_to(
                &b2bua_call,
                fcp_core::recording::CallRecordingSource::Platform,
                RecordingPath::wav(),
                Some(to_siprec),
            )
            .await
        {
            Ok(started) => {
                info!(call_id = %call_id, siprec = ?started.siprec, "The SBC records the call to SIPREC")
            }
            Err(RecordingError::AlreadyRecording) => {
                debug!(call_id = %call_id, "The call is already recorded")
            }
            Err(e) => warn!(call_id = %call_id, error = %e, "The call was not recorded to SIPREC"),
        }
    }

    /// Forget a call that ended before it was answered.
    pub fn cleanup_pending(&self, call_id: &CallId) {
        self.picked.remove(call_id);
    }
}

/// Check whether a compiled recording rule matches the given call parameters.
///
/// All non-`None` fields must match (AND logic). Fields that are `None` are
/// treated as wildcards (always match).
pub(crate) fn rule_matches(
    rule: &CompiledRecordingRule,
    from: &str,
    to: &str,
    direction: &CallDirection,
    trunk_name: Option<&str>,
) -> bool {
    // Direction filter
    if let Some(ref rule_dir) = rule.direction {
        if rule_dir != direction {
            return false;
        }
    }
    // Trunk name filter
    if let Some(ref names) = rule.trunk_names {
        match trunk_name {
            Some(tn) => {
                if !names.iter().any(|n| n == tn) {
                    return false;
                }
            }
            None => return false, // rule requires a trunk but call has none
        }
    }
    // Caller pattern
    if let Some(ref re) = rule.caller_regex {
        if !re.is_match(from) {
            return false;
        }
    }
    // Callee pattern
    if let Some(ref re) = rule.callee_regex {
        if !re.is_match(to) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcp_sbc_core::siprec::{RecordingPolicy, RecordingServer, SiprecConfig};

    fn make_config(policy: RecordingPolicy) -> SiprecConfig {
        SiprecConfig {
            policy,
            servers: vec![
                RecordingServer {
                    name: "recorder-primary".into(),
                    uri: "sip:recorder@primary.example.com".into(),
                    enabled: true,
                    priority: 10,
                    required: false,
                    srtp: Default::default(),
                    offered: false,
                    auth: None,
                },
                RecordingServer {
                    name: "recorder-backup".into(),
                    uri: "sip:recorder@backup.example.com".into(),
                    enabled: true,
                    priority: 20,
                    required: false,
                    srtp: Default::default(),
                    offered: false,
                    auth: None,
                },
            ],
            rules: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn test_select_server_lowest_priority() {
        let config = make_config(RecordingPolicy::All);
        let server = Targets::new(config.clone()).select_server().unwrap();
        assert_eq!(server.priority, 10);
        assert_eq!(server.name, "recorder-primary");
    }

    #[test]
    fn test_select_server_skips_disabled() {
        let config = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![
                RecordingServer {
                    name: "disabled".into(),
                    uri: "sip:recorder@disabled.example.com".into(),
                    enabled: false,
                    priority: 1,
                    required: false,
                    srtp: Default::default(),
                    offered: false,
                    auth: None,
                },
                RecordingServer {
                    name: "enabled".into(),
                    uri: "sip:recorder@enabled.example.com".into(),
                    enabled: true,
                    priority: 10,
                    required: false,
                    srtp: Default::default(),
                    offered: false,
                    auth: None,
                },
            ],
            rules: vec![],
            ..Default::default()
        };
        let server = Targets::new(config.clone()).select_server().unwrap();
        assert_eq!(server.name, "enabled");
    }

    #[test]
    fn test_select_server_none_available() {
        let config = SiprecConfig {
            policy: RecordingPolicy::All,
            servers: vec![RecordingServer {
                name: "disabled".into(),
                uri: "sip:recorder@example.com".into(),
                enabled: false,
                priority: 1,
                required: false,
                srtp: Default::default(),
                offered: false,
                auth: None,
            }],
            rules: vec![],
            ..Default::default()
        };
        // The servers may come from the platform's rows later (C9d3); none
        // is chosen until then, though the list still names the disabled.
        let targets = Targets::new(config);
        assert!(targets.select_server().is_none());
        assert_eq!(targets.servers().len(), 1);
    }

    #[test]
    fn the_rows_replace_the_files_of_their_names_and_rules_recompile() {
        use fcp_core::siprec::{SiprecEntry, StoredSiprec};
        let mut config = make_config(RecordingPolicy::Selective);
        config.rules = vec![SelectiveRecordingRule {
            name: "file".into(),
            enabled: true,
            caller_pattern: Some("^sip:1".into()),
            callee_pattern: None,
            trunk_names: None,
            direction: None,
        }];
        let targets = Targets::new(config);
        let inbound = CallDirection::Inbound;
        assert!(targets.should_record("sip:100@x", "sip:b@x", &inbound, None));
        assert!(!targets.should_record("sip:200@x", "sip:b@x", &inbound, None));
        let rows = vec![
            StoredSiprec::new(SiprecEntry::Server(RecordingServer {
                name: "stored".into(),
                uri: "sip:stored@example.com".into(),
                enabled: true,
                priority: 0,
                required: false,
                srtp: Default::default(),
                offered: false,
                auth: None,
            })),
            StoredSiprec::new(SiprecEntry::Rule(SelectiveRecordingRule {
                name: "file".into(),
                enabled: true,
                caller_pattern: Some("^sip:2".into()),
                callee_pattern: None,
                trunk_names: None,
                direction: None,
            })),
        ];
        assert!(targets.set_stored(&rows));
        assert!(!targets.set_stored(&rows), "the same rows change nothing");
        assert!(targets.should_record("sip:200@x", "sip:b@x", &inbound, None));
        assert!(!targets.should_record("sip:100@x", "sip:b@x", &inbound, None));
        assert_eq!(targets.select_server().unwrap().name, "stored");
    }

    fn make_rule(
        caller: Option<&str>,
        callee: Option<&str>,
        trunks: Option<Vec<&str>>,
        direction: Option<CallDirection>,
    ) -> CompiledRecordingRule {
        CompiledRecordingRule {
            name: "test-rule".into(),
            caller_regex: caller.map(|p| Regex::new(p).unwrap()),
            callee_regex: callee.map(|p| Regex::new(p).unwrap()),
            trunk_names: trunks.map(|v| v.into_iter().map(|s| s.to_string()).collect()),
            direction,
        }
    }

    #[test]
    fn test_rule_matches_all_wildcards() {
        let rule = make_rule(None, None, None, None);
        assert!(rule_matches(
            &rule,
            "sip:alice@example.com",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            Some("trunk-1"),
        ));
    }

    #[test]
    fn test_rule_matches_direction() {
        let rule = make_rule(None, None, None, Some(CallDirection::Inbound));
        assert!(rule_matches(
            &rule,
            "sip:alice@example.com",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            None,
        ));
        assert!(!rule_matches(
            &rule,
            "sip:alice@example.com",
            "sip:bob@example.com",
            &CallDirection::Outbound,
            None,
        ));
    }

    #[test]
    fn test_rule_matches_trunk() {
        let rule = make_rule(None, None, Some(vec!["carrier-a", "carrier-b"]), None);
        assert!(rule_matches(
            &rule,
            "sip:a@x.com",
            "sip:b@y.com",
            &CallDirection::Inbound,
            Some("carrier-a"),
        ));
        assert!(!rule_matches(
            &rule,
            "sip:a@x.com",
            "sip:b@y.com",
            &CallDirection::Inbound,
            Some("carrier-c"),
        ));
        // No trunk name when rule requires one
        assert!(!rule_matches(
            &rule,
            "sip:a@x.com",
            "sip:b@y.com",
            &CallDirection::Inbound,
            None,
        ));
    }

    #[test]
    fn test_rule_matches_caller_pattern() {
        let rule = make_rule(Some(r"^\+1"), None, None, None);
        assert!(rule_matches(
            &rule,
            "+15551234567",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            None,
        ));
        assert!(!rule_matches(
            &rule,
            "+442071234567",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            None,
        ));
    }

    #[test]
    fn test_rule_matches_callee_pattern() {
        let rule = make_rule(None, Some(r"@sales\."), None, None);
        assert!(rule_matches(
            &rule,
            "sip:alice@example.com",
            "sip:bob@sales.example.com",
            &CallDirection::Inbound,
            None,
        ));
        assert!(!rule_matches(
            &rule,
            "sip:alice@example.com",
            "sip:bob@support.example.com",
            &CallDirection::Inbound,
            None,
        ));
    }

    #[test]
    fn test_rule_matches_combined_filters() {
        let rule = make_rule(
            Some(r"^\+1"),
            None,
            Some(vec!["carrier-a"]),
            Some(CallDirection::Inbound),
        );
        // All match
        assert!(rule_matches(
            &rule,
            "+15551234567",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            Some("carrier-a"),
        ));
        // Wrong direction
        assert!(!rule_matches(
            &rule,
            "+15551234567",
            "sip:bob@example.com",
            &CallDirection::Outbound,
            Some("carrier-a"),
        ));
        // Wrong trunk
        assert!(!rule_matches(
            &rule,
            "+15551234567",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            Some("carrier-b"),
        ));
        // Wrong caller pattern
        assert!(!rule_matches(
            &rule,
            "+442071234567",
            "sip:bob@example.com",
            &CallDirection::Inbound,
            Some("carrier-a"),
        ));
    }
}
