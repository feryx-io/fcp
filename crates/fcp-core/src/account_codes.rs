//! A tenant's account codes (`docs/CONFIGURATION_IN_DATABASE.md` C9c2):
//! client matter codes, which a caller keys in for the record, and forced
//! authorization codes, which a caller must key in before the call is
//! placed. A call manager's `[pbx.cmc]` and `[pbx.fac]` held them until they
//! moved here; held there they were never asked for.
//!
//! Which calls ask is the tenant's [`AccountCodePolicy`]: a rule for each
//! kind, naming the dialed numbers it applies to by pattern. An
//! authorization code is a credential: kept sealed at rest, never returned
//! by the API, and its wrong guesses counted against the caller as a PIN's
//! are.

use crate::TenantId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// The fewest and most digits a code may have.
pub const MIN_DIGITS: u32 = 1;
pub const MAX_DIGITS: u32 = 16;

/// The most patterns a rule lists.
pub const MAX_PATTERNS: usize = 100;

/// When one kind of code is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeRule {
    /// Asked for at all.
    #[serde(default)]
    pub enabled: bool,
    /// Dialed numbers that ask for it: `_` then digits, `X` (any digit)
    /// and `N` (2–9), a prefix ending in `*`, or a number exactly.
    #[serde(default)]
    pub required_for: Vec<String>,
    /// How many digits the code has: collected up to this many, or `#`.
    pub digits: u32,
}

impl CodeRule {
    /// Off, asking for `digits`-digit codes when turned on.
    pub fn off(digits: u32) -> Self {
        Self {
            enabled: false,
            required_for: Vec::new(),
            digits,
        }
    }

    /// Whether a call to `destination` (a number, or a SIP URI whose user
    /// is one) asks for this code.
    pub fn applies_to(&self, destination: &str) -> bool {
        self.enabled
            && self
                .required_for
                .iter()
                .any(|pattern| matches_pattern(pattern, destination))
    }

    pub fn validate(&self, what: &str) -> Result<(), String> {
        if !(MIN_DIGITS..=MAX_DIGITS).contains(&self.digits) {
            return Err(format!(
                "{what}.digits must be {MIN_DIGITS} to {MAX_DIGITS}, got {}",
                self.digits
            ));
        }
        if self.required_for.len() > MAX_PATTERNS {
            return Err(format!(
                "{what}.required_for lists at most {MAX_PATTERNS} patterns"
            ));
        }
        for p in &self.required_for {
            check_pattern(p).map_err(|e| format!("{what}.required_for {p:?}: {e}"))?;
        }
        Ok(())
    }
}

/// Which of a tenant's calls ask for which codes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountCodePolicy {
    pub tenant_id: TenantId,
    /// Client matter codes: with none listed, any code of `digits` digits
    /// is taken.
    pub cmc: CodeRule,
    /// Forced authorization codes: with none listed, every call that asks
    /// for one is refused.
    pub fac: CodeRule,
    pub updated_at: SystemTime,
}

/// The file's defaults: six-digit matter codes, four-digit authorization
/// codes, neither asked for.
pub const DEFAULT_CMC_DIGITS: u32 = 6;
pub const DEFAULT_FAC_DIGITS: u32 = 4;

impl AccountCodePolicy {
    /// Nothing asked for.
    pub fn off(tenant_id: TenantId) -> Self {
        Self {
            tenant_id,
            cmc: CodeRule::off(DEFAULT_CMC_DIGITS),
            fac: CodeRule::off(DEFAULT_FAC_DIGITS),
            updated_at: SystemTime::now(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.cmc.validate("cmc")?;
        self.fac.validate("fac")
    }

    /// What a call to `destination` must key in first.
    pub fn required(&self, destination: &str) -> Required {
        Required {
            fac: self.fac.applies_to(destination).then_some(self.fac.digits),
            cmc: self.cmc.applies_to(destination).then_some(self.cmc.digits),
        }
    }
}

/// What a call must key in before it is placed: each kind's digits, when
/// asked for. An authorization code first, then a matter code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Required {
    pub fac: Option<u32>,
    pub cmc: Option<u32>,
}

impl Required {
    pub fn any(&self) -> bool {
        self.fac.is_some() || self.cmc.is_some()
    }
}

/// A tenant's client matter code: kept on the record of the call it was
/// keyed in for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientMatterCode {
    /// `cmc-<uuid>`.
    pub id: String,
    pub tenant_id: TenantId,
    /// Digits, unique in the tenant.
    pub code: String,
    /// The client or matter it stands for.
    pub description: Option<String>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl ClientMatterCode {
    pub fn new(tenant_id: TenantId, code: &str) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("cmc-{}", uuid::Uuid::new_v4()),
            tenant_id,
            code: code.to_string(),
            description: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        check_code(&self.code)?;
        check_description(self.description.as_deref())
    }
}

/// A tenant's forced authorization code. Its `code` is the secret: the
/// store seals it, and the API never shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationCode {
    /// `fac-<uuid>`.
    pub id: String,
    pub tenant_id: TenantId,
    /// Who or what the code is for, unique in the tenant: kept on the
    /// record of each call it authorized.
    pub name: String,
    /// Digits, unique in the tenant.
    pub code: String,
    pub enabled: bool,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl AuthorizationCode {
    pub fn new(tenant_id: TenantId, name: &str, code: &str) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("fac-{}", uuid::Uuid::new_v4()),
            tenant_id,
            name: name.to_string(),
            code: code.to_string(),
            enabled: true,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > 64 {
            return Err("name must be 1 to 64 characters".into());
        }
        check_code(&self.code)
    }
}

/// Whether `typed` is one of `codes`, compared in constant time each.
pub fn authorizes<'a>(
    codes: &'a [AuthorizationCode],
    typed: &str,
) -> Option<&'a AuthorizationCode> {
    let mut found = None;
    for c in codes {
        if crate::secret::constant_time_eq(typed.as_bytes(), c.code.as_bytes())
            && c.enabled
            && found.is_none()
        {
            found = Some(c);
        }
    }
    found
}

fn check_code(code: &str) -> Result<(), String> {
    let n = code.len() as u32;
    if !(MIN_DIGITS..=MAX_DIGITS).contains(&n) || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "a code must be {MIN_DIGITS} to {MAX_DIGITS} digits"
        ));
    }
    Ok(())
}

fn check_description(d: Option<&str>) -> Result<(), String> {
    if d.is_some_and(|d| d.len() > 200) {
        return Err("description must be at most 200 characters".into());
    }
    Ok(())
}

fn check_pattern(p: &str) -> Result<(), String> {
    if p.is_empty() || p.len() > 32 {
        return Err("a pattern must be 1 to 32 characters".into());
    }
    if p == "*" || p == "_" {
        return Err("a pattern must name some digits".into());
    }
    let body = p.strip_prefix('_').unwrap_or(p);
    let body = body.strip_suffix('*').unwrap_or(body);
    let ok =
        |c: char| c.is_ascii_digit() || c == '+' || (p.starts_with('_') && matches!(c, 'X' | 'N'));
    if !body.chars().all(ok) {
        return Err(
            "a pattern is digits and `+`, with `X` and `N` after `_`, and a final `*`".into(),
        );
    }
    Ok(())
}

/// Match a destination against a pattern (the dial-plan syntax of
/// Asterisk's, narrowed):
/// - `_` at the start: the rest is digits, `X` (any digit) and `N` (2–9);
/// - a trailing `*`: anything after;
/// - otherwise the number exactly.
pub fn matches_pattern(pattern: &str, destination: &str) -> bool {
    let number = number_of(destination);
    if let Some(digit_pattern) = pattern.strip_prefix('_') {
        matches_digit_pattern(digit_pattern, number)
    } else if let Some(prefix) = pattern.strip_suffix('*') {
        number.starts_with(prefix)
    } else {
        number == pattern
    }
}

/// The number of a SIP URI (`sip:+15551234567@host` → `+15551234567`), or
/// the string as it is.
fn number_of(destination: &str) -> &str {
    let rest = destination
        .strip_prefix("sip:")
        .or_else(|| destination.strip_prefix("sips:"))
        .or_else(|| destination.strip_prefix("tel:"))
        .unwrap_or(destination);
    let user = rest.split('@').next().unwrap_or(rest);
    user.split(';').next().unwrap_or(user)
}

fn matches_digit_pattern(pattern: &str, number: &str) -> bool {
    let mut p = pattern.chars().peekable();
    let mut n = number.chars();
    loop {
        match (p.next(), n.next()) {
            (Some('X'), Some(d)) if d.is_ascii_digit() => {}
            (Some('N'), Some(d)) if ('2'..='9').contains(&d) => {}
            (Some('*'), _) if p.peek().is_none() => return true,
            (Some(a), Some(b)) if a != 'X' && a != 'N' && a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Where a tenant's account codes are kept.
#[async_trait]
pub trait AccountCodeStore: Send + Sync {
    /// The tenant's policy; `None` when it has none (nothing is asked).
    async fn get_account_code_policy(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Option<AccountCodePolicy>>;
    async fn put_account_code_policy(&self, policy: &AccountCodePolicy) -> anyhow::Result<()>;
    /// Nothing asked any more (a site's copy, when the cloud's is gone).
    async fn delete_account_code_policy(&self, tenant_id: &TenantId) -> anyhow::Result<bool>;

    async fn list_client_matter_codes(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<ClientMatterCode>>;
    async fn get_client_matter_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<ClientMatterCode>>;
    async fn put_client_matter_code(&self, code: &ClientMatterCode) -> anyhow::Result<()>;
    async fn delete_client_matter_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<bool>;

    /// The tenant's authorization codes, opened.
    async fn list_authorization_codes(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<AuthorizationCode>>;
    async fn get_authorization_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<AuthorizationCode>>;
    /// Written whole, by id; the code sealed.
    async fn put_authorization_code(&self, code: &AuthorizationCode) -> anyhow::Result<()>;
    async fn delete_authorization_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_as_the_dial_plan_does() {
        assert!(matches_pattern("_1NXXNXXXXXX", "sip:12125551234@host"));
        assert!(!matches_pattern("_1NXXNXXXXXX", "11125551234"));
        assert!(matches_pattern("011*", "011442071234567"));
        assert!(matches_pattern("+44*", "sip:+442071234567@h;user=phone"));
        assert!(matches_pattern("911", "911"));
        assert!(!matches_pattern("911", "9110"));
        assert!(matches_pattern("_9X*", "95"));
    }

    #[test]
    fn a_policy_says_what_a_call_keys_in() {
        let mut p = AccountCodePolicy::off(TenantId::nil());
        assert!(!p.required("+15125550000").any());
        p.fac = CodeRule {
            enabled: true,
            required_for: vec!["011*".into()],
            digits: 4,
        };
        p.cmc = CodeRule {
            enabled: true,
            required_for: vec!["+1*".into(), "011*".into()],
            digits: 6,
        };
        assert_eq!(
            p.required("011442071234567"),
            Required {
                fac: Some(4),
                cmc: Some(6)
            }
        );
        assert_eq!(
            p.required("+15125550000"),
            Required {
                fac: None,
                cmc: Some(6)
            }
        );
        assert!(p.validate().is_ok());
        p.fac.required_for.push("01a".into());
        assert!(p.validate().is_err());
        p.fac.required_for.pop();
        p.fac.digits = 0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn a_code_authorizes_only_when_enabled() {
        let t = TenantId::nil();
        let mut codes = vec![
            AuthorizationCode::new(t, "Alice", "1234"),
            AuthorizationCode::new(t, "Bob", "5678"),
        ];
        assert_eq!(
            authorizes(&codes, "5678").map(|c| c.name.as_str()),
            Some("Bob")
        );
        assert!(authorizes(&codes, "0000").is_none());
        codes[1].enabled = false;
        assert!(authorizes(&codes, "5678").is_none());
        assert!(AuthorizationCode::new(t, "x", "12a4").validate().is_err());
        assert!(ClientMatterCode::new(t, "").validate().is_err());
    }
}
