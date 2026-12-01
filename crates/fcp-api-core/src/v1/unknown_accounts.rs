//! Failed sign-ins for usernames that name no account.
//!
//! An account's failures are counted on its row and lock it after
//! `max_failed_attempts`. A username with no row has nowhere to count, so
//! without this it could be tried for ever, and the difference (a real name
//! locks, a made-up one never does) would tell an attacker which names exist.
//! The same count and lock are kept here in memory under the same policy,
//! so an unknown name answers exactly as a real one does.
//!
//! Kept per process: an admin restarted forgets them, as it forgets nothing
//! that matters (no account is behind them).

use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use dashmap::DashMap;
use fcp_core::TenantId;

/// Entries beyond this are swept of the ones whose lock has run out.
const SWEEP_ABOVE: usize = 10_000;

#[derive(Debug, Clone, Copy)]
struct Tries {
    failures: u32,
    last: SystemTime,
    locked_until: Option<SystemTime>,
}

static TRIES: LazyLock<DashMap<(Option<TenantId>, String), Tries>> = LazyLock::new(DashMap::new);

fn key(tenant: Option<&TenantId>, username: &str) -> (Option<TenantId>, String) {
    (tenant.copied(), username.trim().to_lowercase())
}

/// What a failed try for an unknown username comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Counted; the answer is the usual wrong-password one.
    Counted,
    /// This try locked the name (still answered as a wrong password, as an
    /// account's locking try is).
    LockedNow,
    /// Already locked: answered as a locked account.
    Locked,
}

/// Count a failed try for `username`, which names no account.
pub fn fail(
    tenant: Option<&TenantId>,
    username: &str,
    max_failed_attempts: u32,
    lockout: Duration,
    now: SystemTime,
) -> Outcome {
    if TRIES.len() > SWEEP_ABOVE {
        TRIES.retain(|_, t| t.last + lockout > now);
    }
    let mut entry = TRIES.entry(key(tenant, username)).or_insert(Tries {
        failures: 0,
        last: now,
        locked_until: None,
    });
    let tries = entry.value_mut();
    if let Some(until) = tries.locked_until {
        if now < until {
            return Outcome::Locked;
        }
        // The lock ran out: a clean count, as an account auto-unlocks.
        *tries = Tries {
            failures: 0,
            last: now,
            locked_until: None,
        };
    } else if tries.last + lockout <= now {
        // Long quiet: forget the old failures.
        tries.failures = 0;
    }
    tries.failures += 1;
    tries.last = now;
    if tries.failures >= max_failed_attempts.max(1) {
        tries.locked_until = Some(now + lockout);
        Outcome::LockedNow
    } else {
        Outcome::Counted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_name_locks_like_an_account_and_unlocks_in_time() {
        let t0 = SystemTime::now();
        let lockout = Duration::from_secs(1800);
        let name = "unknown-accounts-test-gg";
        for _ in 0..4 {
            assert_eq!(fail(None, name, 5, lockout, t0), Outcome::Counted);
        }
        assert_eq!(fail(None, name, 5, lockout, t0), Outcome::LockedNow);
        // Any case or padding is the same name.
        let upper = " UNKNOWN-accounts-test-GG ";
        assert_eq!(fail(None, upper, 5, lockout, t0), Outcome::Locked);
        // Another tenant's name of the same spelling is its own.
        let other = TenantId::new();
        assert_eq!(fail(Some(&other), name, 5, lockout, t0), Outcome::Counted);
        // Once the lock runs out, the count starts again.
        let later = t0 + lockout + Duration::from_secs(1);
        assert_eq!(fail(None, name, 5, lockout, later), Outcome::Counted);
    }
}
