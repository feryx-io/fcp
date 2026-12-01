//! Email deliveries (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6): every email
//! FCP sends for a tenant or the platform, kept as a row with its status,
//! attempts and the last error. A voicemail's email is queued when the
//! message is recorded and sent by whichever events server claims it, so
//! the wait for a transcription and the retries outlive a restart and two
//! servers never send the same message.

use crate::TenantId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

/// What an email was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DeliveryKind {
    /// A message left in a mailbox.
    Voicemail,
    /// A relay's test email, sent from System › Email.
    Test,
}

impl DeliveryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Voicemail => "voicemail",
            Self::Test => "test",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "voicemail" => Some(Self::Voicemail),
            "test" => Some(Self::Test),
            _ => None,
        }
    }
}

/// Where an email is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    /// Not tried yet: due now, or waiting for a transcription.
    Pending,
    /// Tried and failed; tried again at `next_attempt_at`.
    Retrying,
    /// The relay took it.
    Sent,
    /// Every attempt failed, or there was nothing to send.
    Failed,
}

impl DeliveryStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Retrying => "retrying",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "retrying" => Some(Self::Retrying),
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The waits between attempts: three retries over ten minutes (§2.6).
pub const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(180),
    Duration::from_secs(360),
];

/// How long after `attempts` failed attempts the next one is due, or
/// `None` when they have all been made.
pub fn next_retry(attempts: u32) -> Option<Duration> {
    let index = usize::try_from(attempts).ok()?.checked_sub(1)?;
    RETRY_DELAYS.get(index).copied()
}

/// The attempts an email gets, the first included.
pub const MAX_ATTEMPTS: u32 = RETRY_DELAYS.len() as u32 + 1;

/// An email as kept.
#[derive(Debug, Clone, PartialEq)]
pub struct EmailDelivery {
    pub id: i64,
    /// `None` for the platform's own mail (a test of its relay).
    pub tenant_id: Option<TenantId>,
    pub kind: DeliveryKind,
    /// What it is about: the voicemail message's id.
    pub reference: Option<String>,
    pub to_address: String,
    pub subject: String,
    pub status: DeliveryStatus,
    pub attempts: u32,
    pub error: Option<String>,
    /// Still waiting for the message's transcription.
    pub awaiting_transcription: bool,
    pub created_at: SystemTime,
    pub next_attempt_at: Option<SystemTime>,
    pub sent_at: Option<SystemTime>,
}

/// An email to queue.
#[derive(Debug, Clone)]
pub struct NewDelivery {
    pub tenant_id: Option<TenantId>,
    pub kind: DeliveryKind,
    pub reference: Option<String>,
    pub to_address: String,
    pub subject: String,
    /// When it is first tried.
    pub due_at: SystemTime,
    pub awaiting_transcription: bool,
}

/// The outcome of one attempt.
#[derive(Debug, Clone)]
pub struct AttemptOutcome {
    pub status: DeliveryStatus,
    pub error: Option<String>,
    pub next_attempt_at: Option<SystemTime>,
}

/// Whose deliveries a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryScope {
    /// Every tenant's and the platform's.
    All,
    /// The platform's own.
    Platform,
    /// One tenant's.
    Tenant(TenantId),
}

/// What a list of deliveries is narrowed to.
#[derive(Debug, Clone, Copy)]
pub struct DeliveryFilter {
    pub scope: DeliveryScope,
    pub status: Option<DeliveryStatus>,
    pub kind: Option<DeliveryKind>,
}

/// Where deliveries are kept.
#[async_trait]
pub trait EmailDeliveryStore: Send + Sync {
    /// Queue an email; `None` when one of this kind already names the
    /// reference (an event handed over twice).
    async fn queue_email(&self, new: &NewDelivery) -> anyhow::Result<Option<i64>>;

    /// A delivery already made, kept as it ended (a test email).
    async fn record_email(
        &self,
        new: &NewDelivery,
        status: DeliveryStatus,
        error: Option<&str>,
    ) -> anyhow::Result<i64>;

    /// The message `reference` has its transcription: an email still
    /// waiting for it is due now. Whether one was.
    async fn email_transcribed(&self, reference: &str) -> anyhow::Result<bool>;

    /// Take up to `limit` emails that are due, each held for `lease` so no
    /// other server takes it meanwhile.
    async fn claim_due_emails(
        &self,
        limit: i64,
        lease: Duration,
    ) -> anyhow::Result<Vec<EmailDelivery>>;

    /// Keep how an attempt went.
    async fn record_email_attempt(&self, id: i64, outcome: &AttemptOutcome) -> anyhow::Result<()>;

    async fn get_email_delivery(&self, id: i64) -> anyhow::Result<Option<EmailDelivery>>;

    /// Deliveries newest first, before the id `before` when given.
    async fn list_email_deliveries(
        &self,
        filter: &DeliveryFilter,
        before: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<EmailDelivery>>;

    async fn count_email_deliveries(&self, filter: &DeliveryFilter) -> anyhow::Result<u64>;

    /// Forget `tenant`'s deliveries made before `before` (`None`: the
    /// platform's own); how many.
    async fn delete_email_deliveries_before(
        &self,
        tenant: Option<&TenantId>,
        before: SystemTime,
    ) -> anyhow::Result<u64>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_retries_over_ten_minutes() {
        assert_eq!(MAX_ATTEMPTS, 4);
        assert_eq!(next_retry(0), None);
        assert_eq!(next_retry(1), Some(Duration::from_secs(60)));
        assert_eq!(next_retry(3), Some(Duration::from_secs(360)));
        assert_eq!(next_retry(4), None);
        let total: Duration = RETRY_DELAYS.iter().sum();
        assert_eq!(total, Duration::from_secs(600));
    }

    #[test]
    fn names_round_trip() {
        for s in [
            DeliveryStatus::Pending,
            DeliveryStatus::Retrying,
            DeliveryStatus::Sent,
            DeliveryStatus::Failed,
        ] {
            assert_eq!(DeliveryStatus::parse(s.as_str()), Some(s));
        }
        for k in [DeliveryKind::Voicemail, DeliveryKind::Test] {
            assert_eq!(DeliveryKind::parse(k.as_str()), Some(k));
        }
    }
}
