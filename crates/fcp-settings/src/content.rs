//! Content that a node's first import moves out of its file into a table of
//! its own (`docs/CONFIGURATION_IN_DATABASE.md` §2.9, C9).
//!
//! Settings are values; content is records a deployment edits one at a
//! time (trunks, queues, …). Each group moves in its own phase. Once a
//! group has moved, the import at a node's first start takes the node's
//! records of it to their table, and from then on the node builds from the
//! table: the same records left in the file are drift, reported and not
//! applied, as a store key is (§2.7).
//!
//! The move is once per node and group, recorded as an import under
//! [`once`], so a node that imported its settings before the group moved
//! (an upgrade) moves its records at its next start.

/// The table a group of records moves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// `[[trunks]]` → `trunks`, as platform trunks for the node's kind
    /// (C9a).
    Trunks,
    /// `[queue.queues.*]` → `queue_configs`, in the node's default tenant
    /// (C9b).
    Queues,
    /// `[pbx.hunt_groups]` → `hunt_groups`, in each group's `tenant` or the
    /// node's default tenant (C9c).
    HuntGroups,
    /// `[pbx.pickup_groups]` → `pickup_groups`, in the node's default
    /// tenant (C9c).
    PickupGroups,
    /// `[pbx.cmc]` → the `cmc` rule of `account_code_policies` and its
    /// codes in `client_matter_codes`, in the node's default tenant
    /// (C9c2).
    MatterCodes,
    /// `[pbx.fac]` → the `fac` rule of `account_code_policies` and its
    /// codes in `authorization_codes`, sealed, in the node's default tenant
    /// (C9c2).
    AuthorizationCodes,
    /// `[core.header_manipulation] rules` (SBC) and `[header_manipulation]
    /// rules` (call manager) → the platform's `header_rules`, named by
    /// trunks (C9d).
    HeaderRules,
    /// `[core.security] signaling_acl` (SBC) and `[security] acl` (call
    /// manager) → the platform's `sip_source_rules`, as access rules naming
    /// the node's kind (C9d2).
    AccessRules,
    /// `[push] apns`, `fcm` and `relay` (call manager, registrar) → the
    /// platform's `push_apps`, secrets sealed (C9e).
    PushApps,
    /// `[[tts.providers]]` and `[stt.providers]` (TTS server) → platform
    /// rows of `speech_accounts`, secrets sealed (C9e).
    SpeechProviders,
    /// `[core.siprec] servers` (SBC) → the platform's `siprec`, as servers
    /// (C9d3).
    SiprecServers,
    /// `[core.siprec] rules` (SBC) → the platform's `siprec`, as selective
    /// recording rules (C9d3).
    SiprecRules,
    /// `[events] webhooks` (call manager) → the platform's rows of
    /// `webhook_endpoints` (no tenant), secrets sealed (C9f1).
    PlatformWebhooks,
    /// `[core.lcr] routes` (SBC) → the platform's rows of `lcr_routes` (no
    /// tenant), each naming a platform trunk by id (C9f1).
    LcrRoutes,
    /// `[flows] routes` (IVR) → numbers' destinations: each number in
    /// `phone_numbers` with a line binding of type `ivr` naming the flow
    /// (C9f2).
    FlowRoutes,
    /// `[voicemail] routes` (voicemail server) → numbers' destinations:
    /// each number with a line binding of type `voicemail` owned by the
    /// mailbox's owner (C9f2).
    VoicemailRoutes,
    /// The WebRTC gateway's `[e911]` lists → the tenants' `emergency_configs`,
    /// which the gateway classifies by together: the move checks that they
    /// hold every entry and writes nothing (C9f2).
    EmergencyNumbers,
}

impl Table {
    pub fn as_str(self) -> &'static str {
        match self {
            Table::Trunks => "trunks",
            Table::Queues => "queue_configs",
            Table::PushApps => "push_apps",
            Table::SpeechProviders => "speech_accounts",
            Table::HuntGroups => "hunt_groups",
            Table::PickupGroups => "pickup_groups",
            Table::MatterCodes => "client_matter_codes",
            Table::AuthorizationCodes => "authorization_codes",
            Table::HeaderRules => "header_rules",
            Table::AccessRules => "sip_source_rules",
            Table::SiprecServers | Table::SiprecRules => "siprec",
            Table::PlatformWebhooks => "webhook_endpoints",
            Table::LcrRoutes => "lcr_routes",
            Table::FlowRoutes | Table::VoicemailRoutes => "line_bindings",
            Table::EmergencyNumbers => "emergency_configs",
        }
    }
}

/// One group of records a kind of node keeps in its file under `key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub kind: &'static str,
    /// The key, dotted as the file nests it.
    pub key: &'static str,
    pub table: Table,
    /// Keys the node sends with the records, as its file or import file
    /// sets them, for the admin to place them by (the queues' tenant).
    pub context: &'static [&'static str],
}

/// Every group moved so far.
pub const MOVED: &[Moved] = &[
    Moved {
        kind: "call-manager",
        key: "trunks",
        table: Table::Trunks,
        context: &[],
    },
    Moved {
        kind: "sbc",
        key: "core.trunks",
        table: Table::Trunks,
        context: &[],
    },
    Moved {
        kind: "conference",
        key: "trunks",
        table: Table::Trunks,
        context: &[],
    },
    Moved {
        kind: "ivr",
        key: "trunks",
        table: Table::Trunks,
        context: &[],
    },
    Moved {
        kind: "voicemail",
        key: "trunks",
        table: Table::Trunks,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "queue.queues",
        table: Table::Queues,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "call-manager",
        key: "pbx.hunt_groups",
        table: Table::HuntGroups,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "call-manager",
        key: "pbx.pickup_groups",
        table: Table::PickupGroups,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "call-manager",
        key: "pbx.cmc",
        table: Table::MatterCodes,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "call-manager",
        key: "pbx.fac",
        table: Table::AuthorizationCodes,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "sbc",
        key: "core.header_manipulation.rules",
        table: Table::HeaderRules,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "header_manipulation.rules",
        table: Table::HeaderRules,
        context: &[],
    },
    Moved {
        kind: "sbc",
        key: "core.security.signaling_acl",
        table: Table::AccessRules,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "security.acl",
        table: Table::AccessRules,
        context: &[],
    },
    Moved {
        kind: "sbc",
        key: "core.siprec.servers",
        table: Table::SiprecServers,
        context: &[],
    },
    Moved {
        kind: "sbc",
        key: "core.siprec.rules",
        table: Table::SiprecRules,
        context: &[],
    },
    Moved {
        kind: "tts",
        key: "tts.providers",
        table: Table::SpeechProviders,
        context: &[],
    },
    Moved {
        kind: "tts",
        key: "stt.providers",
        table: Table::SpeechProviders,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "push.apns",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "push.fcm",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "push.relay",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "registrar",
        key: "push.apns",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "registrar",
        key: "push.fcm",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "registrar",
        key: "push.relay",
        table: Table::PushApps,
        context: &[],
    },
    Moved {
        kind: "call-manager",
        key: "events.webhooks",
        table: Table::PlatformWebhooks,
        context: &[],
    },
    // After the SBC's trunks, which its routes name: a node's groups move
    // in this order.
    Moved {
        kind: "sbc",
        key: "core.lcr.routes",
        table: Table::LcrRoutes,
        context: &[],
    },
    Moved {
        kind: "ivr",
        key: "flows.routes",
        table: Table::FlowRoutes,
        context: &["service.default_tenant_id"],
    },
    Moved {
        kind: "voicemail",
        key: "voicemail.routes",
        table: Table::VoicemailRoutes,
        context: &[],
    },
    Moved {
        kind: "webrtc-gateway",
        key: "e911.emergency_numbers",
        table: Table::EmergencyNumbers,
        context: &[],
    },
    Moved {
        kind: "webrtc-gateway",
        key: "e911.test_numbers",
        table: Table::EmergencyNumbers,
        context: &[],
    },
    Moved {
        kind: "webrtc-gateway",
        key: "e911.dial_prefixes",
        table: Table::EmergencyNumbers,
        context: &[],
    },
];

/// The fields of a record under `key` that name a file on the node, and
/// the field its contents go in: the node reads them before it sends the
/// records, as the admin cannot (C9e: an APNs `.p8` key, a service
/// account's JSON).
pub fn inlined_files(key: &str) -> &'static [(&'static str, &'static str)] {
    match key {
        "push.apns" => &[("key_file", "key")],
        "push.fcm" => &[("service_account_file", "service_account")],
        _ => &[],
    }
}

/// The groups a node of `kind` moves.
pub fn moved_for(kind: &str) -> impl Iterator<Item = &'static Moved> + '_ {
    MOVED.iter().filter(move |m| m.kind == kind)
}

/// The `once` name a node's move of `key` is recorded under.
pub fn once(kind: &str, node: &str, key: &str) -> String {
    format!("node-content:{kind}:{node}:{key}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Apply;

    #[test]
    fn every_moved_key_is_content_in_the_catalog() {
        for m in MOVED {
            let service =
                crate::service(m.kind).unwrap_or_else(|| panic!("{} is a service", m.kind));
            let setting = service
                .settings()
                .unwrap()
                .into_iter()
                .find(|s| s.key == m.key)
                .unwrap_or_else(|| panic!("{} sets {}", m.kind, m.key));
            assert!(
                matches!(setting.apply, Apply::Content(_)),
                "{} {} is content",
                m.kind,
                m.key
            );
        }
    }
}
