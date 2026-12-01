//! Mail through a relay (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5): the
//! tenant's own, else the platform's in the database, else the events
//! server's `[notifications.smtp]`. Read at each message, so a relay saved
//! in the admin is used from the next message on without a restart.

use fcp_core::email_relay::{EmailRelay, EmailRelayStore, RelaySecurity};
use fcp_core::TenantId;
use lettre::message::{header::ContentType, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::sync::Arc;
use std::time::Duration;

/// One message to send.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub to: String,
    pub subject: String,
    pub text: String,
    /// An HTML alternative to the text, when there is one.
    pub html: Option<String>,
}

/// The transport for `relay`.
fn transport(
    relay: &EmailRelay,
    timeout: Duration,
) -> anyhow::Result<AsyncSmtpTransport<Tokio1Executor>> {
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&relay.host)
        .port(relay.port)
        .timeout(Some(timeout));
    builder = match relay.security {
        RelaySecurity::None => builder.tls(Tls::None),
        RelaySecurity::Tls => builder.tls(Tls::Wrapper(TlsParameters::new(relay.host.clone())?)),
        // Required rather than opportunistic: mail is not sent in the clear
        // because a server forgot to offer STARTTLS.
        RelaySecurity::Starttls => {
            builder.tls(Tls::Required(TlsParameters::new(relay.host.clone())?))
        }
    };
    if let Some(username) = relay.username.clone().filter(|u| !u.is_empty()) {
        builder = builder.credentials(Credentials::new(
            username,
            relay.password.clone().unwrap_or_default(),
        ));
    }
    Ok(builder.build())
}

/// The message `outgoing` as `relay` sends it.
fn message(relay: &EmailRelay, outgoing: &Outgoing) -> anyhow::Result<Message> {
    let from = Mailbox::new(
        relay.from_name.clone().filter(|n| !n.is_empty()),
        relay
            .from_address
            .parse()
            .map_err(|e| anyhow::anyhow!("{} is not an address: {e}", relay.from_address))?,
    );
    let to: Mailbox = outgoing
        .to
        .parse()
        .map_err(|e| anyhow::anyhow!("{} is not an address: {e}", outgoing.to))?;
    let mut builder = Message::builder()
        .from(from)
        .to(to)
        .subject(&outgoing.subject);
    if let Some(reply) = relay.reply_to.as_deref().filter(|r| !r.is_empty()) {
        builder = builder.reply_to(
            reply
                .parse()
                .map_err(|e| anyhow::anyhow!("{reply} is not an address: {e}"))?,
        );
    }
    Ok(match &outgoing.html {
        Some(html) => builder.multipart(MultiPart::alternative_plain_html(
            outgoing.text.clone(),
            html.clone(),
        ))?,
        None => builder.singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_PLAIN)
                .body(outgoing.text.clone()),
        )?,
    })
}

/// Send one message through `relay`.
pub async fn send(
    relay: &EmailRelay,
    outgoing: &Outgoing,
    timeout: Duration,
) -> anyhow::Result<()> {
    let message = message(relay, outgoing)?;
    transport(relay, timeout)?.send(message).await?;
    Ok(())
}

/// Where a tenant's mail goes out.
#[derive(Clone)]
pub struct Relays {
    store: Option<Arc<dyn EmailRelayStore>>,
    fallback: Option<EmailRelay>,
    timeout: Duration,
}

impl Relays {
    /// Relays read from `store`, with `fallback` (the events server's file)
    /// where the database has none.
    pub fn new(
        store: Option<Arc<dyn EmailRelayStore>>,
        fallback: Option<EmailRelay>,
        timeout: Duration,
    ) -> Self {
        Self {
            store,
            fallback,
            timeout,
        }
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The relay `tenant`'s mail goes out through.
    pub async fn for_tenant(&self, tenant: &TenantId) -> anyhow::Result<EmailRelay> {
        if let Some(store) = &self.store {
            if let Some((relay, _)) = store.email_relay_for(tenant).await? {
                return Ok(relay);
            }
        }
        self.fallback.clone().ok_or_else(|| {
            anyhow::anyhow!("No email relay is set (System › Email, or the tenant's own)")
        })
    }

    /// Send `outgoing` for `tenant`.
    pub async fn send(&self, tenant: &TenantId, outgoing: &Outgoing) -> anyhow::Result<()> {
        let relay = self.for_tenant(tenant).await?;
        send(&relay, outgoing, self.timeout).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay() -> EmailRelay {
        EmailRelay {
            host: "localhost".into(),
            port: 25,
            security: RelaySecurity::None,
            username: None,
            password: None,
            from_address: "phones@example.com".into(),
            from_name: Some("Example Phones".into()),
            reply_to: Some("help@example.com".into()),
        }
    }

    #[test]
    fn a_message_names_its_sender_and_reply_to() {
        let m = message(
            &relay(),
            &Outgoing {
                to: "a@example.com".into(),
                subject: "Hello".into(),
                text: "Hi".into(),
                html: Some("<p>Hi</p>".into()),
            },
        )
        .unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(
            raw.contains("From: \"Example Phones\" <phones@example.com>"),
            "{raw}"
        );
        assert!(raw.contains("Reply-To: help@example.com"), "{raw}");
        assert!(raw.contains("multipart/alternative"), "{raw}");
    }

    #[tokio::test]
    async fn without_any_relay_it_says_so() {
        let relays = Relays::new(None, None, Duration::from_secs(1));
        let err = relays.for_tenant(&TenantId::new()).await.unwrap_err();
        assert!(err.to_string().contains("No email relay"));
    }
}
