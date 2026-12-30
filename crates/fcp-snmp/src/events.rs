//! What an event becomes (`docs/SNMP.md` §2.1–§2.3): a typed trap with its
//! own objects read from the event, an alarm's raise or clear with the
//! instance that pairs them, or the generic notification — before any
//! filter, limit or alarm table has a say.
//!
//! An event arrives as its JSON (`PlatformEvent` serialized) with its
//! catalog type name; nothing here knows the event's Rust type, so the
//! crate stays below `fcp-events`.

use serde_json::Value as Json;
use std::time::SystemTime;

use crate::catalog::{self, EventTrap, Severity, Trap, TrapKind};
use crate::message::Value;

/// Where the event says it happened; empty where it does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub node_id: String,
    pub service_kind: String,
    pub host: String,
    pub region: String,
    pub site_id: String,
}

/// What an alarm trap does to the alarm table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    /// A notification: nothing to pair.
    Note,
    /// Raise `alarm_id` at `severity`; sent when it was not raised, or was
    /// raised at another severity.
    Raise {
        alarm_id: String,
        severity: Severity,
    },
    /// Clear whichever of these are raised; sent once for each.
    Clear { alarm_ids: Vec<String> },
}

/// One event, ready for the filters.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub event_type: String,
    /// The typed trap, or none for the generic notification.
    pub trap: Option<&'static Trap>,
    pub transition: Transition,
    /// The severity filters judge it by: a raise's, a notification's
    /// default, `indeterminate` for the generic notification. A clear's
    /// is its raise's, which the alarm table knows.
    pub severity: Severity,
    pub tenant_id: Option<String>,
    pub about: About,
    pub at: SystemTime,
    pub text: String,
    pub own: Vec<(&'static str, Value)>,
    /// The generic notification's JSON, cut and with what a caller said
    /// left out.
    pub details: Option<String>,
}

impl Prepared {
    /// The names a filter's include and exclude are matched against.
    pub fn names(&self) -> Vec<&str> {
        let mut names = vec![self.event_type.as_str()];
        names.push(self.trap.map_or("fcpEventNotification", |t| t.name));
        names
    }

    pub fn is_alarm(&self) -> bool {
        !matches!(self.transition, Transition::Note)
    }
}

fn s<'a>(p: &'a Json, key: &str) -> &'a str {
    p.get(key).and_then(Json::as_str).unwrap_or("")
}

fn n(p: &Json, key: &str) -> u64 {
    p.get(key)
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
        .unwrap_or(0)
}

fn f(p: &Json, key: &str) -> f64 {
    p.get(key).and_then(Json::as_f64).unwrap_or(0.0)
}

fn list(p: &Json, key: &str) -> String {
    p.get(key)
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Json::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn text(v: impl AsRef<str>) -> Value {
    Value::text(v)
}

fn gauge(v: u64) -> Value {
    Value::Gauge32(u32::try_from(v).unwrap_or(u32::MAX))
}

/// What the typed trap of one event says.
struct Typed {
    /// For an event whose payload picks raise or clear; ignored otherwise.
    raised: bool,
    /// What the alarm is about: with the raise's trap name, its id.
    instance: String,
    severity: Option<Severity>,
    text: String,
    own: Vec<(&'static str, Value)>,
    about: About,
}

impl Typed {
    fn new(text: String) -> Self {
        Self {
            raised: true,
            instance: String::new(),
            severity: None,
            text,
            own: Vec::new(),
            about: About::default(),
        }
    }
    fn on(mut self, instance: impl Into<String>) -> Self {
        self.instance = instance.into();
        self
    }
    fn obj(mut self, name: &'static str, value: Value) -> Self {
        self.own.push((name, value));
        self
    }
    fn node(mut self, node_id: &str) -> Self {
        self.about.node_id = node_id.to_string();
        self
    }
    /// A service instance from the admin's record: its id, kind, host and
    /// site.
    fn service(mut self, p: &Json) -> Self {
        self.about.node_id = s(p, "service_id").to_string();
        self.about.service_kind = s(p, "kind").to_string();
        self.about.host = s(p, "host").to_string();
        self.about.site_id = s(p, "site_id").to_string();
        self
    }
}

/// The typed trap's content for `event_type`, or none when the event says
/// nothing an alarm can act on (a trunk whose health is unknown).
fn typed(event_type: &str, p: &Json) -> Option<Typed> {
    let t = match event_type {
        "call.emergency" => Typed::new(format!(
            "Emergency call from {} to {}",
            s(p, "from"),
            s(p, "dialed")
        ))
        .obj("fcpCallId", text(s(p, "call_id")))
        .obj("fcpPhoneNumber", text(s(p, "dialed")))
        .node(s(p, "node_id")),
        "emergency.notification_failed" => Typed::new(format!(
            "{}Emergency notice by {} to {} failed after {} attempts: {}",
            if p.get("test").and_then(Json::as_bool) == Some(true) {
                "[TEST] "
            } else {
                ""
            },
            s(p, "contact_kind"),
            s(p, "target"),
            n(p, "attempts"),
            s(p, "error")
        ))
        .obj("fcpCallId", text(s(p, "call_id")))
        .obj("fcpReason", text(s(p, "error"))),
        "media.quality_warning" => {
            let reason = format!(
                "packet loss {:.1}%, jitter {:.0} ms",
                f(p, "packet_loss"),
                f(p, "jitter_ms")
            );
            Typed::new(format!("Poor media on call {}: {reason}", s(p, "call_id")))
                .on(s(p, "call_id"))
                .obj("fcpCallId", text(s(p, "call_id")))
                .obj("fcpReason", text(reason))
        }
        "recording.failed" => Typed::new(format!(
            "Recording {} of call {} failed: {}",
            s(p, "recording_id"),
            s(p, "call_id"),
            s(p, "reason")
        ))
        .obj("fcpCallId", text(s(p, "call_id")))
        .obj("fcpReason", text(s(p, "reason"))),
        "recording.siprec_failed" => Typed::new(format!(
            "No recording server took call {}{}: {}",
            s(p, "call_id"),
            if p.get("required").and_then(|v| v.as_bool()) == Some(true) {
                " (required: the call was ended)"
            } else {
                ""
            },
            s(p, "reason")
        ))
        .obj("fcpCallId", text(s(p, "call_id")))
        .obj("fcpReason", text(s(p, "reason"))),
        // Its node_id is the flow's node, not a cluster node.
        "flow.failed" => Typed::new(format!(
            "Flow {} failed on call {}: {}",
            s(p, "flow_id"),
            s(p, "call_id"),
            s(p, "error")
        ))
        .obj("fcpCallId", text(s(p, "call_id")))
        .obj("fcpReason", text(s(p, "error"))),
        "system.node_draining" => Typed::new(format!(
            "Node {} is draining {} calls (up to {} s)",
            s(p, "node_id"),
            n(p, "calls"),
            n(p, "wait_secs")
        ))
        .node(s(p, "node_id")),
        "system.node_drained" => Typed::new(format!(
            "Node {} drained after {} s, {} calls ended",
            s(p, "node_id"),
            n(p, "waited_secs"),
            n(p, "calls_ended")
        ))
        .node(s(p, "node_id")),
        "system.node_joined" => {
            let mut t = Typed::new(format!(
                "Node {} ({}) joined at {}",
                s(p, "node_id"),
                s(p, "node_type"),
                s(p, "address")
            ))
            .obj("fcpPeerNodeId", text(s(p, "node_id")))
            .node(s(p, "node_id"));
            t.about.service_kind = s(p, "node_type").to_string();
            t.about.region = s(p, "region").to_string();
            t
        }
        "system.node_left" => {
            Typed::new(format!("Node {} left: {}", s(p, "node_id"), s(p, "reason")))
                .obj("fcpPeerNodeId", text(s(p, "node_id")))
                .node(s(p, "node_id"))
        }
        "system.cluster_view_changed" => {
            let mut t = Typed::new(s(p, "summary").to_string())
                .on(s(p, "node_id"))
                .obj("fcpClusterState", text(s(p, "state")))
                .obj("fcpReason", text(s(p, "summary")))
                .node(s(p, "node_id"));
            t.raised = s(p, "state") != "whole";
            t.about.region = s(p, "region").to_string();
            t
        }
        "system.version_skew" => {
            let mut t = Typed::new(s(p, "summary").to_string())
                .on("cluster")
                .obj("fcpVersionSummary", text(s(p, "summary")));
            t.raised = p.get("skew").and_then(Json::as_bool).unwrap_or(false);
            t
        }
        "system.site_link_changed" => {
            let up = p.get("up").and_then(Json::as_bool).unwrap_or(false);
            let mut t = Typed::new(format!(
                "Site {}'s link is {}",
                s(p, "name"),
                if up { "up" } else { "down" }
            ))
            .on(s(p, "site_id"))
            .obj("fcpSiteName", text(s(p, "name")));
            t.raised = !up;
            t.about.site_id = s(p, "site_id").to_string();
            t
        }
        "system.service_up" | "system.service_down" => Typed::new(format!(
            "{} {} on {} is {}",
            s(p, "kind"),
            s(p, "service_id"),
            s(p, "host"),
            if event_type.ends_with("up") {
                "up"
            } else {
                "down"
            }
        ))
        .on(s(p, "service_id"))
        .obj("fcpPeerNodeId", text(s(p, "service_id")))
        .service(p),
        "system.backup_completed" => Typed::new(format!(
            "Backup to {} succeeded ({} bytes added)",
            s(p, "destination"),
            n(p, "bytes_added")
        ))
        .on(s(p, "destination_id"))
        .obj("fcpBackupDestination", text(s(p, "destination"))),
        "system.backup_failed" => Typed::new(format!(
            "Backup to {} failed: {}",
            s(p, "destination"),
            s(p, "error")
        ))
        .on(s(p, "destination_id"))
        .obj("fcpBackupDestination", text(s(p, "destination")))
        .obj("fcpReason", text(s(p, "error"))),
        "system.backup_overdue" => Typed::new(format!(
            "Backup to {} is overdue (last success {})",
            s(p, "destination"),
            if s(p, "last_success_at").is_empty() {
                "never"
            } else {
                s(p, "last_success_at")
            }
        ))
        .on(s(p, "destination_id"))
        .obj("fcpBackupDestination", text(s(p, "destination"))),
        "system.storage_low" | "system.storage_recovered" => {
            let mut t = Typed::new(format!(
                "{} on {} is {}% full",
                if s(p, "mount").is_empty() {
                    "A disk"
                } else {
                    s(p, "mount")
                },
                s(p, "host"),
                n(p, "used_percent")
            ))
            .on(format!("{}:{}", s(p, "service_id"), s(p, "mount")))
            .obj("fcpDiskPath", text(s(p, "mount")))
            .obj("fcpDiskUsedPercent", gauge(n(p, "used_percent")))
            .service(p);
            t.severity = Some(match s(p, "level") {
                "critical" => Severity::Critical,
                "warning" => Severity::Warning,
                _ => Severity::Major,
            });
            t
        }
        "system.process_resource_high" | "system.process_resource_normal" => Typed::new(format!(
            "{} on {} ({}): {} is {} (threshold {})",
            s(p, "service_id"),
            s(p, "host"),
            s(p, "kind"),
            s(p, "resource"),
            n(p, "value"),
            n(p, "threshold")
        ))
        .on(format!("{}:{}", s(p, "service_id"), s(p, "resource")))
        .obj("fcpResourceName", text(s(p, "resource")))
        .obj("fcpResourceValue", gauge(n(p, "value")))
        .obj("fcpResourceThreshold", gauge(n(p, "threshold")))
        .service(p),
        "system.certificate_expiring" | "system.certificate_renewed" => {
            let expiring = event_type.ends_with("expiring");
            let not_after = p.get("not_after").and_then(Json::as_u64);
            let mut t = Typed::new(if expiring {
                let left = p.get("days_left").and_then(Json::as_i64).unwrap_or(0);
                format!(
                    "{}'s certificate {} ({}) {}",
                    s(p, "service_id"),
                    s(p, "name"),
                    s(p, "subject"),
                    if left < 0 {
                        format!("ended {} days ago", -left)
                    } else {
                        format!("ends in {left} days")
                    }
                )
            } else {
                format!(
                    "{}'s certificate {} is renewed",
                    s(p, "service_id"),
                    s(p, "name")
                )
            })
            .on(format!(
                "{}:{}:{}",
                s(p, "service_id"),
                s(p, "name"),
                s(p, "path")
            ))
            .obj("fcpCertificateName", text(s(p, "name")))
            .obj("fcpCertificateSubject", text(s(p, "subject")))
            .service(p);
            if let Some(at) = not_after {
                t = t.obj(
                    "fcpCertificateNotAfter",
                    Value::OctetString(crate::notify::date_and_time(
                        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at),
                    )),
                );
            }
            if expiring {
                t.severity = Some(match s(p, "level") {
                    "expired" => Severity::Critical,
                    "major" => Severity::Major,
                    _ => Severity::Warning,
                });
            }
            t
        }
        "system.load_high" | "system.load_normal" => Typed::new(format!(
            "{} on {} ({}): {} is {} (threshold {})",
            s(p, "service_id"),
            s(p, "host"),
            s(p, "kind"),
            s(p, "key"),
            n(p, "value"),
            n(p, "threshold")
        ))
        .on(format!("{}:{}", s(p, "service_id"), s(p, "key")))
        .obj("fcpResourceName", text(s(p, "key")))
        .obj("fcpResourceValue", gauge(n(p, "value")))
        .obj("fcpResourceThreshold", gauge(n(p, "threshold")))
        .service(p),
        "system.redis_memory_high" | "system.redis_memory_normal" => Typed::new(format!(
            "Redis uses {}% of its maxmemory ({} of {} bytes; threshold {}%)",
            n(p, "used_percent"),
            n(p, "used_bytes"),
            n(p, "max_bytes"),
            n(p, "threshold")
        ))
        .on("redis")
        .obj("fcpUsagePercent", gauge(n(p, "used_percent"))),
        "system.registrations_dropped" => Typed::new(format!(
            "Registrations fell from {} to {} ({}% lost)",
            n(p, "before"),
            n(p, "now"),
            n(p, "dropped_percent")
        ))
        .on("platform")
        .obj("fcpRegistrationCount", gauge(n(p, "now")))
        .obj("fcpUsagePercent", gauge(n(p, "dropped_percent"))),
        "system.registrations_recovered" => Typed::new(format!(
            "Registrations are back: {} (were {})",
            n(p, "now"),
            n(p, "before")
        ))
        .on("platform")
        .obj("fcpRegistrationCount", gauge(n(p, "now"))),
        "system.trunk_failures_high" | "system.trunk_failures_normal" => Typed::new(format!(
            "Trunk {}: {} of {} calls failed ({}%, threshold {}%)",
            s(p, "trunk_name"),
            n(p, "failed"),
            n(p, "calls"),
            n(p, "failed_percent"),
            n(p, "threshold")
        ))
        .on(s(p, "trunk_id"))
        .obj("fcpTrunkId", text(s(p, "trunk_id")))
        .obj("fcpTrunkName", text(s(p, "trunk_name")))
        .obj("fcpUsagePercent", gauge(n(p, "failed_percent"))),
        "system.kek_unreachable" => Typed::new(format!(
            "The master key is unreachable from {}: {}",
            s(p, "service_id"),
            s(p, "error")
        ))
        .on(s(p, "service_id"))
        .obj("fcpReason", text(s(p, "error")))
        .service(p),
        "system.kek_recovered" => Typed::new(format!(
            "The master key is reachable again from {}",
            s(p, "service_id")
        ))
        .on(s(p, "service_id"))
        .service(p),
        "system.sip_source_blocked" => {
            let mut t = Typed::new(format!(
                "SIP source {} blocked until {} after {} failures ({})",
                s(p, "source"),
                s(p, "until"),
                n(p, "failures"),
                s(p, "reason")
            ))
            .obj("fcpSourceAddress", text(s(p, "source")))
            .obj("fcpUserName", text(list(p, "usernames")))
            .obj("fcpReason", text(s(p, "reason")))
            .node(s(p, "node"));
            t.about.site_id = s(p, "site_id").to_string();
            t
        }
        "system.sip_source_denied" => {
            let reason = format!(
                "denied after {} blocks until {}",
                n(p, "blocks"),
                s(p, "expires_at")
            );
            let mut t = Typed::new(format!("SIP source {} {reason}", s(p, "source")))
                .obj("fcpSourceAddress", text(s(p, "source")))
                .obj("fcpReason", text(reason));
            t.about.site_id = s(p, "site_id").to_string();
            t
        }
        "system.settings_changed" => Typed::new(format!(
            "Settings change {} by {}: {}",
            n(p, "change_id"),
            s(p, "actor"),
            list(p, "keys")
        ))
        .obj("fcpUserName", text(s(p, "actor"))),
        "system.restart_pending" => Typed::new(format!(
            "{} {} needs a restart for {}",
            s(p, "kind"),
            s(p, "service_id"),
            list(p, "keys")
        ))
        .on(s(p, "service_id"))
        .obj("fcpReason", text(list(p, "keys")))
        .service(p),
        "system.restart_completed" => {
            Typed::new(format!("{} {} restarted", s(p, "kind"), s(p, "service_id")))
                .on(s(p, "service_id"))
                .service(p)
        }
        "device.push_failed" => Typed::new(format!(
            "Push by {} to {} failed: {}",
            s(p, "provider"),
            s(p, "aor"),
            s(p, "reason")
        ))
        .obj("fcpReason", text(s(p, "reason"))),
        "email.failed" => Typed::new(format!(
            "Email ({}) to {} failed after {} attempts: {}",
            s(p, "kind"),
            s(p, "to"),
            n(p, "attempts"),
            s(p, "error")
        ))
        .obj("fcpReason", text(s(p, "error"))),
        "hoteling.pin_locked" => Typed::new(format!(
            "{}'s hoteling PIN locked after {} attempts",
            s(p, "username"),
            n(p, "attempts")
        ))
        .obj("fcpUserName", text(s(p, "username"))),
        "voicemail.pin_locked" => Typed::new(format!(
            "Mailbox {}'s PIN locked after {} attempts",
            s(p, "extension"),
            n(p, "attempts")
        ))
        .obj("fcpMailbox", text(s(p, "extension"))),
        "conference.dial_out_failed" => Typed::new(format!(
            "Room {} could not dial {}: {}",
            s(p, "room_number"),
            s(p, "destination"),
            s(p, "reason")
        ))
        .obj("fcpRoomNumber", text(s(p, "room_number")))
        .obj("fcpPhoneNumber", text(s(p, "destination")))
        .obj("fcpReason", text(s(p, "reason"))),
        "conference.video_overload" => {
            let reason = format!(
                "{}: {} to {} fps",
                s(p, "action"),
                n(p, "from_fps"),
                n(p, "to_fps")
            );
            Typed::new(format!(
                "Room {} is shedding video, {reason}",
                s(p, "room_number")
            ))
            .obj("fcpRoomNumber", text(s(p, "room_number")))
            .obj("fcpReason", text(reason))
        }
        "conference.rtmp_failed" => Typed::new(format!(
            "Room {}'s stream to {} failed: {}",
            s(p, "room_number"),
            s(p, "host"),
            s(p, "error")
        ))
        .obj("fcpRoomNumber", text(s(p, "room_number")))
        .obj("fcpReason", text(s(p, "error"))),
        "queue.service_level_recovered" => Typed::new(format!(
            "Queue {}'s service level is back at {:.1}% (target {:.1}%)",
            s(p, "queue_name"),
            f(p, "current_pct"),
            f(p, "threshold_pct")
        ))
        .on(format!("{}/{}", s(p, "tenant_id"), s(p, "queue_name")))
        .obj("fcpQueueName", text(s(p, "queue_name")))
        .obj("fcpUsagePercent", gauge(f(p, "current_pct").round() as u64)),
        "billing.balance_recovered" => Typed::new(format!(
            "A tenant's balance is back at {} {} (threshold {})",
            decimal(p, "balance"),
            s(p, "currency"),
            decimal(p, "threshold")
        ))
        .on(s(p, "tenant_id")),
        "speech.cap_cleared" => Typed::new(format!(
            "{} speech for {} is under its cap's warning ({})",
            s(p, "provider"),
            s(p, "month"),
            if s(p, "reason") == "month" {
                "the month turned"
            } else {
                "the cap was raised or removed"
            }
        ))
        .on(format!(
            "{}/{}/{}/{}",
            s(p, "tenant_id"),
            s(p, "provider"),
            s(p, "unit"),
            s(p, "month")
        )),
        "queue.service_level_warning" => Typed::new(format!(
            "Queue {}'s service level is {:.1}% (target {:.1}%)",
            s(p, "queue_name"),
            f(p, "current_pct"),
            f(p, "threshold_pct")
        ))
        .on(format!("{}/{}", s(p, "tenant_id"), s(p, "queue_name")))
        .obj("fcpQueueName", text(s(p, "queue_name")))
        .obj("fcpUsagePercent", gauge(f(p, "current_pct").round() as u64)),
        "billing.balance_low" => {
            let reason = format!(
                "balance {} {} under {}",
                decimal(p, "balance"),
                s(p, "currency"),
                decimal(p, "threshold")
            );
            Typed::new(format!("A tenant's {reason}"))
                .on(s(p, "tenant_id"))
                .obj("fcpReason", text(reason))
        }
        "billing.balance_depleted" => Typed::new(format!(
            "A tenant's balance is depleted: {} {} (credit limit {})",
            decimal(p, "balance"),
            s(p, "currency"),
            decimal(p, "credit_limit")
        )),
        "trunk.registered" | "trunk.registration_failed" => {
            let failed = event_type.ends_with("failed");
            Typed::new(if failed {
                format!(
                    "Trunk {} could not register: {}",
                    s(p, "trunk_name"),
                    s(p, "reason")
                )
            } else {
                format!("Trunk {} registered", s(p, "trunk_name"))
            })
            .on(format!("{}@{}", s(p, "trunk_id"), s(p, "node_id")))
            .obj("fcpTrunkId", text(s(p, "trunk_id")))
            .obj("fcpTrunkName", text(s(p, "trunk_name")))
            .obj("fcpReason", text(s(p, "reason")))
            .node(s(p, "node_id"))
        }
        "trunk.health_changed" => {
            let status = s(p, "status");
            let (raised, severity) = match status {
                "down" => (true, Severity::Major),
                "degraded" => (true, Severity::Minor),
                "healthy" | "up" => (false, Severity::Cleared),
                _ => return None,
            };
            let mut t = Typed::new(format!(
                "Trunk {} is {status} (was {}, {} failures in a row)",
                s(p, "trunk_name"),
                s(p, "previous"),
                n(p, "consecutive_failures")
            ))
            .on(format!("{}@{}", s(p, "trunk_id"), s(p, "node_id")))
            .obj("fcpTrunkId", text(s(p, "trunk_id")))
            .obj("fcpTrunkName", text(s(p, "trunk_name")))
            .obj("fcpTrunkStatus", text(status))
            .node(s(p, "node_id"));
            t.raised = raised;
            t.severity = Some(severity);
            t
        }
        "speech.cap_near" | "speech.cap_reached" => {
            let cap = n(p, "cap");
            let used = n(p, "used");
            Typed::new(format!(
                "{} speech for {} is at {used} of {cap} {}",
                s(p, "provider"),
                s(p, "month"),
                s(p, "unit")
            ))
            .on(format!(
                "{}/{}/{}/{}",
                s(p, "tenant_id"),
                s(p, "provider"),
                s(p, "unit"),
                s(p, "month")
            ))
            .obj(
                "fcpUsagePercent",
                gauge((used.saturating_mul(100)).checked_div(cap).unwrap_or(0)),
            )
        }
        "pstn.number_failed" | "pstn.emergency_registration_failed" => Typed::new(format!(
            "{} {} on account {}: {}",
            if event_type == "pstn.number_failed" {
                "Number order failed for"
            } else {
                "Emergency address refused for"
            },
            s(p, "phone_number"),
            s(p, "account_id"),
            s(p, "reason")
        ))
        .obj("fcpPhoneNumber", text(s(p, "phone_number")))
        .obj("fcpProviderAccount", text(s(p, "account_id")))
        .obj("fcpReason", text(s(p, "reason"))),
        "pstn.connection_drifted" => Typed::new(format!(
            "Provider account {}'s connection drifted: {}",
            s(p, "account_id"),
            list(p, "drift")
        ))
        .obj("fcpProviderAccount", text(s(p, "account_id")))
        .obj("fcpReason", text(list(p, "drift"))),
        "pstn.account_failing" => Typed::new(format!(
            "Provider account {} is failing: {}",
            s(p, "account_id"),
            s(p, "reason")
        ))
        .obj("fcpProviderAccount", text(s(p, "account_id")))
        .obj("fcpReason", text(s(p, "reason"))),
        // Sent by the node itself (N3); kept so a trap the catalog maps
        // still reads well wherever it is sent from.
        "system.started" | "system.stopping" => Typed::new(format!(
            "Node {} is {}",
            s(p, "node_id"),
            if event_type.ends_with("started") {
                "started"
            } else {
                "stopping"
            }
        ))
        .node(s(p, "node_id")),
        _ => Typed::new(event_type.to_string()),
    };
    Some(t)
}

/// A decimal as the event wrote it: a string or a number.
fn decimal(p: &Json, key: &str) -> String {
    match p.get(key) {
        Some(Json::String(v)) => v.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

/// The event's own time (whole seconds since the epoch, as events write
/// it), else now.
fn at(p: &Json) -> SystemTime {
    p.get("timestamp")
        .and_then(Json::as_u64)
        .map(|secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap_or_else(SystemTime::now)
}

/// What the event emitter sends for `event_type`, its JSON `payload`, or
/// none: never a trap, or a trap another sender sends.
pub fn prepare(event_type: &str, payload: &Json) -> Option<Prepared> {
    let what = catalog::for_event(event_type)?;
    let tenant_id = payload
        .get("tenant_id")
        .and_then(Json::as_str)
        .filter(|t| !t.is_empty())
        // As the API shows it (`tenant-<uuid>`); events write the bare UUID.
        .map(|t| {
            t.parse::<fcp_core::TenantId>()
                .map(|id| id.to_string())
                .unwrap_or_else(|_| t.to_string())
        });
    let at = at(payload);
    match what {
        EventTrap::NotATrap(_) => None,
        EventTrap::Generic { omit } => {
            let mut details = payload.clone();
            if let Some(map) = details.as_object_mut() {
                for key in omit {
                    map.remove(*key);
                }
            }
            let json = details.to_string();
            Some(Prepared {
                event_type: event_type.to_string(),
                trap: None,
                transition: Transition::Note,
                severity: Severity::Indeterminate,
                tenant_id,
                about: About {
                    node_id: s(payload, "node_id").to_string(),
                    ..Default::default()
                },
                at,
                text: event_type.to_string(),
                own: Vec::new(),
                details: Some(crate::notify::cut(&json, catalog::DETAILS_MAX)),
            })
        }
        EventTrap::Trap(_) | EventTrap::RaiseOrClear { .. } => {
            let t = typed(event_type, payload)?;
            let trap = catalog::emitted_trap(event_type, t.raised)?;
            let alarm_id = |raise: &str| {
                if t.instance.is_empty() {
                    raise.to_string()
                } else {
                    format!("{raise}/{}", t.instance)
                }
            };
            let (transition, severity) = match trap.kind {
                TrapKind::Notification => (Transition::Note, trap.severity),
                TrapKind::Raise => {
                    let severity = t.severity.unwrap_or(trap.severity);
                    (
                        Transition::Raise {
                            alarm_id: alarm_id(trap.name),
                            severity,
                        },
                        severity,
                    )
                }
                TrapKind::Clear { clears } => (
                    Transition::Clear {
                        alarm_ids: clears.iter().map(|r| alarm_id(r)).collect(),
                    },
                    Severity::Cleared,
                ),
            };
            Some(Prepared {
                event_type: event_type.to_string(),
                trap: Some(trap),
                transition,
                severity,
                tenant_id,
                about: t.about,
                at,
                text: t.text,
                own: t.own,
                details: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_trunk_going_down_and_up_raises_and_clears_one_alarm() {
        let down = prepare(
            "trunk.health_changed",
            &json!({"event_type":"trunk","type":"health_changed","trunk_id":"t-7",
                    "trunk_name":"carrier","status":"down","previous":"healthy",
                    "consecutive_failures":3,"node_id":"sbc-1"}),
        )
        .unwrap();
        assert_eq!(down.trap.unwrap().name, "fcpTrunkDown");
        assert_eq!(
            down.transition,
            Transition::Raise {
                alarm_id: "fcpTrunkDown/t-7@sbc-1".into(),
                severity: Severity::Major
            }
        );
        assert_eq!(down.about.node_id, "sbc-1");
        assert!(down.own.contains(&("fcpTrunkName", Value::text("carrier"))));
        let degraded = prepare(
            "trunk.health_changed",
            &json!({"trunk_id":"t-7","status":"degraded","node_id":"sbc-1"}),
        )
        .unwrap();
        assert_eq!(degraded.severity, Severity::Minor);
        let up = prepare(
            "trunk.health_changed",
            &json!({"trunk_id":"t-7","status":"healthy","node_id":"sbc-1"}),
        )
        .unwrap();
        assert_eq!(up.trap.unwrap().name, "fcpTrunkUp");
        assert_eq!(
            up.transition,
            Transition::Clear {
                alarm_ids: vec!["fcpTrunkDown/t-7@sbc-1".into()]
            }
        );
        assert!(prepare(
            "trunk.health_changed",
            &json!({"trunk_id":"t-7","status":"unknown"})
        )
        .is_none());
    }

    #[test]
    fn a_backups_success_clears_its_failure_and_its_lateness() {
        let ok = prepare(
            "system.backup_completed",
            &json!({"destination_id":"d1","destination":"offsite"}),
        )
        .unwrap();
        assert_eq!(
            ok.transition,
            Transition::Clear {
                alarm_ids: vec!["fcpBackupFailed/d1".into(), "fcpBackupOverdue/d1".into()]
            }
        );
    }

    #[test]
    fn the_watchdogs_and_the_nodes_traps_are_not_emitted() {
        for t in [
            "system.service_down",
            "system.service_up",
            "system.started",
            "system.stopping",
        ] {
            assert!(prepare(t, &json!({})).is_none(), "{t}");
        }
        assert!(prepare("system.health_check", &json!({})).is_none());
    }

    #[test]
    fn a_generic_notification_leaves_out_what_a_caller_said() {
        let p = prepare(
            "call.transcript",
            &json!({"event_type":"call","type":"transcript",
                    "tenant_id":"6f1c1f9e-8b1a-4c55-9d43-0d1e2f3a4b5c",
                    "call_id":"c1","text":"my card number is"}),
        )
        .unwrap();
        assert!(p.trap.is_none());
        assert_eq!(p.severity, Severity::Indeterminate);
        assert_eq!(
            p.tenant_id.as_deref(),
            Some("tenant-6f1c1f9e-8b1a-4c55-9d43-0d1e2f3a4b5c")
        );
        let details = p.details.unwrap();
        assert!(details.contains("\"call_id\":\"c1\""));
        assert!(!details.contains("card"));
    }

    #[test]
    fn a_storage_alarm_takes_its_level() {
        let p = prepare(
            "system.storage_low",
            &json!({"service_id":"media-2","kind":"media-server","host":"h",
                    "mount":"/var/lib","level":"critical","used_percent":97}),
        )
        .unwrap();
        assert_eq!(
            p.transition,
            Transition::Raise {
                alarm_id: "fcpStorageLow/media-2:/var/lib".into(),
                severity: Severity::Critical
            }
        );
        assert_eq!(p.about.service_kind, "media-server");
    }

    #[test]
    fn a_certificate_alarm_takes_its_level_and_pairs_with_its_renewal() {
        let ends = 1_800_000_000u64;
        let p = prepare(
            "system.certificate_expiring",
            &json!({"service_id":"sbc-1","kind":"sbc","host":"h","name":"sip-tls",
                    "path":"/certs/sip.pem","subject":"CN=sbc","level":"expired",
                    "not_after":ends,"days_left":-2}),
        )
        .unwrap();
        assert_eq!(
            p.transition,
            Transition::Raise {
                alarm_id: "fcpCertificateExpiring/sbc-1:sip-tls:/certs/sip.pem".into(),
                severity: Severity::Critical
            }
        );
        assert!(p.text.contains("ended 2 days ago"), "{}", p.text);
        let not_after = p
            .own
            .iter()
            .find(|(n, _)| *n == "fcpCertificateNotAfter")
            .map(|(_, v)| v.clone());
        assert_eq!(
            not_after,
            Some(Value::OctetString(crate::notify::date_and_time(
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(ends)
            )))
        );
        let p = prepare(
            "system.certificate_renewed",
            &json!({"service_id":"sbc-1","kind":"sbc","host":"h","name":"sip-tls",
                    "path":"/certs/sip.pem","not_after":ends}),
        )
        .unwrap();
        assert!(matches!(
            p.transition,
            Transition::Clear { ref alarm_ids, .. }
                if alarm_ids == &["fcpCertificateExpiring/sbc-1:sip-tls:/certs/sip.pem".to_string()]
        ));
        let p = prepare(
            "system.process_resource_high",
            &json!({"service_id":"cm-1","kind":"call_manager","host":"h",
                    "resource":"fds","value":85,"threshold":80}),
        )
        .unwrap();
        assert_eq!(
            p.transition,
            Transition::Raise {
                alarm_id: "fcpProcessResourceHigh/cm-1:fds".into(),
                severity: Severity::Major
            }
        );
    }

    #[test]
    fn the_one_way_warnings_are_cleared_on_their_own_instance() {
        let pairs = [
            (
                "queue.service_level_warning",
                "queue.service_level_recovered",
                json!({"tenant_id":"t1","queue_name":"sales","current_pct":50.0,
                       "threshold_pct":80.0}),
                "fcpQueueServiceLevelLow/t1/sales",
            ),
            (
                "billing.balance_low",
                "billing.balance_recovered",
                json!({"tenant_id":"t1","balance":"0.5","threshold":"1","currency":"USD"}),
                "fcpBalanceLow/t1",
            ),
            (
                "speech.cap_reached",
                "speech.cap_cleared",
                json!({"tenant_id":"t1","provider":"elevenlabs","unit":"characters",
                       "month":"2026-12","cap":100,"used":120,"reason":"month"}),
                "fcpSpeechCapReached/t1/elevenlabs/characters/2026-12",
            ),
            (
                "system.load_high",
                "system.load_normal",
                json!({"service_id":"jobs-1","kind":"jobs","host":"h","key":"jobs_queued",
                       "value":20000,"threshold":10000}),
                "fcpLoadHigh/jobs-1:jobs_queued",
            ),
            (
                "system.trunk_failures_high",
                "system.trunk_failures_normal",
                json!({"trunk_id":"trunk-7","trunk_name":"carrier-a","calls":40,"failed":30,
                       "failed_percent":75,"threshold":50}),
                "fcpTrunkFailuresHigh/trunk-7",
            ),
        ];
        for (raise, clear, payload, id) in pairs {
            let p = prepare(raise, &payload).unwrap();
            assert!(
                matches!(p.transition, Transition::Raise { ref alarm_id, .. } if alarm_id == id),
                "{raise}: {:?}",
                p.transition
            );
            let p = prepare(clear, &payload).unwrap();
            assert!(
                matches!(p.transition, Transition::Clear { ref alarm_ids, .. }
                    if alarm_ids.iter().any(|a| a == id)),
                "{clear}: {:?}",
                p.transition
            );
        }
    }

    #[test]
    fn every_event_with_a_typed_trap_is_prepared() {
        for (event, what) in catalog::EVENTS {
            if matches!(what, EventTrap::Trap(_) | EventTrap::RaiseOrClear { .. }) {
                let p = prepare(event, &json!({"status": "down"}));
                if let Some(p) = p {
                    assert_ne!(p.text, *event, "{event} has no words of its own");
                }
            }
        }
    }
}
