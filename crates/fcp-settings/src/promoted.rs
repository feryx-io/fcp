//! Keys the store took after nodes had imported their files
//! (`docs/CONFIGURATION_IN_DATABASE.md` C3a, the import).
//!
//! A node imports its file once (`docs/CONFIGURATION_IN_DATABASE.md` §2.9);
//! from then, a store key its file still sets is drift: reported, never
//! applied. A key that was bootstrap (read from the file) or never read
//! when the node imported was left out of that import, so when a release
//! makes it a store key the node would lose the value it ran on: the
//! admin's `cluster.redis_url` did, at v0.25.810. Each such key is listed
//! here with the release that promoted it. Until a node's import of the
//! release's keys is recorded, its file's value stands; the node asks for
//! that import, the admin writes what its file sets by §2.7's rules (a
//! value already in the store stands, a different one is a conflict), and
//! the import is recorded once per node and release.

/// A key that became a store key in `since`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Promoted {
    pub kind: &'static str,
    pub key: &'static str,
    /// The release that made it a store key.
    pub since: &'static str,
}

const fn p(kind: &'static str, key: &'static str, since: &'static str) -> Promoted {
    Promoted { kind, key, since }
}

/// Every key promoted since the store held nodes' settings, oldest first.
pub const PROMOTED: &[Promoted] = &[
    // The settings audit's U2–U4 (v0.25.806–810): keys written and never
    // read until then, and the admin's Redis.
    p("admin", "cluster.redis_url", "0.25.810"),
    p("api-gateway", "redis.connection_timeout", "0.25.810"),
    p("jobs", "redis.connection_timeout", "0.25.810"),
    p("call-manager", "b2bua.max_forwards", "0.25.810"),
    p(
        "call-manager",
        "b2bua.transfer.max_transfer_depth",
        "0.25.810",
    ),
    p(
        "call-manager",
        "b2bua.transfer.validate_refer_to",
        "0.25.810",
    ),
    p("call-manager", "media.codecs", "0.25.810"),
    p(
        "call-manager",
        "presence.publish_rate_limit_per_aor",
        "0.25.810",
    ),
    p(
        "call-manager",
        "presence.subscribe_rate_limit_per_aor",
        "0.25.810",
    ),
    p("call-manager", "registrar.default_expires", "0.25.810"),
    p("call-manager", "registrar.max_expires", "0.25.810"),
    p("call-manager", "registrar.min_expires", "0.25.810"),
    p("call-manager", "stir_shaken.signing_cert_path", "0.25.810"),
    p("conference", "b2bua.max_forwards", "0.25.810"),
    p(
        "conference",
        "b2bua.transfer.max_transfer_depth",
        "0.25.810",
    ),
    p("conference", "b2bua.transfer.validate_refer_to", "0.25.810"),
    p("events", "websocket.max_message_size", "0.25.810"),
    p("ivr", "b2bua.max_forwards", "0.25.810"),
    p("ivr", "b2bua.transfer.max_transfer_depth", "0.25.810"),
    p("ivr", "b2bua.transfer.validate_refer_to", "0.25.810"),
    p("ivr", "media.codecs", "0.25.810"),
    p("media", "service.shutdown_timeout_secs", "0.25.810"),
    p("presence", "presence.max_subscriptions", "0.25.810"),
    p("registrar", "registrar.default_expires", "0.25.810"),
    p("registrar", "registrar.max_expires", "0.25.810"),
    p("registrar", "registrar.min_expires", "0.25.810"),
    p("sbc", "core.b2bua.max_forwards", "0.25.810"),
    p("sbc", "core.b2bua.transfer.max_transfer_depth", "0.25.810"),
    p("sbc", "core.b2bua.transfer.validate_refer_to", "0.25.810"),
    p("sbc", "core.metrics.max_source_ip_entries", "0.25.810"),
    p("sbc", "core.metrics.per_source_ip_metrics", "0.25.810"),
    p("sbc", "core.security.max_tracked_sources", "0.25.810"),
    p("sbc", "core.stir_shaken.signing_cert_path", "0.25.810"),
    p("sbc", "core.transports", "0.25.810"),
    p("voicemail", "b2bua.max_forwards", "0.25.810"),
    p("voicemail", "b2bua.transfer.max_transfer_depth", "0.25.810"),
    p("voicemail", "b2bua.transfer.validate_refer_to", "0.25.810"),
    p("voicemail", "media.codecs", "0.25.810"),
    p(
        "webrtc-gateway",
        "service.shutdown_timeout_secs",
        "0.25.810",
    ),
];

/// The keys `kind` promoted.
pub fn promoted_for(kind: &str) -> impl Iterator<Item = &'static Promoted> + '_ {
    PROMOTED.iter().filter(move |p| p.kind == kind)
}

/// The releases that promoted keys of `kind`, oldest first.
pub fn releases_for(kind: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for p in promoted_for(kind) {
        if !out.contains(&p.since) {
            out.push(p.since);
        }
    }
    out
}

/// The `once` name a node's import of `since`'s promoted keys is recorded
/// under.
pub fn once(kind: &str, node: &str, since: &str) -> String {
    format!("node-promoted:{kind}:{node}:{since}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_promoted_key_is_a_store_key_of_its_service() {
        for p in PROMOTED {
            let service =
                crate::service(p.kind).unwrap_or_else(|| panic!("{} is not a service", p.kind));
            let keys = crate::delivery::Keys::of(&service).unwrap();
            assert!(
                keys.keys.iter().any(|k| k.key == p.key),
                "{} {} is not a store key",
                p.kind,
                p.key
            );
        }
    }

    #[test]
    fn a_release_is_named_once_per_kind() {
        assert_eq!(releases_for("sbc"), vec!["0.25.810"]);
        assert!(releases_for("backup").is_empty());
        assert_eq!(
            once("admin", "admin-1", "0.25.810"),
            "node-promoted:admin:admin-1:0.25.810"
        );
    }
}
