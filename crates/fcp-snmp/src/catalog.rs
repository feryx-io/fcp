//! The trap catalog (`docs/SNMP.md` §2.3): every trap FCP sends, every
//! object a trap carries, and what becomes of every `PlatformEvent` type.
//! `FCP-MIB` is generated from it (`crate::mib`), and a test fails on an
//! event type the catalog does not account for.

/// A branch of `fcpNotifications`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// Node, service, cluster, site, KEK, storage, backup, settings, SNMP.
    System = 1,
    /// Trunks, PSTN, emergency calling, SIP security, billing.
    Telephony = 2,
    /// Conference, queue, voicemail, flows, recording, speech, email, push.
    Service = 3,
}

impl Family {
    pub const ALL: [Family; 3] = [Family::System, Family::Telephony, Family::Service];

    pub fn mib_name(self) -> &'static str {
        match self {
            Family::System => "fcpSystemTraps",
            Family::Telephony => "fcpTelephonyTraps",
            Family::Service => "fcpServiceTraps",
        }
    }
}

/// ITU X.733 perceived severity, numbered as ITU-ALARM-TC numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Cleared = 1,
    Indeterminate = 2,
    Critical = 3,
    Major = 4,
    Minor = 5,
    Warning = 6,
}

impl Severity {
    pub const ALL: [Severity; 6] = [
        Severity::Cleared,
        Severity::Indeterminate,
        Severity::Critical,
        Severity::Major,
        Severity::Minor,
        Severity::Warning,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Severity::Cleared => "cleared",
            Severity::Indeterminate => "indeterminate",
            Severity::Critical => "critical",
            Severity::Major => "major",
            Severity::Minor => "minor",
            Severity::Warning => "warning",
        }
    }
}

/// Whether a trap is an alarm's raise or clear, or a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapKind {
    /// Something that happened, with nothing to clear.
    Notification,
    /// An alarm raised; a clear trap names it in its `clears`.
    Raise,
    /// An alarm cleared: the raises it clears, for the same alarm id.
    Clear { clears: &'static [&'static str] },
}

/// Which sender sends a trap (§2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    /// The events server's emitter, from the event stream.
    Emitter,
    /// The node itself, straight to the managers: what the central path
    /// cannot see. An event of the same meaning is not emitted again.
    Node,
    /// The admin's watchdog, for nodes that cannot speak for themselves.
    Watchdog,
}

/// A value's SMI syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// `SnmpAdminString` (UTF-8, up to 255 bytes).
    Text,
    /// `OCTET STRING (SIZE (0..1000))`: the event's JSON, cut.
    Json,
    Unsigned32,
    Counter64,
    DateAndTime,
    /// `INTEGER` with [`Severity`]'s numbers.
    Severity,
}

/// An object a trap carries (`fcpTrapObjects`, accessible-for-notify).
#[derive(Debug, Clone, Copy)]
pub struct TrapObject {
    pub name: &'static str,
    pub number: u32,
    pub syntax: Syntax,
    pub description: &'static str,
}

/// A trap.
#[derive(Debug, Clone, Copy)]
pub struct Trap {
    pub name: &'static str,
    pub family: Family,
    pub number: u32,
    pub kind: TrapKind,
    /// The severity a raise is sent with when its source names none;
    /// `Cleared` for a clear; the default for a notification.
    pub severity: Severity,
    /// The probable cause an alarm carries, in X.733's words where one
    /// fits.
    pub cause: &'static str,
    pub sender: Sender,
    /// Objects beyond those every trap and every alarm carries.
    pub objects: &'static [&'static str],
    pub description: &'static str,
}

impl Trap {
    pub fn is_alarm(&self) -> bool {
        !matches!(self.kind, TrapKind::Notification)
    }

    /// `fcpMIB.0.<family>.0.<number>`: the 0 before the last arc keeps
    /// it mappable to SNMPv1 (RFC 2578 §8.5).
    pub fn oid(&self) -> Vec<u32> {
        let mut oid = crate::fcp_mib();
        oid.extend([0, self.family as u32, 0, self.number]);
        oid
    }

    /// Every object it carries, in order: the common ones, the alarm's,
    /// then its own.
    pub fn all_objects(&self) -> Vec<&'static str> {
        let mut all: Vec<&'static str> = COMMON_OBJECTS.to_vec();
        if self.is_alarm() {
            all.extend_from_slice(ALARM_OBJECTS);
        }
        all.extend_from_slice(self.objects);
        all
    }
}

/// What becomes of one `PlatformEvent` type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTrap {
    /// This typed trap. When the trap's sender is not the emitter (the
    /// node's own lifecycle, the watchdog's service down and up), that
    /// sender has sent it already and the emitter leaves the event alone.
    Trap(&'static str),
    /// One of two typed traps, the event's payload deciding which: the
    /// raise while the condition holds, the clear when it ends.
    RaiseOrClear {
        raise: &'static str,
        clear: &'static str,
    },
    /// `fcpEventNotification`, with these fields of the event's JSON left
    /// out of `fcpEventDetails` (what a caller said or keyed, what a
    /// message holds).
    Generic { omit: &'static [&'static str] },
    /// Never a trap, and why.
    NotATrap(&'static str),
}

/// Objects every trap carries after `sysUpTime.0` and `snmpTrapOID.0`.
pub const COMMON_OBJECTS: &[&str] = &[
    "fcpTrapSeq",
    "fcpTrapTime",
    "fcpNodeId",
    "fcpServiceKind",
    "fcpHost",
    "fcpRegion",
    "fcpSiteId",
    "fcpTenantId",
    "fcpText",
];

/// Objects every alarm (raise or clear) carries too.
pub const ALARM_OBJECTS: &[&str] = &["fcpSeverity", "fcpAlarmId", "fcpProbableCause"];

/// The objects of the generic notification beyond the common ones.
pub const GENERIC_OBJECTS: &[&str] = &[
    "fcpSeverity",
    "fcpEventType",
    "fcpEventId",
    "fcpEventDetails",
];

/// `fcpEventNotification`, `fcpNotifications.100`.
pub const GENERIC_NUMBER: u32 = 100;

/// The generic notification's OID.
pub fn generic_oid() -> Vec<u32> {
    let mut oid = crate::fcp_mib();
    oid.extend([0, GENERIC_NUMBER]);
    oid
}

/// Event families whose generic notifications the default filter leaves
/// out (§2.6): at a hundred calls a second they would bury the alarms.
/// Their typed traps are still sent.
pub const QUIET_FAMILIES: &[&str] = &[
    "call",
    "media",
    "registration",
    "presence",
    "line",
    "sip",
    "ivr",
    "flow",
];

/// The longest `fcpEventDetails` sent, in bytes.
pub const DETAILS_MAX: usize = 1000;

const fn obj(
    name: &'static str,
    number: u32,
    syntax: Syntax,
    description: &'static str,
) -> TrapObject {
    TrapObject {
        name,
        number,
        syntax,
        description,
    }
}

/// Every object, under `fcpTrapObjects` (`fcpMIB.1.1`).
pub const OBJECTS: &[TrapObject] = &[
    obj("fcpTrapSeq", 1, Syntax::Unsigned32, "Increases by one with every trap from this sender; a gap is a lost trap. Starts again at 1 when the sender restarts."),
    obj("fcpTrapTime", 2, Syntax::DateAndTime, "When the condition or event happened, in UTC."),
    obj("fcpNodeId", 3, Syntax::Text, "The node the trap is about: the service instance's id."),
    obj("fcpServiceKind", 4, Syntax::Text, "The kind of service the node runs, as the Services page names it: call_manager, sbc, admin, and so on."),
    obj("fcpHost", 5, Syntax::Text, "The host name of the node the trap is about."),
    obj("fcpRegion", 6, Syntax::Text, "The node's region; empty where regions are not used."),
    obj("fcpSiteId", 7, Syntax::Text, "The site the node belongs to; empty for the cloud."),
    obj("fcpTenantId", 8, Syntax::Text, "The tenant the trap is about; empty when it is about the platform."),
    obj("fcpText", 9, Syntax::Text, "One line a person can read."),
    obj("fcpSeverity", 10, Syntax::Severity, "The perceived severity, as ITU X.733 orders it."),
    obj("fcpAlarmId", 11, Syntax::Text, "Names the alarm's instance, so its raise and clear pair: the trap's name and what it is about, such as fcpTrunkDown/trunk-7."),
    obj("fcpProbableCause", 12, Syntax::Text, "The alarm's probable cause, in ITU X.733's words where one fits."),
    obj("fcpEventType", 13, Syntax::Text, "The platform event's type, such as conference.hand_raised."),
    obj("fcpEventId", 14, Syntax::Text, "The platform event's id, as webhooks carry it."),
    obj("fcpEventDetails", 15, Syntax::Json, "The platform event as JSON, cut at 1,000 bytes, with what a caller said or keyed left out."),
    obj("fcpCheckName", 20, Syntax::Text, "The name of a service's health check."),
    obj("fcpDependencyName", 21, Syntax::Text, "What a node depends on: redis, database, settings-admin or events-server."),
    obj("fcpTrunkId", 22, Syntax::Text, "A trunk's id."),
    obj("fcpTrunkName", 23, Syntax::Text, "A trunk's name."),
    obj("fcpTrunkStatus", 24, Syntax::Text, "A trunk's health: up, degraded or down."),
    obj("fcpDiskPath", 25, Syntax::Text, "A directory whose file system is measured."),
    obj("fcpDiskUsedPercent", 26, Syntax::Unsigned32, "How full that file system is, in percent."),
    obj("fcpBackupDestination", 27, Syntax::Text, "A backup destination's name."),
    obj("fcpSourceAddress", 28, Syntax::Text, "A network address that sent requests."),
    obj("fcpUserName", 29, Syntax::Text, "A user's name, or a name that was tried."),
    obj("fcpRoomNumber", 30, Syntax::Text, "A conference room's number."),
    obj("fcpQueueName", 31, Syntax::Text, "A call queue's name."),
    obj("fcpPhoneNumber", 32, Syntax::Text, "A telephone number, E.164 where known."),
    obj("fcpProviderAccount", 33, Syntax::Text, "A PSTN provider account's name."),
    obj("fcpDestinationName", 34, Syntax::Text, "An SNMP destination's name."),
    obj("fcpDroppedCount", 35, Syntax::Unsigned32, "How many traps a destination's rate limit dropped in the last minute."),
    obj("fcpVersionSummary", 36, Syntax::Text, "The releases the cluster's nodes run, summarised."),
    obj("fcpClusterState", 37, Syntax::Text, "What a node sees of its cluster: whole, store_unreachable or remote_regions_lost."),
    obj("fcpReason", 38, Syntax::Text, "Why, as the source said it."),
    obj("fcpSiteName", 39, Syntax::Text, "A site's name."),
    obj("fcpCallId", 40, Syntax::Text, "A call's id."),
    obj("fcpMailbox", 41, Syntax::Text, "A voicemail box's number."),
    obj("fcpPeerNodeId", 42, Syntax::Text, "Another node: the one that joined, left or was seen."),
    obj("fcpUsagePercent", 43, Syntax::Unsigned32, "How much of a cap or budget is used, in percent."),
    obj("fcpResourceName", 44, Syntax::Text, "A process resource: cpu, memory, fds, threads or queue_depth."),
    obj("fcpResourceValue", 45, Syntax::Unsigned32, "The resource's value: percent of what the process may use for cpu, memory and fds; a count for threads and queue_depth."),
    obj("fcpResourceThreshold", 46, Syntax::Unsigned32, "The threshold it is judged against, in the value's unit."),
    obj("fcpCertificateName", 47, Syntax::Text, "What holds a certificate: a TLS identity's name, or stir-shaken."),
    obj("fcpCertificateSubject", 48, Syntax::Text, "A certificate's subject."),
    obj("fcpCertificateNotAfter", 49, Syntax::DateAndTime, "When a certificate ends (its notAfter), in UTC."),
    obj("fcpRegistrationCount", 50, Syntax::Unsigned32, "How many registrations the platform holds."),
];

const fn note(
    name: &'static str,
    family: Family,
    number: u32,
    severity: Severity,
    sender: Sender,
    objects: &'static [&'static str],
    description: &'static str,
) -> Trap {
    Trap {
        name,
        family,
        number,
        kind: TrapKind::Notification,
        severity,
        cause: "",
        sender,
        objects,
        description,
    }
}

#[allow(clippy::too_many_arguments)]
const fn raise(
    name: &'static str,
    family: Family,
    number: u32,
    severity: Severity,
    cause: &'static str,
    sender: Sender,
    objects: &'static [&'static str],
    description: &'static str,
) -> Trap {
    Trap {
        name,
        family,
        number,
        kind: TrapKind::Raise,
        severity,
        cause,
        sender,
        objects,
        description,
    }
}

#[allow(clippy::too_many_arguments)]
const fn clear(
    name: &'static str,
    family: Family,
    number: u32,
    clears: &'static [&'static str],
    cause: &'static str,
    sender: Sender,
    objects: &'static [&'static str],
    description: &'static str,
) -> Trap {
    Trap {
        name,
        family,
        number,
        kind: TrapKind::Clear { clears },
        severity: Severity::Cleared,
        cause,
        sender,
        objects,
        description,
    }
}

use Family::{Service as Svc, System as Sys, Telephony as Tel};
use Sender::{Emitter as E, Node as N, Watchdog as W};
use Severity::{Critical, Major, Minor, Warning};

/// Every typed trap.
pub const TRAPS: &[Trap] = &[
    // ── System: the node itself ──────────────────────────────────────
    note("fcpNodeStarted", Sys, 1, Warning, N, &[], "The node started (coldStart's meaning, from FCP's service): its engine boots rose by one."),
    note("fcpNodeStopping", Sys, 2, Warning, N, &[], "The node is stopping: drained, restarted or shut down."),
    raise("fcpCheckFailed", Sys, 3, Major, "softwareError", N, &["fcpCheckName", "fcpReason"], "One of the node's health checks failed: major for a check its readiness requires, warning for another."),
    clear("fcpCheckRecovered", Sys, 4, &["fcpCheckFailed"], "softwareError", N, &["fcpCheckName"], "The check passes again."),
    raise("fcpDependencyLost", Sys, 5, Major, "communicationsSubsystemFailure", N, &["fcpDependencyName", "fcpReason"], "The node cannot reach something it depends on. Sent by the node itself, so it arrives when Redis, the database or the events server is down; every node that loses it sends its own."),
    clear("fcpDependencyRestored", Sys, 6, &["fcpDependencyLost"], "communicationsSubsystemFailure", N, &["fcpDependencyName"], "The node reaches the dependency again."),
    // ── System: the cluster ──────────────────────────────────────────
    raise("fcpServiceDown", Sys, 7, Critical, "outOfService", W, &["fcpPeerNodeId"], "A node's beacon stopped: it is down or cannot reach Redis. Sent by the admin's watchdog, which needs neither the node nor the events server."),
    clear("fcpServiceUp", Sys, 8, &["fcpServiceDown"], "outOfService", W, &["fcpPeerNodeId"], "The node's beacon is back."),
    note("fcpNodeDraining", Sys, 9, Warning, E, &[], "The node is draining: it takes no new calls and finishes those it has."),
    note("fcpNodeDrained", Sys, 10, Warning, E, &[], "The node has drained: nothing is left on it."),
    note("fcpNodeJoined", Sys, 11, Warning, E, &["fcpPeerNodeId"], "A node joined the cluster."),
    note("fcpNodeLeft", Sys, 12, Warning, E, &["fcpPeerNodeId"], "A node left the cluster."),
    raise("fcpClusterPartitioned", Sys, 13, Major, "communicationsSubsystemFailure", E, &["fcpClusterState", "fcpReason"], "A node no longer sees its whole cluster: the cluster store is unreachable or remote regions are lost."),
    clear("fcpClusterWhole", Sys, 14, &["fcpClusterPartitioned"], "communicationsSubsystemFailure", E, &["fcpClusterState"], "The node sees its whole cluster again."),
    raise("fcpVersionSkew", Sys, 15, Warning, "versionMismatch", E, &["fcpVersionSummary"], "The cluster's nodes run more than one release."),
    clear("fcpVersionSkewResolved", Sys, 16, &["fcpVersionSkew"], "versionMismatch", E, &["fcpVersionSummary"], "Every node runs the same release again."),
    raise("fcpSiteLinkDown", Sys, 17, Major, "communicationsSubsystemFailure", E, &["fcpSiteName"], "A site's link to the cloud is down; the site runs alone."),
    clear("fcpSiteLinkUp", Sys, 18, &["fcpSiteLinkDown"], "communicationsSubsystemFailure", E, &["fcpSiteName"], "The site's link is back."),
    // ── System: state kept safe ──────────────────────────────────────
    raise("fcpBackupFailed", Sys, 19, Major, "softwareError", E, &["fcpBackupDestination", "fcpReason"], "A backup run failed."),
    raise("fcpBackupOverdue", Sys, 20, Major, "timeoutExpired", E, &["fcpBackupDestination"], "No backup to a destination has succeeded within 26 hours."),
    clear("fcpBackupSucceeded", Sys, 21, &["fcpBackupFailed", "fcpBackupOverdue"], "softwareError", E, &["fcpBackupDestination"], "A backup run succeeded: a failure or lapse on its destination is over."),
    raise("fcpStorageLow", Sys, 22, Major, "storageCapacityProblem", E, &["fcpDiskPath", "fcpDiskUsedPercent"], "A file system a node writes to is nearly full: warning, major or critical by how full."),
    clear("fcpStorageRecovered", Sys, 23, &["fcpStorageLow"], "storageCapacityProblem", E, &["fcpDiskPath", "fcpDiskUsedPercent"], "The file system has room again."),
    raise("fcpKekUnreachable", Sys, 24, Critical, "keyUnavailable", E, &["fcpReason"], "The key that unwraps the platform's secrets cannot be reached: nothing sealed can be opened."),
    clear("fcpKekRecovered", Sys, 25, &["fcpKekUnreachable"], "keyUnavailable", E, &[], "The key can be reached again."),
    // ── System: configuration ────────────────────────────────────────
    note("fcpSettingsChanged", Sys, 26, Warning, E, &["fcpUserName"], "Settings were changed in the settings store."),
    raise("fcpRestartPending", Sys, 27, Warning, "configurationOrCustomizationError", E, &["fcpReason"], "A node runs with settings older than the store's: a change it takes only at a restart is waiting."),
    clear("fcpRestartCompleted", Sys, 28, &["fcpRestartPending"], "configurationOrCustomizationError", E, &[], "The node restarted and runs the store's settings."),
    // ── System: SNMP itself ──────────────────────────────────────────
    note("fcpTrapsDropped", Sys, 29, Warning, E, &["fcpDestinationName", "fcpDroppedCount"], "A destination's rate limit dropped traps in the last minute; sent once a minute while it lasts."),
    raise("fcpDestinationUnreachable", Sys, 30, Major, "communicationsSubsystemFailure", E, &["fcpDestinationName"], "An SNMP destination has not answered an inform through all its retries."),
    clear("fcpDestinationReachable", Sys, 31, &["fcpDestinationUnreachable"], "communicationsSubsystemFailure", E, &["fcpDestinationName"], "The destination answers informs again."),
    raise("fcpProcessResourceHigh", Sys, 32, Major, "thresholdCrossed", E, &["fcpResourceName", "fcpResourceValue", "fcpResourceThreshold"], "A node's process has used more CPU, memory, file descriptors, threads or queue than its threshold for longer than allowed. Judged by the admin from the node's beacon."),
    clear("fcpProcessResourceNormal", Sys, 33, &["fcpProcessResourceHigh"], "thresholdCrossed", E, &["fcpResourceName", "fcpResourceValue", "fcpResourceThreshold"], "The resource is under its threshold less the hysteresis again."),
    raise("fcpCertificateExpiring", Sys, 34, Warning, "keyExpired", E, &["fcpCertificateName", "fcpCertificateSubject", "fcpCertificateNotAfter"], "A certificate a node presents or signs with nears its end: warning within 30 days, major within 7, critical once ended. Sent again at each level."),
    clear("fcpCertificateRenewed", Sys, 35, &["fcpCertificateExpiring"], "keyExpired", E, &["fcpCertificateName", "fcpCertificateNotAfter"], "The certificate was replaced by one far from its end, or the node holds it no more."),
    raise("fcpLoadHigh", Sys, 36, Major, "thresholdCrossed", E, &["fcpResourceName", "fcpResourceValue", "fcpResourceThreshold"], "A number a node reports is over its threshold for longer than allowed: jobs queued or failed, the CDR stream or a spool's backlog, the event stream's lag, a replica's lag. Judged by the admin from the node's beacon."),
    clear("fcpLoadNormal", Sys, 37, &["fcpLoadHigh"], "thresholdCrossed", E, &["fcpResourceName", "fcpResourceValue", "fcpResourceThreshold"], "The number is under its threshold less the hysteresis again."),
    raise("fcpRedisMemoryHigh", Sys, 38, Major, "thresholdCrossed", E, &["fcpUsagePercent"], "The cluster's Redis uses over its threshold of maxmemory."),
    clear("fcpRedisMemoryNormal", Sys, 39, &["fcpRedisMemoryHigh"], "thresholdCrossed", E, &["fcpUsagePercent"], "Redis's memory is under the threshold again."),
    note("fcpTestTrap", Sys, 999, Warning, E, &[], "A test, sent from a destination's page through each sender to prove the manager takes it."),
    // ── Telephony ────────────────────────────────────────────────────
    raise("fcpTrunkRegistrationFailed", Tel, 1, Major, "communicationsSubsystemFailure", E, &["fcpTrunkId", "fcpTrunkName", "fcpReason"], "A trunk's registration with its carrier failed."),
    clear("fcpTrunkRegistered", Tel, 2, &["fcpTrunkRegistrationFailed"], "communicationsSubsystemFailure", E, &["fcpTrunkId", "fcpTrunkName"], "The trunk is registered with its carrier."),
    raise("fcpTrunkDown", Tel, 3, Major, "communicationsSubsystemFailure", E, &["fcpTrunkId", "fcpTrunkName", "fcpTrunkStatus"], "A trunk's health checks fail: down is major, degraded minor."),
    clear("fcpTrunkUp", Tel, 4, &["fcpTrunkDown"], "communicationsSubsystemFailure", E, &["fcpTrunkId", "fcpTrunkName", "fcpTrunkStatus"], "The trunk is healthy again."),
    note("fcpSipSourceBlocked", Tel, 5, Warning, E, &["fcpSourceAddress", "fcpUserName", "fcpReason"], "An address was blocked for failing SIP authentication, leaving challenges unanswered or naming no trunk."),
    note("fcpSipSourceDenied", Tel, 6, Minor, E, &["fcpSourceAddress", "fcpReason"], "An address blocked too often was given a deny rule."),
    note("fcpEmergencyCall", Tel, 7, Major, E, &["fcpCallId", "fcpPhoneNumber"], "An emergency call was placed."),
    note("fcpEmergencyNotificationFailed", Tel, 8, Major, E, &["fcpCallId", "fcpReason"], "An emergency call's on-site notification could not be delivered."),
    note("fcpPstnNumberFailed", Tel, 9, Minor, E, &["fcpPhoneNumber", "fcpProviderAccount", "fcpReason"], "A number could not be bought from its provider."),
    note("fcpPstnConnectionDrifted", Tel, 10, Minor, E, &["fcpProviderAccount", "fcpReason"], "A provider connection no longer matches what FCP made."),
    note("fcpPstnAccountFailing", Tel, 11, Major, E, &["fcpProviderAccount", "fcpReason"], "A PSTN provider account's credentials are refused."),
    note("fcpPstnEmergencyRegistrationFailed", Tel, 12, Major, E, &["fcpPhoneNumber", "fcpProviderAccount", "fcpReason"], "A number's emergency address was refused by its provider."),
    raise("fcpBalanceLow", Tel, 13, Warning, "thresholdCrossed", E, &["fcpReason"], "A tenant's prepaid balance fell below its threshold."),
    clear("fcpBalanceRecovered", Tel, 14, &["fcpBalanceLow"], "thresholdCrossed", E, &[], "The tenant's balance is above its threshold again."),
    note("fcpBalanceDepleted", Tel, 15, Major, E, &[], "A tenant's balance is exhausted: its calls are refused."),
    raise("fcpMediaQualityPoor", Tel, 16, Warning, "thresholdCrossed", E, &["fcpCallId", "fcpReason"], "A media session's quality fell below its threshold."),
    clear("fcpMediaQualityRecovered", Tel, 17, &["fcpMediaQualityPoor"], "thresholdCrossed", E, &["fcpCallId"], "The session's quality is above its threshold again."),
    raise("fcpRegistrationsDropped", Tel, 18, Major, "thresholdCrossed", E, &["fcpRegistrationCount", "fcpUsagePercent"], "The platform's registrations fell by more than their threshold within a minute: phones lost at once (a site's network, a firewall, a node)."),
    clear("fcpRegistrationsRecovered", Tel, 19, &["fcpRegistrationsDropped"], "thresholdCrossed", E, &["fcpRegistrationCount"], "The registrations are back."),
    raise("fcpTrunkFailuresHigh", Tel, 20, Major, "thresholdCrossed", E, &["fcpTrunkId", "fcpTrunkName", "fcpUsagePercent"], "Over its threshold of a trunk's calls in the last minutes failed."),
    clear("fcpTrunkFailuresNormal", Tel, 21, &["fcpTrunkFailuresHigh"], "thresholdCrossed", E, &["fcpTrunkId", "fcpTrunkName", "fcpUsagePercent"], "The trunk's calls fail under the threshold again."),
    // ── Service ──────────────────────────────────────────────────────
    note("fcpRecordingFailed", Svc, 1, Minor, E, &["fcpCallId", "fcpReason"], "A recording could not be made or kept."),
    note("fcpFlowFailed", Svc, 2, Minor, E, &["fcpCallId", "fcpReason"], "A call flow ended in an error."),
    note("fcpConferenceVideoOverload", Svc, 3, Warning, E, &["fcpRoomNumber", "fcpReason"], "A conference node shed video work to keep within its budget."),
    note("fcpConferenceDialOutFailed", Svc, 4, Minor, E, &["fcpRoomNumber", "fcpPhoneNumber", "fcpReason"], "A conference's dial-out was not answered or failed."),
    note("fcpStreamPushFailed", Svc, 5, Minor, E, &["fcpRoomNumber", "fcpReason"], "A webinar's RTMP push failed."),
    raise("fcpQueueServiceLevelLow", Svc, 6, Warning, "thresholdCrossed", E, &["fcpQueueName", "fcpUsagePercent"], "A queue's service level fell below its target."),
    clear("fcpQueueServiceLevelRecovered", Svc, 7, &["fcpQueueServiceLevelLow"], "thresholdCrossed", E, &["fcpQueueName", "fcpUsagePercent"], "The queue meets its service level again."),
    note("fcpVoicemailPinLocked", Svc, 8, Minor, E, &["fcpMailbox"], "A voicemail box was locked after too many wrong PINs."),
    note("fcpHotelingPinLocked", Svc, 9, Minor, E, &["fcpUserName"], "A user's hoteling PIN was locked after too many wrong tries."),
    raise("fcpSpeechCapNear", Svc, 10, Warning, "thresholdCrossed", E, &["fcpUsagePercent"], "Speech usage reached 80% of a monthly cap."),
    raise("fcpSpeechCapReached", Svc, 11, Major, "thresholdCrossed", E, &["fcpUsagePercent"], "Speech usage reached a monthly cap: the default provider speaks, a named one is refused."),
    clear("fcpSpeechCapCleared", Svc, 12, &["fcpSpeechCapNear", "fcpSpeechCapReached"], "thresholdCrossed", E, &[], "Speech usage is under the cap again: a new month or a higher cap."),
    note("fcpEmailFailed", Svc, 13, Minor, E, &["fcpReason"], "An email could not be delivered through all its retries."),
    note("fcpPushFailed", Svc, 14, Minor, E, &["fcpReason"], "A push to a phone app failed."),
    note("fcpSiprecFailed", Svc, 15, Minor, E, &["fcpCallId", "fcpReason"], "No SIPREC recording server took a call, at its start or after the server recording it left."),
];

const NONE: &[&str] = &[];
use EventTrap::{Generic, NotATrap, RaiseOrClear, Trap as T};

/// Every `PlatformEvent` type and what becomes of it.
pub const EVENTS: &[(&str, EventTrap)] = &[
    ("call.initiated", Generic { omit: NONE }),
    ("call.ringing", Generic { omit: NONE }),
    ("call.progress", Generic { omit: NONE }),
    ("call.answered", Generic { omit: NONE }),
    ("call.ended", Generic { omit: NONE }),
    ("call.failed", Generic { omit: NONE }),
    ("call.emergency", T("fcpEmergencyCall")),
    ("call.emergency_completed", Generic { omit: NONE }),
    ("emergency.notification_failed", T("fcpEmergencyNotificationFailed")),
    ("call.parked", Generic { omit: NONE }),
    ("call.unparked", Generic { omit: NONE }),
    ("call.park_timed_out", Generic { omit: NONE }),
    ("call.quality_poor", Generic { omit: NONE }),
    ("call.held", Generic { omit: NONE }),
    ("call.resumed", Generic { omit: NONE }),
    ("call.transcript", Generic { omit: &["text"] }),
    ("call.party_joined", Generic { omit: NONE }),
    ("call.party_left", Generic { omit: NONE }),
    ("media.session_started", Generic { omit: NONE }),
    ("media.session_ended", Generic { omit: NONE }),
    ("media.dtmf_received", Generic { omit: &["digit"] }),
    ("media.quality_warning", T("fcpMediaQualityPoor")),
    ("ivr.prompt_started", Generic { omit: NONE }),
    ("ivr.prompt_completed", Generic { omit: NONE }),
    ("ivr.input_gathered", Generic { omit: &["input"] }),
    ("ivr.gather_timeout", Generic { omit: NONE }),
    ("recording.started", Generic { omit: NONE }),
    ("recording.completed", Generic { omit: NONE }),
    ("recording.failed", T("fcpRecordingFailed")),
    ("recording.siprec_started", Generic { omit: NONE }),
    ("recording.siprec_failed", T("fcpSiprecFailed")),
    ("recording.siprec_ended", Generic { omit: NONE }),
    ("flow.started", Generic { omit: NONE }),
    ("flow.node_executed", Generic { omit: NONE }),
    ("flow.waiting_for_input", Generic { omit: NONE }),
    ("flow.completed", Generic { omit: NONE }),
    ("flow.failed", T("fcpFlowFailed")),
    ("system.started", T("fcpNodeStarted")),
    ("system.stopping", T("fcpNodeStopping")),
    ("system.health_check", NotATrap("a periodic heartbeat: the agent's node table answers it, and a failing check is fcpCheckFailed")),
    ("system.config_changed", Generic { omit: NONE }),
    ("system.node_draining", T("fcpNodeDraining")),
    ("system.node_drained", T("fcpNodeDrained")),
    ("system.node_joined", T("fcpNodeJoined")),
    ("system.node_left", T("fcpNodeLeft")),
    ("system.cluster_view_changed", RaiseOrClear { raise: "fcpClusterPartitioned", clear: "fcpClusterWhole" }),
    ("system.version_skew", RaiseOrClear { raise: "fcpVersionSkew", clear: "fcpVersionSkewResolved" }),
    ("system.site_link_changed", RaiseOrClear { raise: "fcpSiteLinkDown", clear: "fcpSiteLinkUp" }),
    ("system.service_up", T("fcpServiceUp")),
    ("system.service_down", T("fcpServiceDown")),
    ("system.backup_completed", T("fcpBackupSucceeded")),
    ("system.backup_failed", T("fcpBackupFailed")),
    ("system.backup_overdue", T("fcpBackupOverdue")),
    ("system.storage_low", T("fcpStorageLow")),
    ("system.storage_recovered", T("fcpStorageRecovered")),
    ("system.process_resource_high", T("fcpProcessResourceHigh")),
    ("system.process_resource_normal", T("fcpProcessResourceNormal")),
    ("system.certificate_expiring", T("fcpCertificateExpiring")),
    ("system.certificate_renewed", T("fcpCertificateRenewed")),
    ("system.load_high", T("fcpLoadHigh")),
    ("system.load_normal", T("fcpLoadNormal")),
    ("system.redis_memory_high", T("fcpRedisMemoryHigh")),
    ("system.redis_memory_normal", T("fcpRedisMemoryNormal")),
    ("system.registrations_dropped", T("fcpRegistrationsDropped")),
    ("system.registrations_recovered", T("fcpRegistrationsRecovered")),
    ("system.trunk_failures_high", T("fcpTrunkFailuresHigh")),
    ("system.trunk_failures_normal", T("fcpTrunkFailuresNormal")),
    ("system.check_failed", T("fcpCheckFailed")),
    ("system.check_recovered", T("fcpCheckRecovered")),
    ("system.kek_unreachable", T("fcpKekUnreachable")),
    ("system.kek_recovered", T("fcpKekRecovered")),
    ("system.sip_source_blocked", T("fcpSipSourceBlocked")),
    ("system.sip_source_denied", T("fcpSipSourceDenied")),
    ("system.settings_changed", T("fcpSettingsChanged")),
    ("system.restart_pending", T("fcpRestartPending")),
    ("system.restart_completed", T("fcpRestartCompleted")),
    ("device.firmware_behind", Generic { omit: NONE }),
    ("device.push_failed", T("fcpPushFailed")),
    ("email.failed", T("fcpEmailFailed")),
    ("user.created", Generic { omit: NONE }),
    ("user.updated", Generic { omit: NONE }),
    ("user.deleted", Generic { omit: NONE }),
    ("user.deprovisioned", Generic { omit: NONE }),
    ("user.restored", Generic { omit: NONE }),
    ("user.renamed", Generic { omit: NONE }),
    ("user.enabled", Generic { omit: NONE }),
    ("user.disabled", Generic { omit: NONE }),
    ("user.calling_changed", Generic { omit: NONE }),
    ("user.contact_changed", Generic { omit: NONE }),
    ("user.signed_in", Generic { omit: NONE }),
    ("user.sign_in_failed", Generic { omit: NONE }),
    ("hoteling.login", Generic { omit: NONE }),
    ("hoteling.logout", Generic { omit: NONE }),
    ("hoteling.pin_locked", T("fcpHotelingPinLocked")),
    ("hoteling.pin_unlocked", Generic { omit: NONE }),
    ("registration.registered", Generic { omit: NONE }),
    ("registration.refreshed", Generic { omit: NONE }),
    ("registration.unregistered", Generic { omit: NONE }),
    ("registration.expired", Generic { omit: NONE }),
    ("registration.failed", Generic { omit: NONE }),
    ("voicemail.message_recorded", Generic { omit: NONE }),
    ("voicemail.transcribed", Generic { omit: &["transcription"] }),
    ("voicemail.message_deleted", Generic { omit: NONE }),
    ("voicemail.message_played", Generic { omit: NONE }),
    ("voicemail.mwi_updated", Generic { omit: NONE }),
    ("voicemail.mailbox_created", Generic { omit: NONE }),
    ("voicemail.mailbox_updated", Generic { omit: NONE }),
    ("voicemail.mailbox_deleted", Generic { omit: NONE }),
    ("voicemail.pin_locked", T("fcpVoicemailPinLocked")),
    ("voicemail.pin_unlocked", Generic { omit: NONE }),
    ("conference.participant_joined", Generic { omit: NONE }),
    ("conference.participant_left", Generic { omit: NONE }),
    ("conference.room_locked", Generic { omit: NONE }),
    ("conference.room_unlocked", Generic { omit: NONE }),
    ("conference.recording_started", Generic { omit: NONE }),
    ("conference.recording_stopped", Generic { omit: NONE }),
    ("conference.pin_failed", Generic { omit: NONE }),
    ("conference.room_destroyed", Generic { omit: NONE }),
    ("conference.meeting_created", Generic { omit: NONE }),
    ("conference.meeting_updated", Generic { omit: NONE }),
    ("conference.meeting_deleted", Generic { omit: NONE }),
    ("conference.meeting_started", Generic { omit: NONE }),
    ("conference.meeting_ended", Generic { omit: NONE }),
    ("conference.dial_out_invited", Generic { omit: NONE }),
    ("conference.dial_out_failed", T("fcpConferenceDialOutFailed")),
    ("conference.video_state_changed", Generic { omit: NONE }),
    ("conference.content_started", Generic { omit: NONE }),
    ("conference.content_stopped", Generic { omit: NONE }),
    ("conference.video_overload", T("fcpConferenceVideoOverload")),
    ("conference.video_layout_changed", Generic { omit: NONE }),
    ("conference.active_speaker_changed", Generic { omit: NONE }),
    ("conference.hand_raised", Generic { omit: NONE }),
    ("conference.hand_lowered", Generic { omit: NONE }),
    ("conference.stage_joined", Generic { omit: NONE }),
    ("conference.stage_left", Generic { omit: NONE }),
    ("conference.question_asked", Generic { omit: NONE }),
    ("conference.question_published", Generic { omit: NONE }),
    ("conference.question_answered", Generic { omit: NONE }),
    ("conference.question_dismissed", Generic { omit: NONE }),
    ("conference.chat_deleted", Generic { omit: NONE }),
    ("conference.chat_muted", Generic { omit: NONE }),
    ("conference.webinar_live", Generic { omit: NONE }),
    ("conference.webinar_ended", Generic { omit: NONE }),
    ("conference.rtmp_live", Generic { omit: NONE }),
    ("conference.rtmp_failed", T("fcpStreamPushFailed")),
    ("queue.caller_enqueued", Generic { omit: NONE }),
    ("queue.caller_dequeued", Generic { omit: NONE }),
    ("queue.caller_abandoned", Generic { omit: NONE }),
    ("queue.caller_overflowed", Generic { omit: NONE }),
    ("queue.agent_logged_in", Generic { omit: NONE }),
    ("queue.agent_logged_out", Generic { omit: NONE }),
    ("queue.agent_state_changed", Generic { omit: NONE }),
    ("queue.agent_kicked", Generic { omit: NONE }),
    ("queue.callback_initiated", Generic { omit: NONE }),
    ("queue.stats_snapshot", NotATrap("periodic statistics: /metrics and the agent's counters carry them")),
    ("queue.caller_transferred", Generic { omit: NONE }),
    ("queue.supervisor_joined", Generic { omit: NONE }),
    ("queue.supervisor_left", Generic { omit: NONE }),
    ("queue.callback_attempted", Generic { omit: NONE }),
    ("queue.callback_completed", Generic { omit: NONE }),
    ("queue.callback_failed", Generic { omit: NONE }),
    ("queue.service_level_warning", T("fcpQueueServiceLevelLow")),
    ("queue.service_level_recovered", T("fcpQueueServiceLevelRecovered")),
    ("queue.queue_draining", Generic { omit: NONE }),
    ("queue.queue_drained", Generic { omit: NONE }),
    ("queue.campaign_call_placed", Generic { omit: NONE }),
    ("queue.campaign_call_connected", Generic { omit: NONE }),
    ("queue.campaign_call_failed", Generic { omit: NONE }),
    ("presence.status_changed", Generic { omit: NONE }),
    ("presence.watcher_added", Generic { omit: NONE }),
    ("presence.watcher_removed", Generic { omit: NONE }),
    ("presence.publish_received", Generic { omit: NONE }),
    ("presence.dialog_changed", Generic { omit: NONE }),
    ("presence.user_changed", Generic { omit: NONE }),
    ("presence.user_call", Generic { omit: NONE }),
    ("presence.publish_expiry_warning", Generic { omit: NONE }),
    ("presence.publish_expired", Generic { omit: NONE }),
    ("line.appearance_changed", Generic { omit: NONE }),
    ("sip.message_captured", NotATrap("a SIP trace's raw messages, credentials and bodies included: the trace viewer is their place")),
    ("billing.call_rated", Generic { omit: NONE }),
    ("billing.balance_changed", Generic { omit: NONE }),
    ("billing.balance_low", T("fcpBalanceLow")),
    ("billing.balance_recovered", T("fcpBalanceRecovered")),
    ("billing.balance_depleted", T("fcpBalanceDepleted")),
    ("billing.call_rejected", Generic { omit: NONE }),
    ("billing.call_cut_off", Generic { omit: NONE }),
    ("cdr.written", Generic { omit: NONE }),
    ("cdr.archived", Generic { omit: NONE }),
    ("trunk.registered", T("fcpTrunkRegistered")),
    ("trunk.registration_failed", T("fcpTrunkRegistrationFailed")),
    ("trunk.health_changed", RaiseOrClear { raise: "fcpTrunkDown", clear: "fcpTrunkUp" }),
    ("compliance.hold_placed", Generic { omit: NONE }),
    ("compliance.hold_released", Generic { omit: NONE }),
    ("compliance.subject_request_completed", Generic { omit: NONE }),
    ("speech.cap_near", T("fcpSpeechCapNear")),
    ("speech.cap_cleared", T("fcpSpeechCapCleared")),
    ("speech.cap_reached", T("fcpSpeechCapReached")),
    ("pstn.number_bought", Generic { omit: NONE }),
    ("pstn.number_failed", T("fcpPstnNumberFailed")),
    ("pstn.number_released", Generic { omit: NONE }),
    ("pstn.connection_drifted", T("fcpPstnConnectionDrifted")),
    ("pstn.account_failing", T("fcpPstnAccountFailing")),
    ("pstn.emergency_registration_failed", T("fcpPstnEmergencyRegistrationFailed")),
];

/// The trap named `name`.
pub fn trap(name: &str) -> Option<&'static Trap> {
    TRAPS.iter().find(|t| t.name == name)
}

/// The object named `name`.
pub fn object(name: &str) -> Option<&'static TrapObject> {
    OBJECTS.iter().find(|o| o.name == name)
}

/// The trap the events server's emitter sends for one event of
/// `event_type`, given whether its condition holds (`raised`, for an
/// event that both raises and clears): `None` when another sender sends
/// it, or it is the generic notification, or no trap.
pub fn emitted_trap(event_type: &str, raised: bool) -> Option<&'static Trap> {
    let name = match for_event(event_type)? {
        EventTrap::Trap(name) => name,
        EventTrap::RaiseOrClear { raise, clear } => {
            if raised {
                raise
            } else {
                clear
            }
        }
        EventTrap::Generic { .. } | EventTrap::NotATrap(_) => return None,
    };
    trap(name).filter(|t| t.sender == Sender::Emitter)
}

/// What becomes of the event type `event_type`.
pub fn for_event(event_type: &str) -> Option<EventTrap> {
    EVENTS
        .iter()
        .find(|(t, _)| *t == event_type)
        .map(|(_, e)| *e)
}

/// Whether the default filter sends `event_type`'s generic notification.
pub fn sent_by_default(event_type: &str) -> bool {
    let family = event_type.split('.').next().unwrap_or("");
    !QUIET_FAMILIES.contains(&family)
}

/// The OID of an object, `fcpTrapObjects.<number>`, instance `.0`.
pub fn object_oid(name: &str) -> Option<Vec<u32>> {
    object(name).map(|o| {
        let mut oid = crate::fcp_mib();
        oid.extend([1, 1, o.number, 0]);
        oid
    })
}
