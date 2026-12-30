//! SIPREC recording servers and selective recording rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d3): where the SBC sends the calls
//! it records (RFC 7866) and, under a `Selective` policy, which calls those
//! are. The platform's: kept in the `siprec` table, read by every SBC. The
//! policy itself (`[core.siprec] policy`) stays each SBC's setting.
//!
//! The types were `fcp_sbc_core::siprec`'s, which re-exports them.

use crate::TenantId;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// A SIPREC recording server definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingServer {
    /// Server name (for display/logging).
    pub name: String,

    /// SIP URI of the recording server (e.g. "sip:recorder@example.com").
    pub uri: String,

    /// Whether this server is enabled.
    pub enabled: bool,

    /// Selection priority (lower = higher priority).
    pub priority: u32,

    /// A call recorded to SIPREC ends when no server takes it, if any
    /// enabled server says so (`docs/SIPREC.md` §7, Q5): fail closed, for
    /// a regulated tenant. Otherwise the call goes on unrecorded.
    #[serde(default)]
    pub required: bool,

    /// Whether the streams may be sent plain (`docs/SIPREC.md` §2.2): to a
    /// server reached over TLS they are SRTP either way.
    #[serde(default)]
    pub srtp: SiprecSrtp,

    /// A platform server offered to tenants: their calls may be recorded
    /// to it, after their own servers (`docs/SIPREC.md` §7, Q4). Off, only
    /// the SBC's policy records to it. Meaningless on a tenant's own server.
    #[serde(default)]
    pub offered: bool,

    /// The digest account the server challenges for (§2.3), its password
    /// sealed at rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<SiprecAuth>,
}

/// A recording server's digest account.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiprecAuth {
    pub username: String,
    /// Written, never shown. `None` once read from a store that keeps it
    /// apart, until opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl std::fmt::Debug for SiprecAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiprecAuth")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<sealed>"))
            .finish()
    }
}

/// SRTP to a recording server (`docs/SIPREC.md` §2.2, Q6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SiprecSrtp {
    /// SRTP with SDES keys over TLS (`sips:` or `;transport=tls`), plain
    /// RTP otherwise: keys are never named in the clear.
    #[default]
    Auto,
    /// Never plain: a server not reached over TLS is not sent the call.
    Required,
}

/// Whether `uri` is reached over TLS: `sips:`, or `;transport=tls`.
pub fn uri_is_tls(uri: &str) -> bool {
    let uri = uri.trim();
    if uri
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("sips:"))
    {
        return true;
    }
    uri.split(';')
        .skip(1)
        .filter_map(|p| p.split_once('='))
        .any(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transport")
                && v.trim().trim_end_matches('>').eq_ignore_ascii_case("tls")
        })
}

/// A selective recording rule that matches calls by caller/callee pattern,
/// trunk name, and/or call direction.
///
/// When policy is `Selective`, a call is recorded if it matches at least
/// one enabled rule. All non-`None` fields must match (AND logic within
/// a rule); any rule matching is sufficient (OR logic across rules).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectiveRecordingRule {
    /// Rule name (for display/logging).
    pub name: String,

    /// Whether this rule is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Regex pattern matched against the caller URI (From).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_pattern: Option<String>,

    /// Regex pattern matched against the callee URI (To).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee_pattern: Option<String>,

    /// Trunk names that this rule applies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk_names: Option<Vec<String>>,

    /// Call direction filter: "inbound" or "outbound".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

fn default_true() -> bool {
    true
}

fn crlf(s: &str) -> bool {
    s.contains(['\r', '\n'])
}

impl RecordingServer {
    /// Check one server: a name, no CR/LF, a SIP URI.
    pub fn validate(&self, context: &str) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(format!("{context}: name must not be empty"));
        }
        if crlf(&self.name) || crlf(&self.uri) {
            return Err(format!("{context}: must not contain CR/LF characters"));
        }
        if !self.uri.starts_with("sip:") && !self.uri.starts_with("sips:") {
            return Err(format!(
                "{context}: uri must start with \"sip:\" or \"sips:\""
            ));
        }
        if let Some(auth) = &self.auth {
            if auth.username.trim().is_empty() {
                return Err(format!(
                    "{context}: the account's username must not be empty"
                ));
            }
            if crlf(&auth.username) || auth.password.as_deref().is_some_and(crlf) {
                return Err(format!(
                    "{context}: the account must not contain CR/LF characters"
                ));
            }
        }
        if self.srtp == SiprecSrtp::Required && !uri_is_tls(&self.uri) {
            return Err(format!(
                "{context}: srtp = required needs a server reached over TLS \
                 (\"sips:\" or \";transport=tls\")"
            ));
        }
        Ok(())
    }
}

impl SelectiveRecordingRule {
    /// Check one rule (what does not need a regex engine: the patterns are
    /// compiled by whoever keeps or runs it).
    pub fn validate(&self, context: &str) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(format!("{context}: name must not be empty"));
        }
        if crlf(&self.name) {
            return Err(format!("{context}: name must not contain CR/LF characters"));
        }
        if let Some(dir) = &self.direction {
            if dir != "inbound" && dir != "outbound" {
                return Err(format!(
                    "{context}: direction must be \"inbound\" or \"outbound\", got \"{dir}\""
                ));
            }
        }
        Ok(())
    }
}

/// What a row of the `siprec` table is: a server or a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SiprecEntry {
    Server(RecordingServer),
    Rule(SelectiveRecordingRule),
}

impl SiprecEntry {
    /// `server` or `rule`, as the table's `kind` column has it.
    pub fn kind(&self) -> &'static str {
        match self {
            SiprecEntry::Server(_) => "server",
            SiprecEntry::Rule(_) => "rule",
        }
    }

    pub fn name(&self) -> &str {
        match self {
            SiprecEntry::Server(s) => &s.name,
            SiprecEntry::Rule(r) => &r.name,
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            SiprecEntry::Server(s) => s.enabled,
            SiprecEntry::Rule(r) => r.enabled,
        }
    }

    /// A server's priority; 0 for a rule (rules have no order).
    pub fn priority(&self) -> u32 {
        match self {
            SiprecEntry::Server(s) => s.priority,
            SiprecEntry::Rule(_) => 0,
        }
    }
}

/// How one SIPREC session with one server went (`docs/SIPREC.md` §4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiprecSessionOutcome {
    /// Up: the server is being sent the call.
    #[default]
    Recording,
    /// Ended by the node: the call ended, or its recording was stopped.
    Ended,
    /// Ended by the server's BYE.
    ServerEnded,
    /// The server did not take the call.
    Failed,
}

impl SiprecSessionOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Ended => "ended",
            Self::ServerEnded => "server_ended",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "recording" => Some(Self::Recording),
            "ended" => Some(Self::Ended),
            "server_ended" => Some(Self::ServerEnded),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One SIPREC session of a call's recording, or one server's refusal of
/// it: a row per server tried (`siprec_sessions`). Its id is `srs-<uuid>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiprecSessionRecord {
    pub id: String,
    pub tenant_id: TenantId,
    /// The call, as its record names it (`call-…`).
    pub call_id: String,
    /// The file recorded beside it, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_id: Option<crate::RecordingId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub server_name: String,
    pub server_uri: String,
    /// The recording dialog's Call-ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sip_call_id: Option<String>,
    /// The RFC 7865 session id the metadata gave the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub outcome: SiprecSessionOutcome,
    /// Why it failed or ended, when not by the call's end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub started_at: SystemTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<SystemTime>,
    /// Packets forked to the server, both streams, counted at the end.
    #[serde(default)]
    pub packets: u64,
    /// The site the call was recorded at, on a row its link shipped up
    /// (`docs/SIPREC.md` §8, S5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<crate::SiteId>,
}

impl SiprecSessionRecord {
    /// A session (or an attempt) beginning now with `server`.
    pub fn new(tenant_id: TenantId, call_id: impl Into<String>, server: &RecordingServer) -> Self {
        Self {
            id: format!("srs-{}", uuid::Uuid::new_v4()),
            tenant_id,
            call_id: call_id.into(),
            recording_id: None,
            node_id: None,
            server_name: server.name.clone(),
            server_uri: server.uri.clone(),
            sip_call_id: None,
            session_id: None,
            outcome: SiprecSessionOutcome::Recording,
            reason: None,
            started_at: SystemTime::now(),
            ended_at: None,
            packets: 0,
            site_id: None,
        }
    }
}

/// What one node's OPTIONS to a recording server last found
/// (`docs/SIPREC.md` §4.2): sent once a minute by every node that records
/// to SIPREC, and on a test.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiprecServerProbe {
    pub node_id: String,
    pub server_uri: String,
    /// It answered, with any status.
    pub up: bool,
    /// The status it answered with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    /// Why it is down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub checked_at: SystemTime,
    /// When it last went up or down, as this node saw it.
    pub since: SystemTime,
}

/// Which SIPREC sessions to list, newest first.
#[derive(Debug, Clone, Default)]
pub struct SiprecSessionFilter {
    /// One tenant's; every tenant's when `None` (a platform administrator).
    pub tenant_id: Option<TenantId>,
    pub call_id: Option<String>,
    pub server_uri: Option<String>,
    pub outcome: Option<SiprecSessionOutcome>,
    pub limit: usize,
    pub offset: usize,
}

/// A row of the `siprec` table: a server or a rule, and its id and times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSiprec {
    /// `srec-<uuid>`.
    pub id: String,
    /// A tenant's own server (`docs/SIPREC.md` §2.3); `None`, the
    /// platform's. Rules are always the platform's.
    #[serde(default)]
    pub tenant_id: Option<crate::TenantId>,
    pub entry: SiprecEntry,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl StoredSiprec {
    pub fn new(entry: SiprecEntry) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("srec-{}", uuid::Uuid::new_v4()),
            tenant_id: None,
            entry,
            created_at: now,
            updated_at: now,
        }
    }
}

/// The servers and the rules of a list of rows, each in the table's order.
pub fn split(rows: &[StoredSiprec]) -> (Vec<RecordingServer>, Vec<SelectiveRecordingRule>) {
    let mut servers = Vec::new();
    let mut rules = Vec::new();
    for row in rows {
        match &row.entry {
            SiprecEntry::Server(s) => servers.push(s.clone()),
            SiprecEntry::Rule(r) => rules.push(r.clone()),
        }
    }
    (servers, rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_s_account_is_checked_and_its_password_never_printed() {
        let mut server = RecordingServer {
            name: "rec".into(),
            uri: "sip:rec@example.com".into(),
            enabled: true,
            priority: 1,
            required: false,
            srtp: Default::default(),
            offered: false,
            auth: Some(SiprecAuth {
                username: "fcp".into(),
                password: Some("s3cret".into()),
            }),
        };
        assert!(server.validate("s").is_ok());
        assert!(!format!("{server:?}").contains("s3cret"));
        // A row written before accounts and offers reads as neither.
        let old: RecordingServer = serde_json::from_value(serde_json::json!({
            "name": "rec", "uri": "sip:rec@example.com", "enabled": true, "priority": 1
        }))
        .unwrap();
        assert!(!old.offered && old.auth.is_none());
        server.auth = Some(SiprecAuth {
            username: " ".into(),
            password: Some("x".into()),
        });
        assert!(server.validate("s").is_err());
        server.auth = Some(SiprecAuth {
            username: "fcp".into(),
            password: Some("x\r\nVia: evil".into()),
        });
        assert!(server.validate("s").is_err());
    }

    #[test]
    fn entries_are_checked_and_split() {
        let server = RecordingServer {
            name: "rec".into(),
            uri: "sip:rec@example.com".into(),
            enabled: true,
            priority: 1,
            required: false,
            srtp: Default::default(),
            offered: false,
            auth: None,
        };
        assert!(server.validate("s").is_ok());
        // A row written before `required` existed reads as fail open.
        let old: RecordingServer = serde_json::from_value(serde_json::json!({
            "name": "rec", "uri": "sip:rec@example.com", "enabled": true, "priority": 1
        }))
        .unwrap();
        assert!(!old.required);
        assert_eq!(old.srtp, SiprecSrtp::Auto);
        // SRTP required only where it can be had: over TLS.
        let mut secure = server.clone();
        secure.srtp = SiprecSrtp::Required;
        assert!(secure.validate("s").unwrap_err().contains("TLS"));
        for uri in ["sips:rec@example.com", "sip:rec@example.com;transport=TLS"] {
            secure.uri = uri.into();
            assert!(secure.validate("s").is_ok(), "{uri}");
        }
        assert!(!uri_is_tls("sip:rec@example.com;transport=tcp"));
        let mut bad = server.clone();
        bad.uri = "http://x".into();
        assert!(bad.validate("s").is_err());
        let rule = SelectiveRecordingRule {
            name: "in".into(),
            enabled: true,
            caller_pattern: None,
            callee_pattern: None,
            trunk_names: None,
            direction: Some("sideways".into()),
        };
        assert!(rule.validate("r").unwrap_err().contains("direction"));
        let rows = vec![
            StoredSiprec::new(SiprecEntry::Rule(rule)),
            StoredSiprec::new(SiprecEntry::Server(server)),
        ];
        let (s, r) = split(&rows);
        assert_eq!((s.len(), r.len()), (1, 1));
        assert_eq!(rows[1].entry.kind(), "server");
        let json = serde_json::to_value(&rows[1].entry).unwrap();
        assert_eq!(json["kind"], "server");
        assert_eq!(
            serde_json::from_value::<SiprecEntry>(json).unwrap(),
            rows[1].entry
        );
    }
}
