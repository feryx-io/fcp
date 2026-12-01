//! The email channel: the notice as a message over SMTP
//! (`docs/E911_BLOCK_2.md` §8.1), through the tenant's relay
//! (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5).

use crate::relay::{Outgoing, Relays};
use crate::NotificationChannel;
use async_trait::async_trait;
use fcp_core::e911::notify::{ContactKind, EmergencyNotice, NotifyContact};
use fcp_core::email_relay::{EmailRelay, RelaySecurity};
use std::time::Duration;

/// How this deployment sends email when the database names no relay:
/// the events server's `[notifications.smtp]`.
#[derive(Debug, Clone)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    /// `starttls` (the default), `tls` for an implicit TLS port, or
    /// `none` — which only a relay on the same host should ever use.
    pub encryption: String,
    pub username: Option<String>,
    pub password: Option<String>,
    /// The address the notice comes from.
    pub from: String,
    pub timeout: Duration,
}

impl SmtpSettings {
    /// The file's relay in the database's terms.
    pub fn relay(&self) -> anyhow::Result<EmailRelay> {
        let (from_name, from_address) = match self.from.parse::<lettre::message::Mailbox>() {
            Ok(mailbox) => (mailbox.name, mailbox.email.to_string()),
            Err(e) => anyhow::bail!("notifications.smtp.from is not an address: {e}"),
        };
        Ok(EmailRelay {
            host: self.host.clone(),
            port: self.port,
            security: RelaySecurity::parse(&self.encryption),
            username: self.username.clone(),
            password: self.password.clone(),
            from_address,
            from_name,
            reply_to: None,
        })
    }
}

/// Sends the notice by email.
pub struct EmailChannel {
    relays: Relays,
}

impl EmailChannel {
    /// A channel sending through the file's relay alone.
    pub fn new(settings: &SmtpSettings) -> anyhow::Result<Self> {
        Ok(Self {
            relays: Relays::new(None, Some(settings.relay()?), settings.timeout),
        })
    }

    /// A channel sending through the tenant's relay, else the platform's.
    pub fn with_relays(relays: Relays) -> Self {
        Self { relays }
    }
}

#[async_trait]
impl NotificationChannel for EmailChannel {
    fn kind(&self) -> ContactKind {
        ContactKind::Email
    }

    async fn deliver(
        &self,
        contact: &NotifyContact,
        notice: &EmergencyNotice,
    ) -> anyhow::Result<()> {
        // An emergency notice is read now or not at all: plain text.
        self.relays
            .send(
                &notice.tenant_id,
                &Outgoing {
                    to: contact.target.clone(),
                    subject: notice.subject(),
                    text: notice.text(),
                    html: None,
                    attachments: Vec::new(),
                },
            )
            .await
    }
}
