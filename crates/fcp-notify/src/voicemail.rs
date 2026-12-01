//! Voicemail by email (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6).
//!
//! A message left in a mailbox that asks for email is queued as a row in
//! `email_deliveries` when `voicemail.message_recorded` is heard. When the
//! mailbox wants the transcription and it is not there yet, the row waits
//! up to a minute; `voicemail.transcribed` makes it due at once. The rows
//! that are due are claimed by one events server at a time and sent through
//! the tenant's relay, the email built from the message as it is then: the
//! caller, time, length, the transcription and the audio. A failure is
//! tried again three times over ten minutes, and the last raises
//! `email.failed`. A mailbox with `delete_after_email` loses the message
//! once it has been sent.

use crate::relay::{Attachment, Outgoing, Relays};
use fcp_core::branding::BrandStore;
use fcp_core::email_delivery::{
    next_retry, AttemptOutcome, DeliveryKind, DeliveryStatus, EmailDelivery, EmailDeliveryStore,
    NewDelivery,
};
use fcp_core::storage::{CredentialStore, TenantStore, VoicemailStore};
use fcp_core::{TenantId, VoicemailMailbox, VoicemailMessage};
use fcp_events::{EventPublisher, PlatformEvent, SystemEvent, VoicemailEvent};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tracing::{debug, info, warn};

/// How the mailer behaves.
#[derive(Debug, Clone)]
pub struct MailerSettings {
    /// Where people reach the admin (`https://pbx.example.com`): the
    /// email links to the user's voicemail page there and shows the
    /// tenant's logo from it. Unset, neither.
    pub public_url: Option<String>,
    /// How long an email waits for the message's transcription.
    pub transcription_wait: Duration,
    /// Audio larger than this is not attached; the email says so.
    pub max_attachment_bytes: usize,
    /// How long a claimed email is held before another server may take it.
    pub lease: Duration,
}

impl Default for MailerSettings {
    fn default() -> Self {
        Self {
            public_url: None,
            transcription_wait: Duration::from_secs(60),
            max_attachment_bytes: 15 * 1024 * 1024,
            lease: Duration::from_secs(300),
        }
    }
}

/// Where a message's audio is read.
#[derive(Clone)]
pub enum AudioSource {
    /// The admin's internal route, `/internal/voicemail/messages/{id}/audio`,
    /// with the events server's token: it reaches a message wherever the
    /// admin can, at a site through its link included.
    Admin {
        base_url: String,
        token: Option<String>,
        client: reqwest::Client,
    },
    /// The path the message names, on a volume shared with the voicemail
    /// nodes.
    Local,
    /// The path the message names with `from` read as `to`: the voicemail
    /// nodes' volume mounted elsewhere here (a site's link reads the call
    /// manager's `/app/data` at its own mount point).
    Rebased {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
}

impl AudioSource {
    pub fn admin(base_url: &str, token: Option<String>) -> anyhow::Result<Self> {
        Ok(Self::Admin {
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()?,
        })
    }

    async fn fetch(&self, message: &VoicemailMessage) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Local => Ok(tokio::fs::read(&message.recording_path).await?),
            Self::Rebased { from, to } => {
                let path = std::path::Path::new(&message.recording_path);
                if path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    anyhow::bail!("the message's path climbs out of its directory");
                }
                let path = match path.strip_prefix(from) {
                    Ok(rest) => to.join(rest),
                    Err(_) if path.is_relative() => to.join(path),
                    Err(_) => anyhow::bail!("the message's audio is not under {}", from.display()),
                };
                Ok(tokio::fs::read(path).await?)
            }
            Self::Admin {
                base_url,
                token,
                client,
            } => {
                let mut request = client.get(format!(
                    "{base_url}/internal/voicemail/messages/{}/audio",
                    message.id
                ));
                if let Some(token) = token {
                    request = request.bearer_auth(token);
                }
                let response = request.send().await?;
                let status = response.status();
                if !status.is_success() {
                    anyhow::bail!("the admin answered {status}");
                }
                Ok(response.bytes().await?.to_vec())
            }
        }
    }
}

/// The stores the mailer reads and writes.
#[derive(Clone)]
pub struct MailerStores {
    pub deliveries: Arc<dyn EmailDeliveryStore>,
    pub voicemail: Arc<dyn VoicemailStore>,
    pub users: Arc<dyn CredentialStore>,
    pub tenants: Arc<dyn TenantStore>,
    pub brands: Option<Arc<dyn BrandStore>>,
}

/// Sends voicemail by email.
pub struct VoicemailMailer {
    relays: Relays,
    stores: MailerStores,
    audio: AudioSource,
    events: Option<Arc<dyn EventPublisher>>,
    settings: MailerSettings,
}

impl VoicemailMailer {
    pub fn new(
        relays: Relays,
        stores: MailerStores,
        audio: AudioSource,
        settings: MailerSettings,
    ) -> Self {
        Self {
            relays,
            stores,
            audio,
            events: None,
            settings,
        }
    }

    /// Publish `email.failed` and, for a mailbox that deletes what it
    /// emails, `voicemail.message_deleted`.
    pub fn with_events(mut self, events: Arc<dyn EventPublisher>) -> Self {
        self.events = Some(events);
        self
    }

    /// Queue a recorded message's email, or let a transcription's email go.
    /// An error means the event should be handed over again; queueing is
    /// idempotent, so that is safe.
    pub async fn on_event(&self, event: &PlatformEvent) -> anyhow::Result<()> {
        match event {
            PlatformEvent::Voicemail(VoicemailEvent::MessageRecorded { message_id, .. }) => {
                self.queue(message_id).await
            }
            PlatformEvent::Voicemail(VoicemailEvent::MessageTranscribed { message_id, .. }) => {
                if self.stores.deliveries.email_transcribed(message_id).await? {
                    debug!(message_id = %message_id, "Transcribed: its email is due");
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Queue the email for `message_id`, if its mailbox asks for one.
    pub async fn queue(&self, message_id: &str) -> anyhow::Result<()> {
        let Some(message) = self.stores.voicemail.get_message(message_id).await? else {
            debug!(message_id, "No such message (deleted already?): no email");
            return Ok(());
        };
        let Some(mailbox) = self
            .stores
            .voicemail
            .get_mailbox(&message.mailbox_id)
            .await?
        else {
            return Ok(());
        };
        if !mailbox.email_notification {
            return Ok(());
        }
        let Some(to) = self.recipient(&mailbox).await? else {
            warn!(
                mailbox_id = %mailbox.id,
                "The mailbox asks for email and neither it nor its owner has an address"
            );
            return Ok(());
        };
        let awaiting = wants_transcription(&mailbox) && message.transcription.is_none();
        let now = SystemTime::now();
        let new = NewDelivery {
            tenant_id: Some(mailbox.tenant_id),
            kind: DeliveryKind::Voicemail,
            reference: Some(message.id.clone()),
            to_address: to,
            subject: subject(&message),
            due_at: if awaiting {
                now + self.settings.transcription_wait
            } else {
                now
            },
            awaiting_transcription: awaiting,
        };
        match self.stores.deliveries.queue_email(&new).await? {
            Some(id) => info!(
                delivery = id,
                message_id = %message.id,
                awaiting_transcription = awaiting,
                "Voicemail email queued"
            ),
            None => debug!(message_id = %message.id, "Voicemail email already queued"),
        }
        Ok(())
    }

    /// The mailbox's address, else its owner's.
    async fn recipient(&self, mailbox: &VoicemailMailbox) -> anyhow::Result<Option<String>> {
        let own = mailbox
            .email_address
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty());
        if let Some(own) = own {
            return Ok(Some(own.to_string()));
        }
        Ok(self
            .stores
            .users
            .get_user_by_id(&mailbox.user_id)
            .await?
            .and_then(|u| u.email)
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty()))
    }

    /// Send what is due, up to `limit`; how many were tried.
    pub async fn run_due(&self, limit: i64) -> usize {
        let due = match self
            .stores
            .deliveries
            .claim_due_emails(limit, self.settings.lease)
            .await
        {
            Ok(due) => due,
            Err(e) => {
                warn!(error = %e, "Could not read the emails that are due");
                return 0;
            }
        };
        let count = due.len();
        for delivery in due {
            self.attempt(delivery).await;
        }
        count
    }

    /// One attempt at one email, and what it leaves behind.
    async fn attempt(&self, delivery: EmailDelivery) {
        let attempt = delivery.attempts + 1;
        let built = self.build(&delivery).await;
        let (message, mailbox, outgoing) = match built {
            Ok(Built::Send {
                message,
                mailbox,
                outgoing,
            }) => (message, mailbox, outgoing),
            Ok(Built::Nothing(why)) => {
                // Nothing to retry: the message or mailbox has gone.
                info!(delivery = delivery.id, why = %why, "Voicemail email not sent");
                self.record(
                    &delivery,
                    AttemptOutcome {
                        status: DeliveryStatus::Failed,
                        error: Some(why),
                        next_attempt_at: None,
                    },
                )
                .await;
                return;
            }
            Err(e) => {
                self.failed(&delivery, attempt, format!("{e:#}")).await;
                return;
            }
        };
        let tenant = message_tenant(&delivery, &mailbox);
        match self.relays.send(&tenant, &outgoing).await {
            Ok(()) => {
                info!(
                    delivery = delivery.id,
                    message_id = %message.id,
                    attempt,
                    attachments = outgoing.attachments.len(),
                    "Voicemail email sent"
                );
                self.record(
                    &delivery,
                    AttemptOutcome {
                        status: DeliveryStatus::Sent,
                        error: None,
                        next_attempt_at: None,
                    },
                )
                .await;
                if mailbox.delete_after_email {
                    self.delete_message(&mailbox, &message).await;
                }
            }
            Err(e) => self.failed(&delivery, attempt, format!("{e:#}")).await,
        }
    }

    async fn failed(&self, delivery: &EmailDelivery, attempt: u32, error: String) {
        let error = truncate(&error, 500);
        let next = next_retry(attempt);
        warn!(
            delivery = delivery.id,
            attempt,
            retry_in_secs = next.map(|d| d.as_secs()),
            error = %error,
            "Voicemail email not sent"
        );
        self.record(
            delivery,
            AttemptOutcome {
                status: if next.is_some() {
                    DeliveryStatus::Retrying
                } else {
                    DeliveryStatus::Failed
                },
                error: Some(error.clone()),
                next_attempt_at: next.map(|d| SystemTime::now() + d),
            },
        )
        .await;
        if next.is_none() {
            self.announce_failure(delivery, attempt, &error).await;
        }
    }

    async fn record(&self, delivery: &EmailDelivery, outcome: AttemptOutcome) {
        if let Err(e) = self
            .stores
            .deliveries
            .record_email_attempt(delivery.id, &outcome)
            .await
        {
            warn!(delivery = delivery.id, error = %e, "Email attempt not recorded");
        }
    }

    async fn announce_failure(&self, delivery: &EmailDelivery, attempts: u32, error: &str) {
        let Some(events) = &self.events else { return };
        let event = PlatformEvent::System(SystemEvent::EmailFailed {
            tenant_id: delivery.tenant_id,
            delivery_id: format!("email-{}", delivery.id),
            kind: delivery.kind.as_str().to_string(),
            reference: delivery.reference.clone(),
            to: delivery.to_address.clone(),
            attempts,
            error: truncate(error, 200),
            timestamp: SystemTime::now(),
        });
        if let Err(e) = events.publish(event).await {
            warn!(error = %e, "Could not publish email.failed");
        }
    }

    /// The message is in the inbox now; the mailbox wants it nowhere else.
    async fn delete_message(&self, mailbox: &VoicemailMailbox, message: &VoicemailMessage) {
        if let Err(e) = self.stores.voicemail.delete_message(&message.id).await {
            // A legal hold refuses the delete: the message stays.
            warn!(message_id = %message.id, error = %e, "Emailed message not deleted");
            return;
        }
        info!(message_id = %message.id, "Emailed message deleted, as its mailbox asks");
        if let Some(events) = &self.events {
            let event = PlatformEvent::Voicemail(VoicemailEvent::MessageDeleted {
                tenant_id: Some(mailbox.tenant_id),
                mailbox_id: mailbox.id.clone(),
                message_id: message.id.clone(),
                timestamp: SystemTime::now(),
            });
            if let Err(e) = events.publish(event).await {
                warn!(error = %e, "Could not publish voicemail.message_deleted");
            }
        }
    }

    /// The email for `delivery` as the message is now.
    async fn build(&self, delivery: &EmailDelivery) -> anyhow::Result<Built> {
        if delivery.kind != DeliveryKind::Voicemail {
            return Ok(Built::Nothing(format!(
                "{} emails are not resent",
                delivery.kind.as_str()
            )));
        }
        let Some(message_id) = delivery.reference.as_deref() else {
            return Ok(Built::Nothing("names no message".into()));
        };
        let Some(message) = self.stores.voicemail.get_message(message_id).await? else {
            return Ok(Built::Nothing("the message was deleted first".into()));
        };
        let Some(mailbox) = self
            .stores
            .voicemail
            .get_mailbox(&message.mailbox_id)
            .await?
        else {
            return Ok(Built::Nothing("the mailbox was deleted".into()));
        };
        let tenant = self.stores.tenants.get_tenant(&mailbox.tenant_id).await?;
        let brand = match &self.stores.brands {
            Some(brands) => brands
                .get_brand(&mailbox.tenant_id)
                .await
                .unwrap_or_else(|e| {
                    warn!(error = %e, "The tenant's brand is unreadable; sent unbranded");
                    None
                }),
            None => None,
        };
        let from_name = brand
            .as_ref()
            .map(|b| b.app_name.clone())
            .filter(|n| !n.trim().is_empty())
            .or_else(|| tenant.as_ref().map(|t| t.name.clone()))
            .unwrap_or_else(|| "Your phone system".to_string());
        let timezone = tenant.as_ref().and_then(|t| t.calling.timezone.clone());

        let mut audio = AudioNote::NotAsked;
        let mut attachments = Vec::new();
        if mailbox.attach_audio {
            match self.audio.fetch(&message).await {
                Ok(data) if data.len() > self.settings.max_attachment_bytes => {
                    audio = AudioNote::TooLarge;
                }
                Ok(data) => {
                    attachments.push(Attachment {
                        filename: format!("voicemail-{}.wav", short_id(&message.id)),
                        content_type: "audio/wav".into(),
                        data,
                    });
                    audio = AudioNote::Attached;
                }
                Err(e) => {
                    // Told without it rather than not told: the message is
                    // still on the phone and the voicemail page.
                    warn!(message_id = %message.id, error = %e, "The recording could not be fetched; sent without it");
                    audio = AudioNote::Unavailable;
                }
            }
        }
        let content = Content {
            app_name: &from_name,
            message: &message,
            mailbox: &mailbox,
            timezone: timezone.as_deref(),
            transcription: if mailbox.include_transcription {
                Some(match message.transcription.as_deref() {
                    Some(text) if !text.trim().is_empty() => Transcription::Text(text),
                    Some(_) => Transcription::Empty,
                    None if wants_transcription(&mailbox) => Transcription::NotReady,
                    None => Transcription::Off,
                })
            } else {
                None
            },
            audio,
            link: self
                .settings
                .public_url
                .as_deref()
                .map(|u| format!("{}/user/voicemail", u.trim_end_matches('/'))),
            logo: match (
                &self.settings.public_url,
                brand.as_ref().and_then(|b| b.logo.clone()),
            ) {
                (Some(u), Some(sha)) => {
                    Some(format!("{}/brand/v1/assets/{sha}", u.trim_end_matches('/')))
                }
                _ => None,
            },
        };
        let outgoing = Outgoing {
            to: delivery.to_address.clone(),
            subject: subject(&message),
            text: content.text(),
            html: Some(content.html()),
            attachments,
        };
        Ok(Built::Send {
            message: Box::new(message),
            mailbox: Box::new(mailbox),
            outgoing,
        })
    }
}

enum Built {
    Send {
        message: Box<VoicemailMessage>,
        mailbox: Box<VoicemailMailbox>,
        outgoing: Outgoing,
    },
    /// Nothing to send, for this reason.
    Nothing(String),
}

fn message_tenant(delivery: &EmailDelivery, mailbox: &VoicemailMailbox) -> TenantId {
    delivery.tenant_id.unwrap_or(mailbox.tenant_id)
}

/// The mailbox asks for the transcription in the email and has one made.
fn wants_transcription(mailbox: &VoicemailMailbox) -> bool {
    mailbox.include_transcription && mailbox.transcription_enabled
}

/// The caller's number as a person reads it: the user part of a SIP URI.
fn number(caller: &str) -> String {
    let c = caller.trim();
    let c = c
        .strip_prefix("sips:")
        .or_else(|| c.strip_prefix("sip:"))
        .or_else(|| c.strip_prefix("tel:"))
        .unwrap_or(c);
    let user = c.split(['@', ';']).next().unwrap_or(c).trim();
    if user.is_empty() {
        "an unknown caller".to_string()
    } else {
        user.to_string()
    }
}

/// "New voicemail from <name> <number>" (Q6).
pub fn subject(message: &VoicemailMessage) -> String {
    let number = number(&message.caller);
    match message
        .caller_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != number)
    {
        Some(name) => format!("New voicemail from {name} {number}"),
        None => format!("New voicemail from {number}"),
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn length(secs: u32) -> String {
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// When the message was left, in the tenant's timezone when it has one.
fn when(at: SystemTime, timezone: Option<&str>) -> String {
    let utc: chrono::DateTime<chrono::Utc> = at.into();
    match timezone.and_then(|tz| tz.parse::<chrono_tz::Tz>().ok()) {
        Some(tz) => utc
            .with_timezone(&tz)
            .format("%a %-d %b %Y, %H:%M %Z")
            .to_string(),
        None => utc.format("%a %-d %b %Y, %H:%M UTC").to_string(),
    }
}

enum Transcription<'a> {
    Text(&'a str),
    /// Recognised, and nothing was said.
    Empty,
    /// Asked for and not ready when the email went.
    NotReady,
    /// The mailbox has transcription off.
    Off,
}

#[derive(Clone, Copy)]
enum AudioNote {
    NotAsked,
    Attached,
    TooLarge,
    Unavailable,
}

struct Content<'a> {
    app_name: &'a str,
    message: &'a VoicemailMessage,
    mailbox: &'a VoicemailMailbox,
    timezone: Option<&'a str>,
    transcription: Option<Transcription<'a>>,
    audio: AudioNote,
    link: Option<String>,
    logo: Option<String>,
}

impl Content<'_> {
    fn caller(&self) -> String {
        let number = number(&self.message.caller);
        match self.message.caller_name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() && name != number => format!("{name} ({number})"),
            _ => number,
        }
    }

    fn facts(&self) -> [(&'static str, String); 4] {
        [
            ("From", self.caller()),
            ("When", when(self.message.created_at, self.timezone)),
            ("Length", length(self.message.duration)),
            ("Mailbox", self.mailbox.extension.clone()),
        ]
    }

    fn transcription_text(&self) -> Option<String> {
        Some(match self.transcription.as_ref()? {
            Transcription::Text(t) => t.trim().to_string(),
            Transcription::Empty => "(Nothing was said.)".into(),
            Transcription::NotReady => {
                "(The transcription was not ready when this email was sent.)".into()
            }
            Transcription::Off => "(Transcription is off for this mailbox.)".into(),
        })
    }

    fn audio_text(&self) -> Option<&'static str> {
        match self.audio {
            AudioNote::NotAsked => None,
            AudioNote::Attached => Some("The recording is attached."),
            AudioNote::TooLarge => Some("The recording is too large to attach."),
            AudioNote::Unavailable => Some("The recording could not be attached."),
        }
    }

    fn text(&self) -> String {
        let mut out = String::from("You have a new voicemail.\n\n");
        for (label, value) in self.facts() {
            out.push_str(&format!("{label}: {value}\n"));
        }
        if let Some(t) = self.transcription_text() {
            out.push_str(&format!("\nTranscription:\n{t}\n"));
        }
        if let Some(a) = self.audio_text() {
            out.push_str(&format!("\n{a}\n"));
        }
        if let Some(link) = &self.link {
            out.push_str(&format!("\nListen or manage your voicemail: {link}\n"));
        }
        out.push_str(&format!("\n— {}\n", self.app_name));
        out
    }

    fn html(&self) -> String {
        let mut out = String::from(
            "<!doctype html><html><body style=\"font-family:-apple-system,Segoe UI,Helvetica,Arial,sans-serif;color:#1f2328;line-height:1.5\">",
        );
        if let Some(logo) = &self.logo {
            out.push_str(&format!(
                "<p><img src=\"{}\" alt=\"{}\" style=\"max-height:40px\"></p>",
                escape(logo),
                escape(self.app_name)
            ));
        }
        out.push_str("<p style=\"font-size:16px\"><strong>You have a new voicemail.</strong></p><table style=\"border-collapse:collapse\">");
        for (label, value) in self.facts() {
            out.push_str(&format!(
                "<tr><td style=\"padding:2px 16px 2px 0;color:#59636e\">{label}</td><td style=\"padding:2px 0\">{}</td></tr>",
                escape(&value)
            ));
        }
        out.push_str("</table>");
        if let Some(t) = self.transcription_text() {
            out.push_str(&format!(
                "<p style=\"margin-top:16px;color:#59636e\">Transcription</p><blockquote style=\"margin:0;padding:8px 12px;border-left:3px solid #d1d9e0\">{}</blockquote>",
                escape(&t).replace('\n', "<br>")
            ));
        }
        if let Some(a) = self.audio_text() {
            out.push_str(&format!("<p>{a}</p>"));
        }
        if let Some(link) = &self.link {
            out.push_str(&format!(
                "<p><a href=\"{}\">Listen or manage your voicemail</a></p>",
                escape(link)
            ));
        }
        out.push_str(&format!(
            "<p style=\"color:#59636e;font-size:12px\">{}</p></body></html>",
            escape(self.app_name)
        ));
        out
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

/// Send what is due, for as long as the server runs, and forget the
/// platform's own deliveries after 90 days (a tenant's go with its CDR
/// retention).
pub fn spawn_mailer(
    mailer: Arc<VoicemailMailer>,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_sweep: Option<std::time::Instant> = None;
        loop {
            ticker.tick().await;
            while mailer.run_due(20).await == 20 {}
            if last_sweep.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
                last_sweep = Some(std::time::Instant::now());
                let before = SystemTime::now() - Duration::from_secs(90 * 86_400);
                match mailer
                    .stores
                    .deliveries
                    .delete_email_deliveries_before(None, before)
                    .await
                {
                    Ok(0) => {}
                    Ok(n) => info!(deleted = n, "Old platform email deliveries forgotten"),
                    Err(e) => warn!(error = %e, "Old platform email deliveries not forgotten"),
                }
            }
        }
    })
}

/// Feed every event on the bus to the mailer, where no stream consumer
/// hands them over.
pub fn spawn_event_consumer(
    event_bus: Arc<dyn fcp_events::EventSubscriber>,
    mailer: Arc<VoicemailMailer>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut stream = match event_bus.subscribe(fcp_events::EventFilter::new()).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(error = %e, "Voicemail mailer could not subscribe to the event bus");
                return;
            }
        };
        while let Some(event) = stream.next().await {
            if let Err(e) = mailer.on_event(&event).await {
                warn!(error = %e, "Voicemail email not queued");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(caller: &str, name: Option<&str>) -> VoicemailMessage {
        let mut m = VoicemailMessage::new("mb".into(), caller.into(), 75, "/tmp/x.wav".into());
        m.caller_name = name.map(Into::into);
        m
    }

    #[test]
    fn the_subject_names_the_caller() {
        assert_eq!(
            subject(&message(
                "sip:+15185550100@pbx.example.com",
                Some("Alice Smith")
            )),
            "New voicemail from Alice Smith +15185550100"
        );
        assert_eq!(
            subject(&message("+15185550100", None)),
            "New voicemail from +15185550100"
        );
        assert_eq!(
            subject(&message("sip:2001@pbx", Some("2001"))),
            "New voicemail from 2001"
        );
        assert_eq!(
            subject(&message("", None)),
            "New voicemail from an unknown caller"
        );
    }

    #[test]
    fn times_and_lengths_read_plainly() {
        assert_eq!(length(75), "1 min 15 s");
        assert_eq!(length(9), "9 s");
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_590_400); // 2025-12-01 12:00 UTC
        assert_eq!(when(at, None), "Mon 1 Dec 2025, 12:00 UTC");
        assert_eq!(
            when(at, Some("America/New_York")),
            "Mon 1 Dec 2025, 07:00 EST"
        );
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(
            escape("<b>\"x\" & 'y'</b>"),
            "&lt;b&gt;&quot;x&quot; &amp; &#39;y&#39;&lt;/b&gt;"
        );
    }
}
