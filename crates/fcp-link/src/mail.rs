//! Voicemail by email at the site (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7,
//! E3). The site has no events server: the link reads the site's own event
//! stream as one more consumer (`mailer`), queues each recorded message's
//! email in the site's database, and sends what is due through the relay
//! the cloud gave it (the tenant's own, else the platform's), so a site's
//! voicemail is emailed with the cloud out of reach. The cloud leaves the
//! events a site sent up alone. What the mailer says back
//! (`voicemail.message_deleted`, `email.failed`) goes on the site's stream
//! for its call managers, and up the link with the rest.

use anyhow::Result;
use fcp_notify::voicemail::{AudioSource, MailerSettings, MailerStores, VoicemailMailer};
use fcp_storage_redis::event_bus::RedisStreamConsumer;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{info, warn};

use crate::config::VoicemailEmailConfig;

/// The consumer group the mailer reads the site's stream with.
pub const CONSUMER_GROUP: &str = "mailer";

/// The mailer and what feeds it.
pub struct SiteMailer {
    mailer: Arc<VoicemailMailer>,
    consumer: RedisStreamConsumer,
    tenant: fcp_core::TenantId,
    queued: AtomicU64,
    error: Mutex<Option<String>>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct MailStatus {
    /// Events the mailer has taken since start.
    pub taken: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SiteMailer {
    pub fn new(
        config: &VoicemailEmailConfig,
        postgres: Arc<fcp_storage_postgres::PostgresStorage>,
        redis: fcp_storage_redis::RedisStorage,
        node_id: &str,
        tenant: fcp_core::TenantId,
    ) -> Self {
        let audio = match (&config.files_from, &config.files_at) {
            (Some(from), Some(to)) => AudioSource::Rebased {
                from: from.into(),
                to: to.into(),
            },
            _ => AudioSource::Local,
        };
        let stores = MailerStores {
            deliveries: postgres.clone() as Arc<dyn fcp_core::email_delivery::EmailDeliveryStore>,
            voicemail: postgres.clone() as Arc<dyn fcp_core::storage::VoicemailStore>,
            users: postgres.clone() as Arc<dyn fcp_core::storage::CredentialStore>,
            tenants: postgres.clone() as Arc<dyn fcp_core::storage::TenantStore>,
            brands: Some(postgres.clone() as Arc<dyn fcp_core::branding::BrandStore>),
        };
        let relays = fcp_notify::relay::Relays::new(
            Some(postgres as Arc<dyn fcp_core::email_relay::EmailRelayStore>),
            None,
            Duration::from_secs(30),
        );
        let settings = MailerSettings {
            public_url: config.public_url.clone().filter(|u| !u.trim().is_empty()),
            transcription_wait: Duration::from_secs(config.transcription_wait_secs),
            ..Default::default()
        };
        let events = Arc::new(fcp_storage_redis::event_bus::RedisEventBus::new(
            redis.clone(),
            node_id.to_string(),
        ));
        let mailer = VoicemailMailer::new(relays, stores, audio, settings).with_events(events);
        let consumer = RedisStreamConsumer::new(
            redis.clone(),
            redis.key("event_stream"),
            CONSUMER_GROUP.to_string(),
            node_id.to_string(),
        );
        Self {
            mailer: Arc::new(mailer),
            consumer,
            tenant,
            queued: AtomicU64::new(0),
            error: Mutex::new(None),
        }
    }

    pub fn status(&self) -> MailStatus {
        MailStatus {
            taken: self.queued.load(Ordering::Relaxed),
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// Send what is due every `interval`, and take the site's events.
    pub async fn run(self: Arc<Self>, interval: Duration) {
        fcp_notify::voicemail::spawn_mailer(Arc::clone(&self.mailer), interval);
        if let Err(e) = self.consumer.ensure_group().await {
            warn!(error = %e, "The site's event stream cannot be read; its voicemail is not emailed");
            return;
        }
        info!("Voicemail by email at the site: reading the site's events");
        loop {
            match self.step().await {
                Ok(()) => *self.error.lock().unwrap_or_else(|e| e.into_inner()) = None,
                Err(e) => {
                    let text = format!("{e:#}");
                    warn!(error = %text, "Taking the site's events for email failed; trying again");
                    *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    /// One read of the stream. An event whose email could not be queued
    /// is left unacknowledged and claimed again; queueing is by message,
    /// so an event taken twice queues one email.
    async fn step(&self) -> Result<()> {
        let mut entries = self
            .consumer
            .claim_stale(Duration::from_secs(30), 100)
            .await?;
        if entries.is_empty() {
            entries = self.consumer.read_entries(100, 2000).await?;
        }
        let mut done = Vec::with_capacity(entries.len());
        let mut failed = None;
        for entry in entries {
            let envelope = &entry.envelope;
            if !envelope.relayed && envelope.event.tenant_id() == Some(&self.tenant) {
                if let Err(e) = self.mailer.on_event(&envelope.event).await {
                    failed = Some(e);
                    continue;
                }
                self.queued.fetch_add(1, Ordering::Relaxed);
            }
            done.push(entry.id);
        }
        if !done.is_empty() {
            self.consumer.ack(&done).await?;
        }
        match failed {
            Some(e) => Err(e.context("queueing a voicemail email")),
            None => Ok(()),
        }
    }
}
