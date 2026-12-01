//! Email relays (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5): the SMTP server
//! the platform's mail goes out through, and a tenant's own when it has one.
//! A tenant's mail takes its own relay, else the platform's.

use crate::TenantId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// How the connection to the relay is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum RelaySecurity {
    /// A plain connection upgraded with STARTTLS, which must be offered.
    #[default]
    Starttls,
    /// TLS from the first byte (usually port 465).
    Tls,
    /// No encryption: only for a relay on the same host or network.
    None,
}

impl RelaySecurity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starttls => "starttls",
            Self::Tls => "tls",
            Self::None => "none",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "tls" | "implicit" | "smtps" => Self::Tls,
            "none" => Self::None,
            _ => Self::Starttls,
        }
    }
}

/// An SMTP relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailRelay {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: RelaySecurity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Opened: sealed at rest, never returned by the API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// The address mail comes from.
    pub from_address: String,
    /// The name it comes from ("Acme Phones").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

/// A loose check that `s` is an email address: something, `@`, a dotted or
/// bare host, no spaces or angle brackets.
pub fn looks_like_address(s: &str) -> bool {
    let s = s.trim();
    let Some((local, domain)) = s.rsplit_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c == '<' || c == '>' || c == ',')
}

impl EmailRelay {
    /// Why this relay cannot be used, if it cannot.
    pub fn validate(&self) -> Result<(), String> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err("The relay's host is required".into());
        }
        if host.contains(char::is_whitespace) || host.contains('/') {
            return Err(format!("{host} is not a host name"));
        }
        if self.port == 0 {
            return Err("The relay's port is required".into());
        }
        if !looks_like_address(&self.from_address) {
            return Err(format!(
                "{} is not an email address",
                self.from_address.trim()
            ));
        }
        if let Some(reply) = self.reply_to.as_deref().filter(|r| !r.trim().is_empty()) {
            if !looks_like_address(reply) {
                return Err(format!("{} is not an email address", reply.trim()));
            }
        }
        if let Some(name) = &self.from_name {
            if name.contains(['\r', '\n', '"']) {
                return Err("The sender's name cannot hold quotes or line breaks".into());
            }
        }
        if self.password.as_deref().is_some_and(|p| !p.is_empty())
            && self.username.as_deref().is_none_or(|u| u.trim().is_empty())
        {
            return Err("A password needs a username".into());
        }
        Ok(())
    }

    /// Empty strings as absent, and the host and addresses trimmed.
    pub fn normalized(mut self) -> Self {
        fn opt(v: Option<String>) -> Option<String> {
            v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        }
        self.host = self.host.trim().to_string();
        self.from_address = self.from_address.trim().to_string();
        self.username = opt(self.username);
        self.from_name = opt(self.from_name);
        self.reply_to = opt(self.reply_to);
        self.password = self.password.filter(|p| !p.is_empty());
        self
    }
}

/// A tenant's own relay as it crosses a site's link
/// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7), its password opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedRelay {
    pub tenant_id: TenantId,
    pub relay: EmailRelay,
}

/// The platform's relay as a site's heartbeat is told it: none when the
/// platform has none, so a site forgets one removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformRelayDown {
    #[serde(default)]
    pub relay: Option<EmailRelay>,
}

/// A relay as kept.
#[derive(Debug, Clone)]
pub struct StoredRelay {
    pub relay: EmailRelay,
    pub updated_by: Option<String>,
    pub updated_at: SystemTime,
}

/// Where the relays are kept. `None` for a tenant is the platform's.
#[async_trait]
pub trait EmailRelayStore: Send + Sync {
    /// The platform's relay (`tenant` `None`) or a tenant's own, its
    /// password opened.
    async fn get_email_relay(
        &self,
        tenant: Option<&TenantId>,
    ) -> anyhow::Result<Option<StoredRelay>>;

    /// Keep a relay; its password is sealed.
    async fn put_email_relay(
        &self,
        tenant: Option<&TenantId>,
        relay: &EmailRelay,
        by: Option<&str>,
    ) -> anyhow::Result<()>;

    /// Forget a relay; whether there was one.
    async fn delete_email_relay(&self, tenant: Option<&TenantId>) -> anyhow::Result<bool>;

    /// The relay `tenant`'s mail goes out through: its own, else the
    /// platform's; and whether it is the tenant's own.
    async fn email_relay_for(
        &self,
        tenant: &TenantId,
    ) -> anyhow::Result<Option<(EmailRelay, bool)>> {
        if let Some(own) = self.get_email_relay(Some(tenant)).await? {
            return Ok(Some((own.relay, true)));
        }
        Ok(self
            .get_email_relay(None)
            .await?
            .map(|platform| (platform.relay, false)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay() -> EmailRelay {
        EmailRelay {
            host: "smtp.example.com".into(),
            port: 587,
            security: RelaySecurity::Starttls,
            username: Some("mailer".into()),
            password: Some("secret".into()),
            from_address: "phones@example.com".into(),
            from_name: Some("Example Phones".into()),
            reply_to: None,
        }
    }

    #[test]
    fn a_relay_is_checked() {
        assert!(relay().validate().is_ok());
        let mut r = relay();
        r.host = " ".into();
        assert!(r.validate().is_err());
        let mut r = relay();
        r.from_address = "phones".into();
        assert!(r.validate().is_err());
        let mut r = relay();
        r.reply_to = Some("a b@c".into());
        assert!(r.validate().is_err());
        let mut r = relay();
        r.username = None;
        assert_eq!(r.validate().unwrap_err(), "A password needs a username");
        let mut r = relay();
        r.from_name = Some("Evil\r\nBcc: x@y".into());
        assert!(r.validate().is_err());
        let mut r = relay();
        r.port = 0;
        assert!(r.validate().is_err());
    }

    #[test]
    fn empty_fields_are_absent() {
        let mut r = relay();
        r.username = Some(" ".into());
        r.password = Some(String::new());
        r.reply_to = Some("".into());
        let r = r.normalized();
        assert_eq!(r.username, None);
        assert_eq!(r.password, None);
        assert_eq!(r.reply_to, None);
    }

    #[test]
    fn security_reads_the_old_names() {
        assert_eq!(RelaySecurity::parse("smtps"), RelaySecurity::Tls);
        assert_eq!(RelaySecurity::parse("none"), RelaySecurity::None);
        assert_eq!(RelaySecurity::parse("anything"), RelaySecurity::Starttls);
        assert_eq!(
            serde_json::to_string(&RelaySecurity::Starttls).unwrap(),
            "\"starttls\""
        );
    }
}
