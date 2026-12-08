//! Account codes on the call path (`docs/CONFIGURATION_IN_DATABASE.md`
//! C9c2): a call whose dialed number the tenant's policy names is answered,
//! asked for its authorization code and then its matter code, and placed
//! only when they are right.
//!
//! The caller's call is answered by an inline flow whose `AccountCodes` node
//! asks for the codes; on the right ones its `Dial` places the call back
//! into this node as `codes~<ticket>`, and the node routes that leg to the
//! number dialed as any call from the caller, without asking again. The
//! ticket is one-time, issued when the call asked and redeemable only once
//! the codes were given; it is the leg's proof, not anything a peer could
//! send. The leg to the number is the record that is rated; the caller's
//! leg, which names the ticket, is not. Both carry the matter code and the
//! authorization code's name (never its digits) in `custom_data`.

use dashmap::DashMap;
use fcp_core::account_codes::Required;
use fcp_core::TenantId;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The request user of a leg placed after its codes: `codes~<ticket>`.
pub const PREFIX: &str = "codes~";

/// How long a call may take over its codes and still be placed.
const TICKET_TTL: Duration = Duration::from_secs(600);

/// A call waiting for its codes.
#[derive(Debug, Clone)]
pub struct Pending {
    pub tenant_id: TenantId,
    /// The user placing it, whose wrong authorization codes are counted.
    pub caller_user: Option<String>,
    /// The caller as dialed from, for the logs and the lock's history.
    pub caller: String,
    /// The number dialed, as the request URI's user.
    pub destination: String,
    pub required: Required,
    issued: Instant,
    authorized: Option<Given>,
}

/// What the caller keyed in, once right.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    /// The matter code.
    pub cmc: Option<String>,
    /// The authorization code's name.
    pub fac: Option<String>,
}

impl Given {
    /// What the call's record keeps of them.
    pub fn record(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut data = serde_json::Map::new();
        if let Some(cmc) = &self.cmc {
            data.insert("cmc".into(), cmc.clone().into());
        }
        if let Some(fac) = &self.fac {
            data.insert("authorization_code".into(), fac.clone().into());
        }
        data
    }
}

fn tickets() -> &'static DashMap<String, Pending> {
    static TICKETS: OnceLock<DashMap<String, Pending>> = OnceLock::new();
    TICKETS.get_or_init(DashMap::new)
}

/// A ticket for a call that must give its codes: the user part its leg
/// will dial once they are given.
pub fn issue(
    tenant_id: TenantId,
    caller_user: Option<String>,
    caller: String,
    destination: String,
    required: Required,
) -> String {
    let all = tickets();
    all.retain(|_, p| p.issued.elapsed() < TICKET_TTL);
    let ticket = uuid::Uuid::new_v4().simple().to_string();
    all.insert(
        ticket.clone(),
        Pending {
            tenant_id,
            caller_user,
            caller,
            destination,
            required,
            issued: Instant::now(),
            authorized: None,
        },
    );
    format!("{PREFIX}{ticket}")
}

fn key(user: &str) -> Option<&str> {
    user.strip_prefix(PREFIX)
}

/// The call a ticket was issued for, while it waits.
pub fn pending(user: &str) -> Option<Pending> {
    tickets()
        .get(key(user)?)
        .map(|p| p.clone())
        .filter(|p| p.issued.elapsed() < TICKET_TTL)
}

/// The codes were right: the ticket may be redeemed.
pub fn authorize(user: &str, given: Given) {
    if let Some(mut p) = key(user).and_then(|k| tickets().get_mut(k)) {
        p.authorized = Some(given);
    }
}

/// Forget a ticket whose call gave up.
pub fn forget(user: &str) {
    if let Some(k) = key(user) {
        tickets().remove(k);
    }
}

/// The call a leg dialing `user` is placed for, and its codes, once: `None`
/// for any user that is not a ticket whose codes were given.
pub fn redeem(user: &str) -> Option<(Pending, Given)> {
    let k = key(user)?;
    let (_, pending) = tickets().remove_if(k, |_, p| p.authorized.is_some())?;
    if pending.issued.elapsed() >= TICKET_TTL {
        return None;
    }
    let given = pending.authorized.clone()?;
    Some((pending, given))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_redeems_once_and_only_after_its_codes() {
        let user = issue(
            TenantId::nil(),
            None,
            "1001".into(),
            "+15125550000".into(),
            Required {
                fac: Some(4),
                cmc: None,
            },
        );
        assert!(user.starts_with(PREFIX));
        assert!(redeem(&user).is_none(), "no codes yet");
        assert_eq!(pending(&user).unwrap().destination, "+15125550000");
        authorize(
            &user,
            Given {
                cmc: None,
                fac: Some("Alice".into()),
            },
        );
        let (p, given) = redeem(&user).expect("redeems");
        assert_eq!(p.destination, "+15125550000");
        assert_eq!(given.fac.as_deref(), Some("Alice"));
        assert!(redeem(&user).is_none(), "once");
        assert!(redeem("codes~guessed").is_none());
        assert!(redeem("+15125550000").is_none());
    }
}
