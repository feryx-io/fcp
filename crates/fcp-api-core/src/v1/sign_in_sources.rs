//! Where failed web sign-ins come from (`docs/SIGN_IN_SECURITY.md` §2.4).
//!
//! Two counts, kept in the admin's memory:
//!
//! - **Per name**: the addresses a name's failures came from, so a lockout
//!   can say where the tries were made.
//! - **Per address**: failures of any names within `source_window_secs`;
//!   `max_failed_per_source` of them block the address from signing in for
//!   `source_block_secs`. One address trying many names (each below an
//!   account's limit) is stopped this way.
//!
//! Lost on restart, like `unknown_accounts`: the lockouts themselves are
//! kept in Postgres when they happen.

use std::collections::VecDeque;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use dashmap::DashMap;
use fcp_core::sign_in_security::WebLockoutSettings;
use fcp_core::TenantId;

/// Addresses kept per name, and names kept per address.
const KEEP: usize = 10;
/// Entries beyond this are swept of the ones gone quiet.
const SWEEP_ABOVE: usize = 10_000;
/// A name's addresses are forgotten after this long without a failure.
const NAME_QUIET: Duration = Duration::from_secs(86_400);

#[derive(Debug, Clone)]
struct NameSources {
    ips: VecDeque<String>,
    last: SystemTime,
}

#[derive(Debug, Clone)]
struct SourceTries {
    failures: u32,
    window_start: SystemTime,
    usernames: VecDeque<String>,
    blocked_until: Option<SystemTime>,
    blocked_failures: u32,
}

static NAMES: LazyLock<DashMap<(Option<TenantId>, String), NameSources>> =
    LazyLock::new(DashMap::new);
static SOURCES: LazyLock<DashMap<String, SourceTries>> = LazyLock::new(DashMap::new);

fn name_key(tenant: Option<&TenantId>, username: &str) -> (Option<TenantId>, String) {
    (tenant.copied(), username.trim().to_lowercase())
}

fn push_distinct(list: &mut VecDeque<String>, value: &str) {
    list.retain(|v| v != value);
    list.push_back(value.to_string());
    while list.len() > KEEP {
        list.pop_front();
    }
}

/// Note that `username` failed from `ip`.
pub fn note_name(tenant: Option<&TenantId>, username: &str, ip: &str, now: SystemTime) {
    if NAMES.len() > SWEEP_ABOVE {
        NAMES.retain(|_, n| n.last + NAME_QUIET > now);
    }
    let mut entry = NAMES
        .entry(name_key(tenant, username))
        .or_insert_with(|| NameSources {
            ips: VecDeque::new(),
            last: now,
        });
    if entry.last + NAME_QUIET <= now {
        entry.ips.clear();
    }
    push_distinct(&mut entry.ips, ip);
    entry.last = now;
}

/// The addresses `username`'s failures came from, most recent last.
pub fn name_sources(tenant: Option<&TenantId>, username: &str) -> Vec<String> {
    NAMES
        .get(&name_key(tenant, username))
        .map(|n| n.ips.iter().cloned().collect())
        .unwrap_or_default()
}

/// Forget a name's addresses (its count started again).
pub fn forget_name(tenant: Option<&TenantId>, username: &str) {
    NAMES.remove(&name_key(tenant, username));
}

/// When `ip` may sign in again, if it is blocked now.
pub fn blocked_until(ip: &str, now: SystemTime) -> Option<SystemTime> {
    SOURCES
        .get(ip)
        .and_then(|s| s.blocked_until)
        .filter(|until| now < *until)
}

/// An address blocked by this failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub failures: u32,
    pub usernames: Vec<String>,
    pub until: SystemTime,
}

/// Count a failed sign-in for `username` from `ip`: `Some` when it blocks
/// the address.
pub fn fail(
    ip: &str,
    username: &str,
    limits: &WebLockoutSettings,
    now: SystemTime,
) -> Option<Blocked> {
    if limits.max_failed_per_source == 0 {
        return None;
    }
    let window = Duration::from_secs(limits.source_window_secs);
    if SOURCES.len() > SWEEP_ABOVE {
        SOURCES.retain(|_, s| {
            s.blocked_until.is_some_and(|u| now < u) || s.window_start + window > now
        });
    }
    let mut entry = SOURCES
        .entry(ip.to_string())
        .or_insert_with(|| SourceTries {
            failures: 0,
            window_start: now,
            usernames: VecDeque::new(),
            blocked_until: None,
            blocked_failures: 0,
        });
    let tries = entry.value_mut();
    if tries.blocked_until.is_some_and(|u| now < u) {
        return None;
    }
    if tries.blocked_until.is_some() || tries.window_start + window <= now {
        tries.failures = 0;
        tries.window_start = now;
        tries.usernames.clear();
        tries.blocked_until = None;
    }
    tries.failures += 1;
    push_distinct(&mut tries.usernames, username.trim());
    if tries.failures >= limits.max_failed_per_source {
        let until = now + Duration::from_secs(limits.source_block_secs);
        tries.blocked_until = Some(until);
        tries.blocked_failures = tries.failures;
        return Some(Blocked {
            failures: tries.failures,
            usernames: tries.usernames.iter().cloned().collect(),
            until,
        });
    }
    None
}

/// An address blocked now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedSource {
    pub ip: String,
    pub failures: u32,
    pub usernames: Vec<String>,
    pub until: SystemTime,
}

/// Every address blocked now, longest blocked first.
pub fn blocked(now: SystemTime) -> Vec<BlockedSource> {
    let mut list: Vec<BlockedSource> = SOURCES
        .iter()
        .filter_map(|s| {
            let until = s.blocked_until.filter(|u| now < *u)?;
            Some(BlockedSource {
                ip: s.key().clone(),
                failures: s.blocked_failures,
                usernames: s.usernames.iter().cloned().collect(),
                until,
            })
        })
        .collect();
    list.sort_by(|a, b| a.until.cmp(&b.until).then(a.ip.cmp(&b.ip)));
    list
}

/// Lift an address's block: `true` when it was blocked.
pub fn unblock(ip: &str, now: SystemTime) -> bool {
    match SOURCES.remove(ip) {
        Some((_, s)) => s.blocked_until.is_some_and(|u| now < u),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(max: u32) -> WebLockoutSettings {
        WebLockoutSettings {
            max_failed_per_source: max,
            source_window_secs: 900,
            source_block_secs: 1800,
            ..Default::default()
        }
    }

    #[test]
    fn an_address_trying_many_names_is_blocked_and_lifted() {
        let ip = "198.51.100.71";
        let t0 = SystemTime::now();
        for n in 0..2 {
            assert_eq!(fail(ip, &format!("name{n}"), &limits(3), t0), None);
        }
        let b = fail(ip, "name2", &limits(3), t0).expect("blocked");
        assert_eq!(b.failures, 3);
        assert_eq!(b.usernames, ["name0", "name1", "name2"]);
        assert!(blocked_until(ip, t0).is_some());
        assert!(blocked(t0).iter().any(|s| s.ip == ip));
        // A failure while blocked does not extend it.
        assert_eq!(fail(ip, "name3", &limits(3), t0), None);
        assert!(unblock(ip, t0));
        assert!(blocked_until(ip, t0).is_none());
        assert!(!unblock(ip, t0));
    }

    #[test]
    fn a_window_gone_by_starts_again_and_zero_is_off() {
        let ip = "198.51.100.72";
        let t0 = SystemTime::now();
        assert_eq!(fail(ip, "a", &limits(2), t0), None);
        let later = t0 + Duration::from_secs(901);
        assert_eq!(fail(ip, "a", &limits(2), later), None);
        assert!(fail(ip, "a", &limits(2), later).is_some());
        let off = "198.51.100.73";
        for _ in 0..50 {
            assert_eq!(fail(off, "a", &limits(0), t0), None);
        }
    }

    #[test]
    fn a_name_keeps_the_addresses_it_failed_from() {
        let t = TenantId::new();
        let now = SystemTime::now();
        note_name(Some(&t), "Dave", "203.0.113.1", now);
        note_name(Some(&t), "dave", "203.0.113.2", now);
        note_name(Some(&t), "dave", "203.0.113.1", now);
        assert_eq!(
            name_sources(Some(&t), "DAVE"),
            ["203.0.113.2", "203.0.113.1"]
        );
        assert!(name_sources(None, "dave").is_empty());
        forget_name(Some(&t), "dave");
        assert!(name_sources(Some(&t), "dave").is_empty());
    }
}
