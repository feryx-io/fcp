//! Cloud PSTN providers (`docs/CLOUD_PSTN_PROVIDERS.md`): accounts with
//! Twilio and Telnyx, kept by whoever pays — the platform (offered to
//! tenants it names) or a tenant for itself — with their credentials
//! sealed at rest and never returned.

use crate::{TenantId, TrunkId};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::SystemTime;

/// A provider FCP can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum PstnProviderKind {
    Twilio,
    Telnyx,
}

impl PstnProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Twilio => "twilio",
            Self::Telnyx => "telnyx",
        }
    }

    /// The provider's name as people write it.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Twilio => "Twilio",
            Self::Telnyx => "Telnyx",
        }
    }
}

impl std::fmt::Display for PstnProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PstnProviderKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "twilio" => Ok(Self::Twilio),
            "telnyx" => Ok(Self::Telnyx),
            other => Err(format!("unknown provider `{other}` (twilio, telnyx)")),
        }
    }
}

/// How FCP signs in to the provider's API. Sealed at rest as one JSON
/// document.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum PstnCredentials {
    /// Basic auth: the account SID with its Auth Token, or an API key
    /// (`SK…`) with its secret. Requests name the account SID either way.
    Twilio {
        account_sid: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        api_key_sid: Option<String>,
        /// The Auth Token, or the API key's secret.
        secret: String,
    },
    /// A bearer API v2 key.
    Telnyx { api_key: String },
}

impl std::fmt::Debug for PstnCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Twilio {
                account_sid,
                api_key_sid,
                ..
            } => f
                .debug_struct("Twilio")
                .field("account_sid", account_sid)
                .field("api_key_sid", api_key_sid)
                .field("secret", &"…")
                .finish(),
            Self::Telnyx { .. } => f.debug_struct("Telnyx").field("api_key", &"…").finish(),
        }
    }
}

impl PstnCredentials {
    pub fn provider(&self) -> PstnProviderKind {
        match self {
            Self::Twilio { .. } => PstnProviderKind::Twilio,
            Self::Telnyx { .. } => PstnProviderKind::Telnyx,
        }
    }

    /// What may be shown of them: the Twilio account (and key) SID, which
    /// name the account but open nothing.
    pub fn public_ref(&self) -> Option<String> {
        match self {
            Self::Twilio {
                account_sid,
                api_key_sid,
                ..
            } => Some(match api_key_sid {
                Some(key) => format!("{account_sid} (key {key})"),
                None => account_sid.clone(),
            }),
            Self::Telnyx { .. } => None,
        }
    }

    /// Why these cannot be used, if they cannot.
    pub fn validate(&self) -> Result<(), String> {
        fn token(s: &str) -> bool {
            !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic())
        }
        match self {
            Self::Twilio {
                account_sid,
                api_key_sid,
                secret,
            } => {
                if !(account_sid.starts_with("AC") && token(account_sid)) {
                    return Err(format!(
                        "{account_sid} is not a Twilio account SID (it starts with AC)"
                    ));
                }
                if let Some(key) = api_key_sid {
                    if !(key.starts_with("SK") && token(key)) {
                        return Err(format!(
                            "{key} is not a Twilio API key SID (it starts with SK)"
                        ));
                    }
                }
                if !token(secret) {
                    return Err(match api_key_sid {
                        Some(_) => "The API key's secret is required".into(),
                        None => "The Auth Token is required".into(),
                    });
                }
                Ok(())
            }
            Self::Telnyx { api_key } => {
                if !token(api_key) {
                    return Err("The Telnyx API key is required".into());
                }
                Ok(())
            }
        }
    }
}

/// The countries a connection may call unless the account says otherwise
/// (Q6).
pub fn default_allowed_countries() -> Vec<String> {
    vec!["US".into(), "CA".into()]
}

/// What an account is set to do, beside its credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PstnAccountSettings {
    /// ISO 3166 alpha-2 codes a connection on this account may call (the
    /// provider's outbound allow-list; classes of service still apply).
    #[serde(default = "default_allowed_countries")]
    pub allowed_countries: Vec<String>,
    /// TLS and SRTP to the provider: unset follows `[pstn]` (on when every
    /// edge URI is TLS), set overrides it (Q4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<bool>,
}

impl Default for PstnAccountSettings {
    fn default() -> Self {
        Self {
            allowed_countries: default_allowed_countries(),
            tls: None,
        }
    }
}

impl PstnAccountSettings {
    /// Countries upper-cased, deduplicated, and checked as alpha-2 codes.
    pub fn normalized(mut self) -> Result<Self, String> {
        let mut seen = Vec::new();
        for c in self.allowed_countries.drain(..) {
            let c = c.trim().to_ascii_uppercase();
            if c.len() != 2 || !c.chars().all(|ch| ch.is_ascii_uppercase()) {
                return Err(format!("{c} is not a two-letter country code"));
            }
            if !seen.contains(&c) {
                seen.push(c);
            }
        }
        if seen.is_empty() {
            return Err("An account must be allowed to call at least one country".into());
        }
        self.allowed_countries = seen;
        Ok(self)
    }
}

/// Whether the account's credentials last worked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum PstnAccountStatus {
    /// Never checked, or the provider could not be reached to check.
    #[default]
    Unchecked,
    Ok,
    /// The provider refused them; the reason says why in its words.
    Failing,
}

impl PstnAccountStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Ok => "ok",
            Self::Failing => "failing",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "ok" => Self::Ok,
            "failing" => Self::Failing,
            _ => Self::Unchecked,
        }
    }
}

/// An account with a provider.
#[derive(Debug, Clone)]
pub struct PstnAccount {
    /// `pstn-<hex>`.
    pub id: String,
    /// The tenant that pays; `None` is the platform's.
    pub tenant_id: Option<TenantId>,
    pub provider: PstnProviderKind,
    pub name: String,
    /// Opened: sealed at rest, never returned by the API.
    pub credentials: PstnCredentials,
    pub settings: PstnAccountSettings,
    pub status: PstnAccountStatus,
    pub status_reason: Option<String>,
    pub checked_at: Option<SystemTime>,
    pub created_by: Option<String>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl PstnAccount {
    /// A new id.
    pub fn new_id() -> String {
        format!("pstn-{}", uuid::Uuid::new_v4().simple())
    }

    /// Whether this is the platform's account.
    pub fn is_platform(&self) -> bool {
        self.tenant_id.is_none()
    }
}

/// The checked name of an account.
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The account's name is required".into());
    }
    if name.chars().count() > 100 {
        return Err("The account's name is at most 100 characters".into());
    }
    if name.chars().any(char::is_control) {
        return Err("The account's name cannot hold control characters".into());
    }
    Ok(name.to_string())
}

/// A platform account offered to a tenant (§3.1): whether it may buy
/// numbers from it, and how many it may hold there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstnOffer {
    pub account_id: String,
    pub tenant_id: TenantId,
    pub may_buy: bool,
    /// No limit when unset.
    pub max_numbers: Option<u32>,
    pub updated_at: SystemTime,
}

/// Where a provider's calls come from (§3.2), as its own pages publish
/// them, every region together: a connection's trunk takes calls from
/// these. `[pstn.ranges]` replaces a list.
///
/// - Twilio: the Elastic SIP Trunking signalling gateways
///   (twilio.com/docs/sip-trunking/ip-addresses, read 2026-12-03).
/// - Telnyx: the SIP proxies of every region (sip.telnyx.com, read
///   2026-12-03), with the Middle East's addresses from before and after
///   its move on 2026-12-09 and the /24 Telnyx asks to be allowed there.
pub fn signalling_ranges(provider: PstnProviderKind) -> Vec<String> {
    let ranges: &[&str] = match provider {
        PstnProviderKind::Twilio => &[
            "54.172.60.0/30",    // North America, Virginia
            "54.244.51.0/30",    // North America, Oregon
            "54.171.127.192/30", // Europe, Ireland
            "35.156.191.128/30", // Europe, Frankfurt
            "54.65.63.192/30",   // Asia-Pacific, Tokyo
            "54.169.127.128/30", // Asia-Pacific, Singapore
            "54.252.254.64/30",  // Asia-Pacific, Sydney
            "177.71.206.192/30", // South America, São Paulo
        ],
        PstnProviderKind::Telnyx => &[
            "192.76.120.10/32", // US
            "64.16.250.10/32",
            "185.246.41.140/32", // Europe
            "185.246.41.141/32",
            "103.115.244.145/32", // Australia
            "103.115.244.146/32",
            "192.76.120.31/32", // Canada
            "64.16.250.13/32",
            "185.246.42.128/32", // Middle East, until 2026-12-09
            "185.246.42.129/32",
            "185.246.43.0/24",    // Middle East
            "103.115.244.158/32", // Asia
            "103.115.244.159/32",
        ],
    };
    ranges.iter().map(|r| r.to_string()).collect()
}

/// An account's connection (§3.2): the provider's half by the ids of what
/// was made, and FCP's half, the trunk. The trunk holds the credentials FCP
/// calls out with, sealed as any trunk's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstnConnection {
    pub account_id: String,
    /// The provider's objects: Twilio `trunk_sid`, `credential_list_sid`;
    /// Telnyx `connection_id`, `outbound_voice_profile_id`.
    pub refs: BTreeMap<String, String>,
    /// FCP's trunk; `None` once it is gone, which a repair makes again.
    pub trunk_id: Option<TrunkId>,
    /// What the last look found different from what the connection should
    /// be, each named; empty when it matched.
    pub drift: Vec<String>,
    pub checked_at: Option<SystemTime>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

/// The store's refusal of a name the owner already uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameTaken(pub String);

impl std::fmt::Display for NameTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "An account named {} exists already", self.0)
    }
}

impl std::error::Error for NameTaken {}

/// Where accounts and offers are kept.
#[async_trait]
pub trait PstnAccountStore: Send + Sync {
    /// The platform's accounts (`tenant` `None`) or a tenant's own, by name.
    async fn list_pstn_accounts(
        &self,
        tenant: Option<&TenantId>,
    ) -> anyhow::Result<Vec<PstnAccount>>;

    /// One account, whoever owns it.
    async fn get_pstn_account(&self, id: &str) -> anyhow::Result<Option<PstnAccount>>;

    /// Keep an account, made or changed (by id); its credentials are
    /// sealed. A name another of the owner's accounts has is refused.
    async fn put_pstn_account(&self, account: &PstnAccount) -> anyhow::Result<()>;

    /// What the last check found.
    async fn set_pstn_account_status(
        &self,
        id: &str,
        status: PstnAccountStatus,
        reason: Option<&str>,
    ) -> anyhow::Result<()>;

    /// Forget an account and its offers; whether there was one.
    async fn delete_pstn_account(&self, id: &str) -> anyhow::Result<bool>;

    /// The tenants a platform account is offered to.
    async fn list_pstn_offers(&self, account_id: &str) -> anyhow::Result<Vec<PstnOffer>>;

    /// The platform accounts offered to a tenant.
    async fn pstn_offers_for_tenant(&self, tenant: &TenantId) -> anyhow::Result<Vec<PstnOffer>>;

    /// Offer a platform account to a tenant, or change the offer.
    async fn put_pstn_offer(&self, offer: &PstnOffer) -> anyhow::Result<()>;

    /// Withdraw an offer; whether there was one.
    async fn delete_pstn_offer(&self, account_id: &str, tenant: &TenantId) -> anyhow::Result<bool>;

    /// An account's connection, when it has one.
    async fn get_pstn_connection(&self, account_id: &str)
        -> anyhow::Result<Option<PstnConnection>>;

    /// Every connection, for the drift sweep.
    async fn list_pstn_connections(&self) -> anyhow::Result<Vec<PstnConnection>>;

    /// Keep a connection, made or changed.
    async fn put_pstn_connection(&self, connection: &PstnConnection) -> anyhow::Result<()>;

    /// What a look at the connection found.
    async fn set_pstn_connection_drift(
        &self,
        account_id: &str,
        drift: &[String],
    ) -> anyhow::Result<()>;

    /// Forget a connection; whether there was one.
    async fn delete_pstn_connection(&self, account_id: &str) -> anyhow::Result<bool>;

    /// The numbers held on an account, whoever's they are (§3.4).
    async fn list_pstn_numbers(&self, account_id: &str) -> anyhow::Result<Vec<crate::PhoneNumber>>;

    /// Numbers still on order with a provider, for the order sweep.
    async fn list_ordering_numbers(&self) -> anyhow::Result<Vec<crate::PhoneNumber>>;

    /// Numbers whose emergency registration the provider has not finished
    /// (registering, or clearing the old address first), for the sweep.
    async fn list_emergency_pending_numbers(&self) -> anyhow::Result<Vec<crate::PhoneNumber>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_checked() {
        let good = PstnCredentials::Twilio {
            account_sid: "AC123".into(),
            api_key_sid: None,
            secret: "token".into(),
        };
        assert!(good.validate().is_ok());
        let bad_sid = PstnCredentials::Twilio {
            account_sid: "XY123".into(),
            api_key_sid: None,
            secret: "token".into(),
        };
        assert!(bad_sid.validate().unwrap_err().contains("starts with AC"));
        let bad_key = PstnCredentials::Twilio {
            account_sid: "AC123".into(),
            api_key_sid: Some("AC999".into()),
            secret: "s".into(),
        };
        assert!(bad_key.validate().unwrap_err().contains("starts with SK"));
        let no_secret = PstnCredentials::Twilio {
            account_sid: "AC123".into(),
            api_key_sid: Some("SK1".into()),
            secret: String::new(),
        };
        assert_eq!(
            no_secret.validate().unwrap_err(),
            "The API key's secret is required"
        );
        assert!(PstnCredentials::Telnyx {
            api_key: "KEY 1".into()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn credentials_round_trip_and_hide_their_secrets() {
        let c = PstnCredentials::Twilio {
            account_sid: "AC1".into(),
            api_key_sid: Some("SK1".into()),
            secret: "hush".into(),
        };
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"provider\":\"twilio\""));
        assert_eq!(serde_json::from_str::<PstnCredentials>(&json).unwrap(), c);
        assert!(!format!("{c:?}").contains("hush"));
        assert_eq!(c.public_ref().as_deref(), Some("AC1 (key SK1)"));
        let t = PstnCredentials::Telnyx {
            api_key: "KEYsecret".into(),
        };
        assert!(!format!("{t:?}").contains("KEYsecret"));
        assert_eq!(t.public_ref(), None);
    }

    #[test]
    fn the_built_in_ranges_are_ranges() {
        for kind in [PstnProviderKind::Twilio, PstnProviderKind::Telnyx] {
            let ranges = signalling_ranges(kind);
            assert!(!ranges.is_empty());
            for r in ranges {
                assert!(r.parse::<ipnetwork::IpNetwork>().is_ok(), "{r}");
            }
        }
    }

    #[test]
    fn countries_are_normalized() {
        let s = PstnAccountSettings {
            allowed_countries: vec!["us".into(), " CA".into(), "US".into()],
            tls: None,
        }
        .normalized()
        .unwrap();
        assert_eq!(s.allowed_countries, vec!["US", "CA"]);
        assert!(PstnAccountSettings {
            allowed_countries: vec!["USA".into()],
            tls: None
        }
        .normalized()
        .is_err());
        assert!(PstnAccountSettings {
            allowed_countries: vec![],
            tls: None
        }
        .normalized()
        .is_err());
        let missing: PstnAccountSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.allowed_countries, vec!["US", "CA"]);
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(validate_name("  Main  ").unwrap(), "Main");
        assert!(validate_name(" ").is_err());
        assert!(validate_name("a\nb").is_err());
        assert!(validate_name(&"x".repeat(101)).is_err());
    }
}
