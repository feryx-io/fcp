//! The platform's webhooks (`docs/CONFIGURATION_IN_DATABASE.md` C9f1): what
//! a call manager's `[events] webhooks` held, kept as rows of
//! `webhook_endpoints` with no tenant.
//!
//! A platform webhook is a URL every call manager posts its own events to,
//! as each did for the webhooks in its file: the event as JSON, signed with
//! the webhook's secret when it has one (`X-FCP-Signature: t=<unix>,
//! v1=<hex>`, as a tenant's webhooks are, `docs/WEBHOOKS.md`). It is a
//! platform administrator's; tenants' webhooks are the rows with a tenant,
//! delivered by the events server.

use serde::{Deserialize, Serialize};
use std::time::SystemTime;
use uuid::Uuid;

/// The event categories a platform webhook may be limited to: the names a
/// call manager's `[events] webhooks` `event_types` understood. None is
/// every event.
pub const EVENT_CATEGORIES: &[&str] = &[
    "call",
    "media",
    "queue",
    "recording",
    "system",
    "user",
    "registration",
    "voicemail",
    "conference",
    "ivr",
    "flow",
];

/// One platform webhook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlatformWebhook {
    /// `pwh-<uuid>`.
    pub id: String,
    /// The `http` or `https` URL events are posted to; one webhook per URL.
    pub url: String,
    /// Event categories ([`EVENT_CATEGORIES`]), lower case; empty is every
    /// event.
    #[serde(default)]
    pub events: Vec<String>,
    /// Signs each delivery when set. Sealed at rest and never returned by
    /// the API.
    #[serde(default)]
    pub secret: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(with = "crate::storage::system_time_serde")]
    pub created_at: SystemTime,
    #[serde(with = "crate::storage::system_time_serde")]
    pub updated_at: SystemTime,
}

impl PlatformWebhook {
    /// A new webhook posting every event to `url`, enabled, unsigned.
    pub fn new(url: impl Into<String>) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("pwh-{}", Uuid::new_v4()),
            url: url.into(),
            events: Vec::new(),
            secret: None,
            enabled: true,
            description: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// The categories in `events`, lower case, trimmed and each once; an
    /// error names the first that is not one of [`EVENT_CATEGORIES`].
    pub fn categories(events: &[String]) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = Vec::new();
        for raw in events {
            let name = raw.trim().to_ascii_lowercase();
            if !EVENT_CATEGORIES.contains(&name.as_str()) {
                return Err(format!(
                    "unknown event category {raw:?}: one of {}",
                    EVENT_CATEGORIES.join(", ")
                ));
            }
            if !out.contains(&name) {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// What is wrong with this webhook, if anything: an `http` or `https`
    /// URL with a host, known categories, a description of at most 256
    /// characters and a secret, when set, that is not empty.
    pub fn validate(&self) -> Result<(), String> {
        let url = url::Url::parse(self.url.trim())
            .map_err(|e| format!("url {:?} does not read: {e}", self.url))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(format!(
                "url {:?} must be http or https, with a host",
                self.url
            ));
        }
        Self::categories(&self.events)?;
        if self
            .description
            .as_ref()
            .is_some_and(|d| d.chars().count() > 256)
        {
            return Err("a description may be at most 256 characters".to_string());
        }
        if self.secret.as_ref().is_some_and(|s| s.is_empty()) {
            return Err("a secret, when set, must not be empty".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_platform_webhook_may_say() {
        let mut hook = PlatformWebhook::new("http://127.0.0.1:9000/events");
        assert_eq!(hook.validate(), Ok(()));
        hook.events = vec!["Call".into(), "queue".into(), "call".into()];
        assert_eq!(hook.validate(), Ok(()));
        assert_eq!(
            PlatformWebhook::categories(&hook.events).unwrap(),
            ["call", "queue"]
        );
        hook.events = vec!["calls".into()];
        assert!(hook.validate().unwrap_err().contains("calls"));
        hook.events.clear();
        hook.url = "ftp://example.com/x".into();
        assert!(hook.validate().is_err());
        hook.url = "not a url".into();
        assert!(hook.validate().is_err());
        hook.url = "https://hooks.example.com/fcp".into();
        hook.secret = Some(String::new());
        assert!(hook.validate().is_err());
        hook.secret = Some("s3cret".into());
        assert_eq!(hook.validate(), Ok(()));
    }
}
