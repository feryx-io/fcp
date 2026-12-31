//! Blocking a source that keeps failing digest authentication
//! (`docs/EDGE_SECURITY.md` §2.8).
//!
//! The per-source rate bounds how fast one address may talk, not what it
//! says. On D8 a credential scanner sent one node 35 million REGISTERs in
//! 17 days, about 24 a second and so under the rate, guessing passwords
//! for names it made up. Every one was parsed, looked up and answered.
//!
//! A source that fails authentication `max_failures` times within a minute
//! is blocked for `block_secs`: the SIP transport drops every message from
//! it unread, before the rate limiter and the parser, and closes its TCP,
//! TLS and WebSocket connections as they are accepted (siphon-transport's
//! `set_ingress_block`, asking [`admit`]). It is told nothing.
//!
//! What counts as a failure is narrow, because a block refuses everything
//! behind an address — a whole office behind one NAT:
//!
//! - Only credentials that answer a challenge **this node issued** and that
//!   is still live. A request with no credentials is the first half of every
//!   ordinary sign-in, and a nonce from elsewhere could come from anywhere.
//!   Holding a nonce of ours means the source received our 401, so a forged
//!   UDP source address cannot get a stranger's phone blocked.
//! - Wrong credentials: a digest that does not match, a user who does not
//!   exist, another realm. Right credentials on a stale nonce are not a
//!   failure.
//! - Never a source exempt from the per-source rate (`crate::ingress`): an
//!   SBC, a trunk, a trusted edge or another node carries other people's
//!   traffic, and one of them mistyping a password must not cut off the
//!   rest.
//!
//! A phone with a wrong password retries every few minutes at most, which is
//! far below the default of 20 failures a minute.
//!
//! An address another account signed in from within the last day is shared
//! — a home or an office behind one NAT — and is counted by name instead
//! (`docs/SIGN_IN_SECURITY.md` §2.6). A phone there with an old password
//! holds only its own name at that address: that name's requests from it
//! are refused unread until the hold ends, while every other phone there
//! goes on, and a hold never counts toward the address's blocks or a deny
//! rule. Many names failing there at once is still a scanner, and blocks
//! the address as anywhere else.

use dashmap::DashMap;
use fcp_core::sign_in_security::{
    unix, AuthBlockControl, BlockReason, BlockRecord, RuleAction, SipBlockSettings, SourceRule,
};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};
use tracing::{info, warn};

/// Failed authentications in a minute from one source before it is
/// blocked, when the configuration says nothing.
pub const DEFAULT_MAX_AUTH_FAILURES: u32 = 20;

/// How long a source stays blocked, when the configuration says nothing.
pub const DEFAULT_AUTH_BLOCK_SECS: u64 = 900;

/// For serde: [`DEFAULT_MAX_AUTH_FAILURES`].
pub fn default_max_auth_failures() -> u32 {
    DEFAULT_MAX_AUTH_FAILURES
}

/// For serde: [`DEFAULT_AUTH_BLOCK_SECS`].
pub fn default_auth_block_secs() -> u64 {
    DEFAULT_AUTH_BLOCK_SECS
}

/// Sources counted at once. Reaching it drops the counts that have aged
/// out; a flood of distinct sources each failing once costs no more.
const MAX_TRACKED: usize = 100_000;

/// Distinct usernames kept per source's window, and their longest.
const MAX_USERNAMES: usize = 10;
const MAX_USERNAME_LEN: usize = 64;

/// How long a sign-in marks its address as shared (§2.6).
pub const SHARED_ADDRESS_SECS: u64 = 86_400;

/// Distinct names failing at a shared address within a window that make it
/// a scanner's, blocked as any other address.
pub const MAX_NAMES_AT_SHARED_ADDRESS: usize = 5;

/// Blocks waiting for the Redis loop, at most (a node without one keeps
/// only the latest).
const MAX_PENDING: usize = 1000;

/// The longest block the configuration may ask for: a day.
pub const MAX_AUTH_BLOCK_SECS: u64 = 86_400;

/// Check the two settings, so a typo is a startup error.
pub fn validate(max_failures: u32, block_secs: u64) -> Result<(), String> {
    if max_failures != 0 && !(1..=MAX_AUTH_BLOCK_SECS).contains(&block_secs) {
        return Err(format!(
            "auth_block_secs must be between 1 and {MAX_AUTH_BLOCK_SECS}"
        ));
    }
    Ok(())
}

/// One source's failures in its current window.
struct Window {
    since: Instant,
    count: u32,
    usernames: Vec<String>,
    realm: Option<String>,
}

/// One source's blocks within the repeat window, this node's and the
/// shared ones it has heard of (`docs/SIGN_IN_SECURITY.md` §2.1).
#[derive(Default)]
struct Strikes {
    /// When each block was noted, unix seconds, oldest first.
    at: Vec<u64>,
    /// The end of the latest block noted, so a shared block heard again on
    /// every tick (or this node's own, echoed back) counts once.
    last_until: u64,
}

/// One process's counts and blocks.
pub struct AuthBlock {
    enabled: AtomicBool,
    max_failures: AtomicU32,
    window_secs: AtomicU64,
    block_secs: AtomicU64,
    /// The settings escalation reads (`repeat_window_secs`, `escalate`).
    settings: RwLock<SipBlockSettings>,
    /// Earlier blocks per source, for escalation.
    strikes: DashMap<IpAddr, Strikes>,
    /// Failures in the current window, per source.
    failures: DashMap<IpAddr, Window>,
    /// Challenges left unanswered in the current window, per source.
    unanswered: DashMap<IpAddr, Window>,
    /// INVITEs refused for naming no trunk in the current window, per source.
    no_trunk: DashMap<IpAddr, Window>,
    /// Blocked sources — this node's and, shared, every node's — and when
    /// each block ends.
    blocked: DashMap<IpAddr, Instant>,
    /// When an account last signed in from each address (§2.6).
    signed_in: DashMap<IpAddr, Instant>,
    /// At a shared address, failures and unanswered challenges per name.
    name_counts: DashMap<(IpAddr, String), Window>,
    /// Names held at a shared address, and when each hold ends.
    held: DashMap<(IpAddr, String), Instant>,
    /// When each name was held at an address, for escalation.
    held_before: DashMap<(IpAddr, String), Vec<Instant>>,
    holds_total: AtomicU64,
    /// Blocks made here and not yet handed to the Redis loop.
    pending: Mutex<Vec<BlockRecord>>,
    /// Allow and deny rules (`docs/SIGN_IN_SECURITY.md` §2).
    rules: RwLock<Vec<SourceRule>>,
    blocks_total: AtomicU64,
    dropped_total: AtomicU64,
}

impl AuthBlock {
    /// A table with these settings, holding no blocks.
    pub fn new(settings: &SipBlockSettings) -> Self {
        let this = Self {
            enabled: AtomicBool::new(false),
            max_failures: AtomicU32::new(1),
            window_secs: AtomicU64::new(60),
            block_secs: AtomicU64::new(DEFAULT_AUTH_BLOCK_SECS),
            settings: RwLock::new(settings.clone()),
            strikes: DashMap::new(),
            failures: DashMap::new(),
            unanswered: DashMap::new(),
            no_trunk: DashMap::new(),
            blocked: DashMap::new(),
            signed_in: DashMap::new(),
            name_counts: DashMap::new(),
            held: DashMap::new(),
            held_before: DashMap::new(),
            holds_total: AtomicU64::new(0),
            pending: Mutex::new(Vec::new()),
            rules: RwLock::new(Vec::new()),
            blocks_total: AtomicU64::new(0),
            dropped_total: AtomicU64::new(0),
        };
        this.apply(settings);
        this
    }

    fn apply(&self, s: &SipBlockSettings) {
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
        self.enabled.store(s.enabled, Ordering::Relaxed);
        self.max_failures
            .store(s.max_failures.max(1), Ordering::Relaxed);
        self.window_secs
            .store(s.window_secs.max(1), Ordering::Relaxed);
        self.block_secs.store(
            s.block_secs.clamp(1, MAX_AUTH_BLOCK_SECS),
            Ordering::Relaxed,
        );
    }

    /// Note a block of `ip` ending at `until` (unix seconds) and return how
    /// many came before it within the repeat window; a block already noted
    /// (the same end, or an earlier one) is not counted again.
    fn strike(&self, ip: IpAddr, wall: u64, until: u64, keep: u64) -> Option<u32> {
        if self.strikes.len() >= MAX_TRACKED && !self.strikes.contains_key(&ip) {
            self.strikes
                .retain(|_, s| s.at.last().is_some_and(|t| wall.saturating_sub(*t) < keep));
            if self.strikes.len() >= MAX_TRACKED {
                return None;
            }
        }
        let mut entry = self.strikes.entry(ip).or_default();
        entry.at.retain(|t| wall.saturating_sub(*t) < keep);
        if until <= entry.last_until {
            return None;
        }
        let before = entry.at.len() as u32;
        entry.at.push(wall);
        entry.last_until = until;
        Some(before)
    }

    /// How many blocks of `ip` this node knows of within the repeat window.
    fn repeats(&self, ip: IpAddr, wall: u64, keep: u64) -> u32 {
        self.strikes.get(&ip).map_or(0, |s| {
            s.at.iter()
                .filter(|t| wall.saturating_sub(**t) < keep)
                .count() as u32
        })
    }

    fn window(&self) -> Duration {
        Duration::from_secs(self.window_secs.load(Ordering::Relaxed))
    }

    /// Whether blocking is on.
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// The rule for `ip` now, if one applies: a deny before an allow.
    fn rule_for(&self, ip: IpAddr) -> Option<RuleAction> {
        let now = SystemTime::now();
        let rules = self.rules.read().unwrap_or_else(|e| e.into_inner());
        let mut found = None;
        for rule in rules.iter().filter(|r| r.matches(ip, now)) {
            if rule.action == RuleAction::Deny {
                return Some(RuleAction::Deny);
            }
            found = Some(RuleAction::Allow);
        }
        found
    }

    /// Record a failed authentication from `ip` for `username` in `realm`;
    /// `true` when this one blocked it.
    pub fn note_failure(
        &self,
        ip: IpAddr,
        username: Option<&str>,
        realm: Option<&str>,
        now: Instant,
    ) -> bool {
        self.note(BlockReason::WrongCredentials, ip, username, realm, now)
    }

    /// Record a challenge `ip` was sent for a request that proved nothing:
    /// no credentials, or a nonce this node never issued (§2.2). A source
    /// that signs in has its count cleared ([`Self::note_signed_in`]), so
    /// only one that never answers reaches `max_unanswered`; `true` when this
    /// one blocked it.
    pub fn note_unanswered(&self, ip: IpAddr, username: Option<&str>, now: Instant) -> bool {
        self.note(BlockReason::Unanswered, ip, username, None, now)
    }

    /// Record an INVITE from `ip` refused because no trunk names it (§2.3),
    /// counted against `max_unanswered` in its own window; `true` when this
    /// one blocked it.
    pub fn note_no_trunk(&self, ip: IpAddr, username: Option<&str>, now: Instant) -> bool {
        self.note(BlockReason::NoTrunk, ip, username, None, now)
    }

    /// `ip` proved `username`'s password: whatever it left unanswered was a
    /// phone's first request, not a probe, and the address is shared for
    /// the next [`SHARED_ADDRESS_SECS`] (§2.6).
    pub fn note_signed_in(&self, ip: IpAddr, username: &str, now: Instant) {
        let ip = unmap(ip);
        self.unanswered.remove(&ip);
        self.name_counts.remove(&(ip, name_key(username)));
        if self.signed_in.len() >= MAX_TRACKED && !self.signed_in.contains_key(&ip) {
            self.signed_in.retain(|_, at| is_recent(*at, now));
            if self.signed_in.len() >= MAX_TRACKED {
                return;
            }
        }
        self.signed_in.insert(ip, now);
    }

    /// Whether an account signed in from `ip` lately (§2.6).
    fn is_shared(&self, ip: IpAddr, now: Instant) -> bool {
        self.signed_in
            .get(&ip)
            .is_some_and(|at| is_recent(*at, now))
    }

    /// Whether `username` is held at `ip` now (§2.6). A hold that has
    /// ended is lifted here.
    pub fn is_name_held(&self, ip: IpAddr, username: &str, now: Instant) -> bool {
        let key = (unmap(ip), name_key(username));
        let Some(until) = self.held.get(&key).map(|until| *until) else {
            return false;
        };
        if now < until {
            return true;
        }
        if self
            .held
            .remove_if(&key, |_, until| now >= *until)
            .is_some()
        {
            info!(source = %key.0, username = %key.1, "A name's hold at a shared address has ended");
        }
        false
    }

    /// Count `name` at the shared address `ip`, and hold it there when it
    /// reaches `max` within `window`. The address itself is never blocked
    /// by this.
    fn note_name(
        &self,
        reason: BlockReason,
        ip: IpAddr,
        name: String,
        window: Duration,
        max: u32,
        now: Instant,
    ) {
        let key = (ip, name);
        if self.name_counts.len() >= MAX_TRACKED && !self.name_counts.contains_key(&key) {
            self.name_counts
                .retain(|_, w| now.duration_since(w.since) < window);
            if self.name_counts.len() >= MAX_TRACKED {
                return;
            }
        }
        let count = {
            let mut entry = self
                .name_counts
                .entry(key.clone())
                .or_insert_with(|| Window {
                    since: now,
                    count: 0,
                    usernames: Vec::new(),
                    realm: None,
                });
            if now.duration_since(entry.since) >= window {
                entry.since = now;
                entry.count = 0;
            }
            entry.count += 1;
            entry.count
        };
        if count < max {
            return;
        }
        self.name_counts.remove(&key);
        let settings = self
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let keep = Duration::from_secs(settings.repeat_window_secs);
        let repeat = {
            let mut before = self.held_before.entry(key.clone()).or_default();
            before.retain(|at| now.saturating_duration_since(*at) < keep);
            let repeat = before.len() as u32;
            before.push(now);
            repeat
        };
        if self.held_before.len() > MAX_TRACKED {
            self.held_before.retain(|_, at| {
                at.last()
                    .is_some_and(|t| now.saturating_duration_since(*t) < keep)
            });
        }
        let hold = Duration::from_secs(
            SipBlockSettings {
                block_secs: self.block_secs.load(Ordering::Relaxed),
                ..settings
            }
            .block_secs_for(repeat),
        );
        self.held.insert(key.clone(), now + hold);
        self.holds_total.fetch_add(1, Ordering::Relaxed);
        warn!(
            source = %key.0,
            username = %key.1,
            reason = reason.as_str(),
            count,
            hold_secs = hold.as_secs(),
            repeat,
            "Holding a name at a shared address: it failed SIP authentication \
             too often from an address other accounts sign in from; that name's \
             requests from it are refused until the hold ends, the address is \
             not blocked"
        );
    }

    fn note(
        &self,
        reason: BlockReason,
        ip: IpAddr,
        username: Option<&str>,
        realm: Option<&str>,
        now: Instant,
    ) -> bool {
        let ip = unmap(ip);
        if !self.enabled()
            || self.is_blocked(ip, now)
            || crate::ingress::is_exempt(ip)
            || self.rule_for(ip).is_some()
        {
            return false;
        }
        // A name already held at a shared address is not counted again.
        let shared_name = username
            .filter(|n| !n.is_empty() && reason != BlockReason::NoTrunk)
            .filter(|_| self.is_shared(ip, now))
            .map(name_key);
        if let Some(name) = &shared_name {
            if self.is_name_held(ip, name, now) {
                return false;
            }
        }
        let (counts, window, max) = match reason {
            BlockReason::WrongCredentials => (
                &self.failures,
                self.window(),
                self.max_failures.load(Ordering::Relaxed),
            ),
            BlockReason::Unanswered | BlockReason::NoTrunk => {
                let s = self.settings.read().unwrap_or_else(|e| e.into_inner());
                if s.max_unanswered == 0 {
                    return false;
                }
                (
                    if reason == BlockReason::NoTrunk {
                        &self.no_trunk
                    } else {
                        &self.unanswered
                    },
                    Duration::from_secs(s.unanswered_window_secs.max(1)),
                    s.max_unanswered,
                )
            }
        };
        if counts.len() >= MAX_TRACKED {
            counts.retain(|_, w| now.duration_since(w.since) < window);
            if counts.len() >= MAX_TRACKED && !counts.contains_key(&ip) {
                return false;
            }
        }
        let (count, usernames, realm) = {
            let mut entry = counts.entry(ip).or_insert_with(|| Window {
                since: now,
                count: 0,
                usernames: Vec::new(),
                realm: None,
            });
            if now.duration_since(entry.since) >= window {
                *entry = Window {
                    since: now,
                    count: 0,
                    usernames: Vec::new(),
                    realm: None,
                };
            }
            entry.count += 1;
            if let Some(name) = username.filter(|n| !n.is_empty()) {
                let name: String = name.chars().take(MAX_USERNAME_LEN).collect();
                entry.usernames.retain(|n| *n != name);
                entry.usernames.push(name);
                if entry.usernames.len() > MAX_USERNAMES {
                    entry.usernames.remove(0);
                }
            }
            if let Some(realm) = realm {
                entry.realm = Some(realm.chars().take(MAX_USERNAME_LEN).collect());
            }
            (entry.count, entry.usernames.clone(), entry.realm.clone())
        };
        if let Some(name) = shared_name {
            if usernames.len() < MAX_NAMES_AT_SHARED_ADDRESS {
                self.note_name(reason, ip, name, window, max, now);
                return false;
            }
            // Many names at once: a scanner, whoever else signs in there.
        }
        if count < max {
            return false;
        }
        // A source blocked before within the window is blocked for longer:
        // a scanner that comes back as each block ends gets a fraction of
        // the tries it would.
        let settings = self
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let at = unix(SystemTime::now());
        let keep = settings.repeat_window_secs;
        let repeat = self.repeats(ip, at, keep);
        let block = Duration::from_secs(
            SipBlockSettings {
                block_secs: self.block_secs.load(Ordering::Relaxed),
                ..settings
            }
            .block_secs_for(repeat),
        );
        self.strike(ip, at, at + block.as_secs(), keep);
        self.failures.remove(&ip);
        self.unanswered.remove(&ip);
        self.no_trunk.remove(&ip);
        self.blocked.insert(ip, now + block);
        self.blocks_total.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.len() >= MAX_PENDING {
                pending.remove(0);
            }
            pending.push(BlockRecord {
                source: ip,
                node: String::new(),
                failures: count,
                usernames: usernames.clone(),
                realm: realm.clone(),
                at,
                until: at + block.as_secs(),
                repeat,
                reason,
            });
        }
        match reason {
            BlockReason::WrongCredentials => warn!(
                source = %ip,
                failures = count,
                block_secs = block.as_secs(),
                repeat,
                usernames = ?usernames,
                "Blocking a source: it failed SIP authentication too often; \
                 nothing from it is read until the block ends"
            ),
            BlockReason::Unanswered => warn!(
                source = %ip,
                unanswered = count,
                block_secs = block.as_secs(),
                repeat,
                usernames = ?usernames,
                "Blocking a source: it was challenged again and again and never \
                 signed in; nothing from it is read until the block ends"
            ),
            BlockReason::NoTrunk => warn!(
                source = %ip,
                refused = count,
                block_secs = block.as_secs(),
                repeat,
                "Blocking a source: it sent INVITEs again and again from an \
                 address no trunk names; nothing from it is read until the block ends"
            ),
        }
        true
    }

    /// Whether `ip` is blocked now. A block that has ended is lifted here.
    pub fn is_blocked(&self, ip: IpAddr, now: Instant) -> bool {
        let ip = unmap(ip);
        let Some(until) = self.blocked.get(&ip).map(|until| *until) else {
            return false;
        };
        if now < until {
            return true;
        }
        if self
            .blocked
            .remove_if(&ip, |_, until| now >= *until)
            .is_some()
        {
            info!(source = %ip, "A source's authentication block has ended");
        }
        false
    }

    /// Whether a message from `ip` is read: not when a deny rule names it
    /// or it is blocked (counted as dropped); always when an allow rule
    /// names it.
    pub fn admit(&self, ip: IpAddr, now: Instant) -> bool {
        let ip = unmap(ip);
        match self.rule_for(ip) {
            Some(RuleAction::Deny) => {
                self.dropped_total.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            Some(RuleAction::Allow) => return true,
            None => {}
        }
        if self.is_blocked(ip, now) {
            self.dropped_total.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// The sources blocked now, with the seconds left on each.
    fn blocked_now(&self, now: Instant) -> Vec<(IpAddr, u64)> {
        let mut list: Vec<_> = self
            .blocked
            .iter()
            .filter(|entry| *entry.value() > now)
            .map(|entry| (*entry.key(), entry.value().duration_since(now).as_secs()))
            .collect();
        list.sort();
        list
    }

    /// The names held at shared addresses now, with the seconds left on
    /// each (§2.6).
    fn held_now(&self, now: Instant) -> Vec<(IpAddr, String, u64)> {
        let mut list: Vec<_> = self
            .held
            .iter()
            .filter(|entry| *entry.value() > now)
            .map(|entry| {
                let (ip, name) = entry.key().clone();
                (ip, name, entry.value().duration_since(now).as_secs())
            })
            .collect();
        list.sort();
        list
    }
}

impl AuthBlockControl for AuthBlock {
    fn configure(&self, settings: &SipBlockSettings) {
        let was = (
            self.enabled(),
            self.max_failures.load(Ordering::Relaxed),
            self.window_secs.load(Ordering::Relaxed),
            self.block_secs.load(Ordering::Relaxed),
        );
        self.apply(settings);
        let now = (
            settings.enabled,
            settings.max_failures,
            settings.window_secs,
            settings.block_secs,
        );
        if was != now {
            info!(
                enabled = settings.enabled,
                max_failures = settings.max_failures,
                window_secs = settings.window_secs,
                block_secs = settings.block_secs,
                "SIP authentication blocking changed"
            );
        }
    }

    fn take_new_blocks(&self) -> Vec<BlockRecord> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn set_shared(&self, blocked: &[(IpAddr, u64)]) {
        let now = Instant::now();
        let wall = unix(SystemTime::now());
        let keep = self
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .repeat_window_secs;
        for (ip, until) in blocked {
            if *until <= wall || crate::ingress::is_exempt(*ip) {
                continue;
            }
            // Another node's block counts toward this node's next one.
            self.strike(unmap(*ip), wall, *until, keep);
            let end = now + Duration::from_secs(until - wall);
            let mut entry = self.blocked.entry(unmap(*ip)).or_insert(end);
            if *entry < end {
                *entry = end;
            }
        }
    }

    fn unblock(&self, source: IpAddr) {
        let ip = unmap(source);
        self.failures.remove(&ip);
        self.unanswered.remove(&ip);
        self.no_trunk.remove(&ip);
        // Lifted by someone who trusts it: its next block starts over.
        self.strikes.remove(&ip);
        self.name_counts.retain(|(at, _), _| *at != ip);
        self.held.retain(|(at, _), _| *at != ip);
        self.held_before.retain(|(at, _), _| *at != ip);
        if self.blocked.remove(&ip).is_some() {
            info!(source = %ip, "A source's authentication block was lifted by hand");
        }
    }

    fn set_rules(&self, rules: &[SourceRule]) {
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = rules.to_vec();
    }
}

#[cfg(test)]
impl AuthBlock {
    /// Lift a block without forgetting the source's earlier blocks, as its
    /// end does.
    fn unblock_for_test(&self, ip: IpAddr) {
        self.blocked.remove(&unmap(ip));
    }
}

static INSTALLED: RwLock<Option<Arc<AuthBlock>>> = RwLock::new(None);

fn installed() -> Option<Arc<AuthBlock>> {
    INSTALLED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Set up blocking for this process from its configuration:
/// `max_failures` failures from one source within a minute block it for
/// `block_secs`; `0` failures is off until the platform's settings say
/// otherwise (`docs/SIGN_IN_SECURITY.md`). Replaces any earlier table.
pub fn install(max_failures: u32, block_secs: u64) {
    let settings = SipBlockSettings::from_toml(max_failures, block_secs);
    let guard = Arc::new(AuthBlock::new(&settings));
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = Some(guard);
    // The transport asks before it reads a packet or frame, or keeps a
    // connection it has just accepted.
    sip_transport::set_ingress_block(Some(Arc::new(|ip| !admit(ip))));
    if settings.enabled {
        info!(
            max_failures,
            block_secs, "Sources failing SIP authentication this often in a minute are blocked"
        );
    } else {
        info!(
            "Sources failing SIP authentication are not blocked (max_auth_failures_per_source = 0)"
        );
    }
}

/// This process's table, for the Redis loop to keep in step; `None` before
/// [`install`].
pub fn control() -> Option<Arc<dyn AuthBlockControl>> {
    installed().map(|guard| guard as Arc<dyn AuthBlockControl>)
}

/// Record a failed authentication from `source` (see the module's notes on
/// what counts), for `username` in `realm` when known.
pub fn note_failure(source: IpAddr, username: Option<&str>, realm: Option<&str>) {
    if let Some(guard) = installed() {
        guard.note_failure(source, username, realm, Instant::now());
    }
}

/// Record a challenge `source` was sent for a request that proved nothing
/// (§2.2), for `username` when the request named one.
pub fn note_unanswered(source: IpAddr, username: Option<&str>) {
    if let Some(guard) = installed() {
        guard.note_unanswered(source, username, Instant::now());
    }
}

/// Record an INVITE from `source` refused because no trunk names it (§2.3).
/// The From user the INVITE gave is kept as the name it tried.
pub fn note_no_trunk(source: IpAddr, username: Option<&str>) {
    if let Some(guard) = installed() {
        guard.note_no_trunk(source, username, Instant::now());
    }
}

/// `source` proved `username`'s password: its unanswered challenges are
/// forgotten, and the address is shared for a day (§2.6).
pub fn note_signed_in(source: IpAddr, username: &str) {
    if let Some(guard) = installed() {
        guard.note_signed_in(source, username, Instant::now());
    }
}

/// Whether `username` is held at `source` now: its requests from there are
/// refused unread (§2.6).
pub fn is_name_held(source: IpAddr, username: &str) -> bool {
    installed().is_some_and(|guard| {
        guard.enabled() && guard.is_name_held(source, username, Instant::now())
    })
}

/// Whether `source` is blocked now.
pub fn is_blocked(source: IpAddr) -> bool {
    installed().is_some_and(|guard| guard.is_blocked(source, Instant::now()))
}

/// Whether a message from `source` is read at all: `false` for a blocked or
/// denied source, whose message (or connection) is counted as dropped.
/// Asked by the SIP transport for every packet, frame and accepted
/// connection, and again by the inbound handlers.
pub fn admit(source: IpAddr) -> bool {
    installed().is_none_or(|guard| guard.admit(source, Instant::now()))
}

/// What a node reports about its blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The sources blocked now, with the seconds left on each.
    pub blocked: Vec<(IpAddr, u64)>,
    /// The names held at shared addresses now, with the seconds left on
    /// each (§2.6).
    pub held: Vec<(IpAddr, String, u64)>,
    /// Names held since the process started.
    pub holds_total: u64,
    /// Blocks made since the process started.
    pub blocks_total: u64,
    /// Messages dropped because their source was blocked or denied.
    pub dropped_total: u64,
}

/// This process's blocks; `None` when blocking is off.
pub fn snapshot() -> Option<Snapshot> {
    installed()
        .filter(|guard| guard.enabled())
        .map(|guard| Snapshot {
            blocked: guard.blocked_now(Instant::now()),
            held: guard.held_now(Instant::now()),
            holds_total: guard.holds_total.load(Ordering::Relaxed),
            blocks_total: guard.blocks_total.load(Ordering::Relaxed),
            dropped_total: guard.dropped_total.load(Ordering::Relaxed),
        })
}

/// The same as JSON, for a node's `/status`; `null` when blocking is off.
pub fn json() -> serde_json::Value {
    match snapshot() {
        None => serde_json::Value::Null,
        Some(Snapshot {
            blocked,
            held,
            holds_total,
            blocks_total,
            dropped_total,
        }) => serde_json::json!({
            "blocked": blocked
                .into_iter()
                .map(|(source, secs_left)| serde_json::json!({
                    "source": source.to_string(),
                    "secs_left": secs_left,
                }))
                .collect::<Vec<_>>(),
            "held_names": held
                .into_iter()
                .map(|(source, username, secs_left)| serde_json::json!({
                    "source": source.to_string(),
                    "username": username,
                    "secs_left": secs_left,
                }))
                .collect::<Vec<_>>(),
            "holds_total": holds_total,
            "blocks_total": blocks_total,
            "dropped_total": dropped_total,
        }),
    }
}

/// The same in Prometheus text, with `labels` on every sample; empty when
/// blocking is off.
pub fn prometheus(labels: &str) -> String {
    let Some(Snapshot {
        blocked,
        held,
        holds_total: holds,
        blocks_total: blocks,
        dropped_total: dropped,
    }) = snapshot()
    else {
        return String::new();
    };
    format!(
        "# HELP fcp_sip_auth_blocked_sources Sources blocked now for failing SIP authentication.\n\
         # TYPE fcp_sip_auth_blocked_sources gauge\n\
         fcp_sip_auth_blocked_sources{{{labels}}} {}\n\
         # HELP fcp_sip_auth_blocks_total Sources blocked for failing SIP authentication.\n\
         # TYPE fcp_sip_auth_blocks_total counter\n\
         fcp_sip_auth_blocks_total{{{labels}}} {blocks}\n\
         # HELP fcp_sip_auth_blocked_dropped_total Messages dropped unread from blocked sources.\n\
         # TYPE fcp_sip_auth_blocked_dropped_total counter\n\
         fcp_sip_auth_blocked_dropped_total{{{labels}}} {dropped}\n\
         # HELP fcp_sip_auth_held_names Names held now at addresses other accounts sign in from.\n\
         # TYPE fcp_sip_auth_held_names gauge\n\
         fcp_sip_auth_held_names{{{labels}}} {}\n\
         # HELP fcp_sip_auth_holds_total Names held at addresses other accounts sign in from.\n\
         # TYPE fcp_sip_auth_holds_total counter\n\
         fcp_sip_auth_holds_total{{{labels}}} {holds}\n",
        blocked.len(),
        held.len()
    )
}

/// A name as it is counted: bounded, as the window's usernames are.
fn name_key(name: &str) -> String {
    name.chars().take(MAX_USERNAME_LEN).collect()
}

/// Whether a sign-in at `at` still marks its address as shared at `now`.
fn is_recent(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < Duration::from_secs(SHARED_ADDRESS_SECS)
}

/// An IPv4 peer on a dual-stack socket arrives mapped into IPv6.
fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn table(max_failures: u32, block_secs: u64) -> AuthBlock {
        AuthBlock::new(&SipBlockSettings {
            enabled: true,
            max_failures,
            window_secs: 60,
            block_secs,
            cluster_wide: true,
            ..SipBlockSettings::default()
        })
    }

    #[test]
    fn a_source_blocked_again_is_blocked_twice_as_long() {
        let guard = table(2, 100);
        let t0 = Instant::now();
        let scanner = ip("198.51.100.40");
        guard.note_failure(scanner, None, None, t0);
        assert!(guard.note_failure(scanner, None, None, t0));
        assert!(!guard.is_blocked(scanner, t0 + Duration::from_secs(100)));
        // Back as soon as the block ends: the second block is 200 s.
        let t1 = t0 + Duration::from_secs(101);
        guard.note_failure(scanner, None, None, t1);
        assert!(guard.note_failure(scanner, None, None, t1));
        assert!(guard.is_blocked(scanner, t1 + Duration::from_secs(199)));
        assert!(!guard.is_blocked(scanner, t1 + Duration::from_secs(200)));
        // And the third 400 s.
        let t2 = t1 + Duration::from_secs(201);
        guard.note_failure(scanner, None, None, t2);
        assert!(guard.note_failure(scanner, None, None, t2));
        assert!(guard.is_blocked(scanner, t2 + Duration::from_secs(399)));
        let made = guard.take_new_blocks();
        assert_eq!(
            made.iter()
                .map(|b| (b.repeat, b.until - b.at))
                .collect::<Vec<_>>(),
            vec![(0, 100), (1, 200), (2, 400)]
        );
    }

    #[test]
    fn a_source_that_never_answers_its_challenges_is_blocked() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_unanswered: 3,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        // A phone: challenged, signs in, challenged again — never blocked.
        let phone = ip("203.0.113.30");
        for n in 0..10u64 {
            assert!(!guard.note_unanswered(phone, Some("alice"), t0 + Duration::from_secs(n)));
            guard.note_signed_in(phone, "alice", t0 + Duration::from_secs(n));
        }
        assert!(!guard.is_blocked(phone, t0 + Duration::from_secs(10)));
        // A scanner probing without a password.
        let scanner = ip("198.51.100.43");
        assert!(!guard.note_unanswered(scanner, Some("100"), t0));
        assert!(!guard.note_unanswered(scanner, Some("100"), t0));
        assert!(guard.note_unanswered(scanner, Some("101"), t0));
        assert!(guard.is_blocked(scanner, t0));
        let made = guard.take_new_blocks();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].reason, BlockReason::Unanswered);
        assert_eq!(made[0].failures, 3);
        assert_eq!(made[0].usernames, vec!["100", "101"]);
        // Spread wider than the window (ten minutes): never.
        let slow = ip("198.51.100.44");
        for n in 0..10u64 {
            assert!(!guard.note_unanswered(slow, None, t0 + Duration::from_secs(400 * n)));
        }
        // Off.
        let off = AuthBlock::new(&SipBlockSettings {
            max_unanswered: 0,
            ..SipBlockSettings::default()
        });
        for _ in 0..100 {
            assert!(!off.note_unanswered(scanner, None, t0));
        }
    }

    /// D8, 2026-12-30: a desk phone at home kept an old password while the
    /// app beside it signed in. Its challenges blocked the home address
    /// three times and earned it a week's deny rule (§2.6).
    #[test]
    fn a_shared_address_holds_the_failing_name_and_not_the_address() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_failures: 2,
            max_unanswered: 3,
            block_secs: 900,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let home = ip("203.0.113.55");
        guard.note_signed_in(home, "bob", t0);
        for n in 0..3 {
            assert!(!guard.note_unanswered(home, Some("alice"), at(n)));
        }
        assert!(!guard.is_blocked(home, at(3)));
        assert!(guard.admit(home, at(3)));
        assert!(guard.is_name_held(home, "alice", at(3)));
        assert!(!guard.is_name_held(home, "bob", at(3)));
        assert!(
            guard.take_new_blocks().is_empty(),
            "a hold is no block of the address"
        );
        // Held, it is not counted again: the address stays open however
        // often the phone retries.
        for n in 0..50 {
            assert!(!guard.note_unanswered(home, Some("alice"), at(10 + n)));
        }
        assert!(!guard.is_blocked(home, at(60)));
        // Held at its third challenge, for the block's 900 s.
        assert_eq!(guard.held_now(at(100)), vec![(home, "alice".into(), 802)]);
        // The hold ends; the phone is still wrong, and the next is longer.
        assert!(guard.is_name_held(home, "alice", at(901)));
        assert!(!guard.is_name_held(home, "alice", at(902)));
        guard.note_signed_in(home, "bob", at(902));
        for n in 0..3 {
            guard.note_unanswered(home, Some("alice"), at(903 + n));
        }
        assert!(guard.is_name_held(home, "alice", at(905 + 1799)));
        assert!(!guard.is_name_held(home, "alice", at(905 + 1800)));
        // Wrong passwords hold the name the same way.
        guard.note_failure(home, Some("carol"), Some("d8"), at(3000));
        guard.note_failure(home, Some("carol"), Some("d8"), at(3000));
        assert!(guard.is_name_held(home, "carol", at(3001)));
        assert!(!guard.is_blocked(home, at(3001)));
        assert!(guard.take_new_blocks().is_empty());
        // Lifting the address by hand lifts its holds.
        guard.unblock(home);
        assert!(!guard.is_name_held(home, "carol", at(3002)));
    }

    #[test]
    fn many_names_failing_at_a_shared_address_still_block_it() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_unanswered: 3,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        let office = ip("203.0.113.56");
        guard.note_signed_in(office, "bob", t0);
        let names = ["100", "101", "102", "103"];
        for name in names {
            assert!(!guard.note_unanswered(office, Some(name), t0));
        }
        assert!(!guard.is_blocked(office, t0));
        assert!(guard.note_unanswered(office, Some("104"), t0));
        assert!(guard.is_blocked(office, t0));
        let made = guard.take_new_blocks();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].usernames, ["100", "101", "102", "103", "104"]);
    }

    #[test]
    fn a_sign_in_marks_its_address_shared_for_a_day() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_unanswered: 3,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        let home = ip("203.0.113.57");
        guard.note_signed_in(home, "bob", t0);
        let later = t0 + Duration::from_secs(SHARED_ADDRESS_SECS);
        guard.note_unanswered(home, Some("alice"), later);
        guard.note_unanswered(home, Some("alice"), later);
        assert!(guard.note_unanswered(home, Some("alice"), later));
        assert!(guard.is_blocked(home, later));
        // A source nobody signed in from is blocked as ever.
        let probe = ip("198.51.100.57");
        guard.note_unanswered(probe, Some("alice"), t0);
        guard.note_unanswered(probe, Some("alice"), t0);
        assert!(guard.note_unanswered(probe, Some("alice"), t0));
    }

    #[test]
    fn a_source_no_trunk_names_is_blocked_apart_from_its_challenges() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_unanswered: 3,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        let probe: IpAddr = "198.51.100.40".parse().unwrap();
        // Two challenges and two refusals are two of each, not four.
        assert!(!guard.note_unanswered(probe, None, t0));
        assert!(!guard.note_unanswered(probe, None, t0));
        assert!(!guard.note_no_trunk(probe, Some("900441"), t0));
        assert!(!guard.note_no_trunk(probe, None, t0));
        assert!(guard.note_no_trunk(probe, Some("00441"), t0));
        assert!(guard.is_blocked(probe, t0));
        let records = guard.take_new_blocks();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].reason, BlockReason::NoTrunk);
        assert_eq!(records[0].failures, 3);
        assert_eq!(records[0].usernames, ["900441", "00441"]);
    }

    #[test]
    fn without_escalation_every_block_is_the_same() {
        let guard = AuthBlock::new(&SipBlockSettings {
            max_failures: 1,
            block_secs: 100,
            escalate: false,
            ..SipBlockSettings::default()
        });
        let t0 = Instant::now();
        let scanner = ip("198.51.100.41");
        assert!(guard.note_failure(scanner, None, None, t0));
        let t1 = t0 + Duration::from_secs(101);
        assert!(guard.note_failure(scanner, None, None, t1));
        assert!(!guard.is_blocked(scanner, t1 + Duration::from_secs(100)));
        let made = guard.take_new_blocks();
        assert_eq!(made[1].repeat, 1, "still counted as a repeat");
        assert_eq!(made[1].until - made[1].at, 100);
    }

    #[test]
    fn another_nodes_block_counts_once_toward_the_next() {
        let guard = table(1, 100);
        let scanner = ip("198.51.100.42");
        let wall = unix(SystemTime::now());
        // Heard on every tick while it runs: one block.
        guard.set_shared(&[(scanner, wall + 50)]);
        guard.set_shared(&[(scanner, wall + 50)]);
        guard.unblock_for_test(scanner);
        let t0 = Instant::now();
        assert!(guard.note_failure(scanner, None, None, t0));
        let made = guard.take_new_blocks();
        assert_eq!(made[0].repeat, 1);
        assert_eq!(made[0].until - made[0].at, 200);
        // This node's own block, echoed back by the shared set, is not
        // counted again.
        guard.set_shared(&[(scanner, made[0].until)]);
        guard.unblock_for_test(scanner);
        assert!(guard.note_failure(scanner, None, None, t0));
        assert_eq!(guard.take_new_blocks()[0].repeat, 2);
    }

    #[test]
    fn a_source_is_blocked_at_the_limit_and_freed_after_the_block() {
        let guard = table(3, 10);
        let t0 = Instant::now();
        let scanner = ip("198.51.100.7");
        assert!(!guard.note_failure(scanner, None, None, t0));
        assert!(!guard.note_failure(scanner, None, None, t0));
        assert!(!guard.is_blocked(scanner, t0));
        assert!(
            guard.note_failure(scanner, None, None, t0),
            "the third failure blocks"
        );
        assert!(guard.is_blocked(scanner, t0 + Duration::from_secs(9)));
        assert!(
            !guard.is_blocked(ip("198.51.100.8"), t0),
            "only that source"
        );
        assert_eq!(guard.blocked_now(t0), vec![(scanner, 10)]);
        assert!(!guard.is_blocked(scanner, t0 + Duration::from_secs(10)));
        assert!(guard.blocked_now(t0 + Duration::from_secs(10)).is_empty());
        // Freed with a clean count.
        assert!(!guard.note_failure(scanner, None, None, t0 + Duration::from_secs(11)));
    }

    #[test]
    fn failures_spread_wider_than_a_minute_never_block() {
        let guard = table(3, 10);
        let t0 = Instant::now();
        let phone = ip("203.0.113.5");
        // A phone with a wrong password, retrying every 30 seconds.
        for n in 0..20u64 {
            assert!(!guard.note_failure(phone, None, None, t0 + Duration::from_secs(30 * n)));
        }
        assert!(!guard.is_blocked(phone, t0 + Duration::from_secs(600)));
    }

    #[test]
    fn an_ipv4_source_mapped_into_ipv6_is_the_same_source() {
        let guard = table(2, 10);
        let t0 = Instant::now();
        guard.note_failure(ip("::ffff:198.51.100.9"), None, None, t0);
        guard.note_failure(ip("198.51.100.9"), None, None, t0);
        assert!(guard.is_blocked(ip("::ffff:198.51.100.9"), t0));
        assert!(guard.is_blocked(ip("198.51.100.9"), t0));
    }

    #[test]
    fn a_block_longer_than_a_day_is_refused() {
        assert!(validate(20, 900).is_ok());
        assert!(validate(20, 0).is_err());
        assert!(validate(20, MAX_AUTH_BLOCK_SECS + 1).is_err());
        assert!(validate(0, 0).is_ok(), "off needs no block length");
    }

    #[test]
    fn limits_change_live_and_blocks_are_kept() {
        let guard = table(3, 600);
        let t0 = Instant::now();
        let scanner = ip("198.51.100.20");
        for _ in 0..3 {
            guard.note_failure(scanner, Some("100"), Some("fcp.local"), t0);
        }
        assert!(guard.is_blocked(scanner, t0));
        // Stricter limits: the block stays, and two failures now block.
        guard.configure(&SipBlockSettings {
            enabled: true,
            max_failures: 2,
            window_secs: 30,
            block_secs: 60,
            cluster_wide: true,
            ..SipBlockSettings::default()
        });
        assert!(guard.is_blocked(scanner, t0), "a change keeps the blocks");
        let other = ip("198.51.100.21");
        assert!(!guard.note_failure(other, None, None, t0));
        assert!(guard.note_failure(other, None, None, t0));
        // Off: nothing more is counted.
        guard.configure(&SipBlockSettings {
            enabled: false,
            ..SipBlockSettings::default()
        });
        let third = ip("198.51.100.22");
        for _ in 0..50 {
            assert!(!guard.note_failure(third, None, None, t0));
        }
    }

    #[test]
    fn a_block_names_the_usernames_tried_and_waits_for_the_loop() {
        let guard = table(4, 600);
        let t0 = Instant::now();
        let scanner = ip("203.0.113.30");
        for name in ["admin", "100", "admin", "101"] {
            guard.note_failure(scanner, Some(name), Some("fcp.local"), t0);
        }
        let made = guard.take_new_blocks();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].source, scanner);
        assert_eq!(made[0].failures, 4);
        assert_eq!(
            made[0].usernames,
            vec!["100", "admin", "101"],
            "distinct, latest last"
        );
        assert_eq!(made[0].realm.as_deref(), Some("fcp.local"));
        assert_eq!(made[0].until - made[0].at, 600);
        assert!(guard.take_new_blocks().is_empty(), "taken once");
    }

    #[test]
    fn shared_blocks_unblock_and_rules() {
        let guard = table(3, 600);
        let t0 = Instant::now();
        let wall = unix(SystemTime::now());
        let elsewhere = ip("192.0.2.40");
        // Blocked on another node: refused here until its time.
        guard.set_shared(&[(elsewhere, wall + 120), (ip("192.0.2.41"), wall - 5)]);
        assert!(!guard.admit(elsewhere, t0));
        assert!(
            guard.admit(ip("192.0.2.41"), t0),
            "an ended block is not taken"
        );
        // Lifted by hand.
        guard.unblock(elsewhere);
        assert!(guard.admit(elsewhere, t0));
        // An allowed network is never blocked; a denied one never read.
        guard.set_rules(&[
            SourceRule {
                network: "198.51.100.0/24".parse().unwrap(),
                action: RuleAction::Allow,
                expires_at: None,
            },
            SourceRule {
                network: "203.0.113.66/32".parse().unwrap(),
                action: RuleAction::Deny,
                expires_at: None,
            },
        ]);
        let office = ip("198.51.100.9");
        for _ in 0..10 {
            assert!(!guard.note_failure(office, None, None, t0));
        }
        assert!(guard.admit(office, t0));
        assert!(!guard.admit(ip("203.0.113.66"), t0));
        assert!(guard.admit(ip("203.0.113.67"), t0));
    }
}
