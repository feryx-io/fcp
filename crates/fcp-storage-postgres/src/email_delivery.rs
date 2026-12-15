//! Email deliveries (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6, migration 177).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::email_delivery::{
    AttemptOutcome, DeliveryFilter, DeliveryKind, DeliveryScope, DeliveryStatus, EmailDelivery,
    EmailDeliveryStore, NewDelivery,
};
use fcp_core::TenantId;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use crate::PostgresStorage;

const COLUMNS: &str = "id, tenant_id, kind, reference, to_address, subject, status, attempts,
     error, awaiting_transcription, created_at, next_attempt_at, sent_at";

fn delivery(row: &PgRow) -> anyhow::Result<EmailDelivery> {
    let kind: String = row.try_get("kind")?;
    let status: String = row.try_get("status")?;
    let attempts: i32 = row.try_get("attempts")?;
    let created_at: DateTime<Utc> = row.try_get("created_at")?;
    let next: Option<DateTime<Utc>> = row.try_get("next_attempt_at")?;
    let sent: Option<DateTime<Utc>> = row.try_get("sent_at")?;
    Ok(EmailDelivery {
        id: row.try_get("id")?,
        tenant_id: row
            .try_get::<Option<String>, _>("tenant_id")?
            .map(|t| TenantId::from_str(&t))
            .transpose()?,
        kind: DeliveryKind::parse(&kind)
            .ok_or_else(|| anyhow::anyhow!("unknown email kind {kind}"))?,
        reference: row.try_get("reference")?,
        to_address: row.try_get("to_address")?,
        subject: row.try_get("subject")?,
        status: DeliveryStatus::parse(&status)
            .ok_or_else(|| anyhow::anyhow!("unknown email status {status}"))?,
        attempts: u32::try_from(attempts).unwrap_or(0),
        error: row.try_get("error")?,
        awaiting_transcription: row.try_get("awaiting_transcription")?,
        created_at: created_at.into(),
        next_attempt_at: next.map(Into::into),
        sent_at: sent.map(Into::into),
    })
}

fn filtered(builder: &mut QueryBuilder<Postgres>, filter: &DeliveryFilter) {
    builder.push(" WHERE true");
    match &filter.scope {
        DeliveryScope::All => {}
        DeliveryScope::Platform => {
            builder.push(" AND tenant_id IS NULL");
        }
        DeliveryScope::Tenant(tenant) => {
            builder
                .push(" AND tenant_id = ")
                .push_bind(tenant.to_string());
        }
    }
    if let Some(status) = filter.status {
        builder.push(" AND status = ").push_bind(status.as_str());
    }
    if let Some(kind) = filter.kind {
        builder.push(" AND kind = ").push_bind(kind.as_str());
    }
}

fn at(t: SystemTime) -> DateTime<Utc> {
    t.into()
}

#[async_trait]
impl EmailDeliveryStore for PostgresStorage {
    async fn queue_email(&self, new: &NewDelivery) -> anyhow::Result<Option<i64>> {
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO email_deliveries
                 (tenant_id, kind, reference, to_address, subject, status,
                  awaiting_transcription, next_attempt_at)
             VALUES ($1, $2, $3, $4, $5, 'pending', $6, $7)
             ON CONFLICT (kind, reference) WHERE reference IS NOT NULL AND kind <> 'test'
             DO NOTHING
             RETURNING id",
        )
        .bind(new.tenant_id.map(|t| t.to_string()))
        .bind(new.kind.as_str())
        .bind(new.reference.as_deref())
        .bind(&new.to_address)
        .bind(&new.subject)
        .bind(new.awaiting_transcription)
        .bind(at(new.due_at))
        .fetch_optional(self.writes())
        .await?;
        Ok(id)
    }

    async fn record_email(
        &self,
        new: &NewDelivery,
        status: DeliveryStatus,
        error: Option<&str>,
    ) -> anyhow::Result<i64> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO email_deliveries
                 (tenant_id, kind, reference, to_address, subject, status, attempts,
                  error, sent_at)
             VALUES ($1, $2, $3, $4, $5, $6, 1, $7,
                     CASE WHEN $6 = 'sent' THEN now() END)
             RETURNING id",
        )
        .bind(new.tenant_id.map(|t| t.to_string()))
        .bind(new.kind.as_str())
        .bind(new.reference.as_deref())
        .bind(&new.to_address)
        .bind(&new.subject)
        .bind(status.as_str())
        .bind(error)
        .fetch_one(self.writes())
        .await?;
        Ok(id)
    }

    async fn email_transcribed(&self, reference: &str) -> anyhow::Result<bool> {
        let done = sqlx::query(
            "UPDATE email_deliveries
                SET awaiting_transcription = false, next_attempt_at = now(), updated_at = now()
              WHERE kind = 'voicemail' AND reference = $1
                AND status = 'pending' AND awaiting_transcription",
        )
        .bind(reference)
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn claim_due_emails(
        &self,
        limit: i64,
        lease: Duration,
    ) -> anyhow::Result<Vec<EmailDelivery>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE email_deliveries
                SET next_attempt_at = now() + make_interval(secs => $2), updated_at = now()
              WHERE id IN (
                    SELECT id FROM email_deliveries
                     WHERE status IN ('pending', 'retrying') AND next_attempt_at <= now()
                     ORDER BY next_attempt_at
                     LIMIT $1
                     FOR UPDATE SKIP LOCKED)
              RETURNING {COLUMNS}"
        )))
        .bind(limit)
        .bind(lease.as_secs_f64())
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(delivery).collect()
    }

    async fn record_email_attempt(&self, id: i64, outcome: &AttemptOutcome) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE email_deliveries
                SET status = $2, error = $3, next_attempt_at = $4,
                    attempts = attempts + 1, awaiting_transcription = false,
                    sent_at = CASE WHEN $2 = 'sent' THEN now() ELSE sent_at END,
                    updated_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .bind(outcome.status.as_str())
        .bind(outcome.error.as_deref())
        .bind(outcome.next_attempt_at.map(at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn get_email_delivery(&self, id: i64) -> anyhow::Result<Option<EmailDelivery>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM email_deliveries WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.reads())
        .await?;
        row.as_ref().map(delivery).transpose()
    }

    async fn list_email_deliveries(
        &self,
        filter: &DeliveryFilter,
        before: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<EmailDelivery>> {
        let mut builder =
            QueryBuilder::<Postgres>::new(format!("SELECT {COLUMNS} FROM email_deliveries"));
        filtered(&mut builder, filter);
        if let Some(before) = before {
            builder.push(" AND id < ").push_bind(before);
        }
        builder.push(" ORDER BY id DESC LIMIT ").push_bind(limit);
        let rows = builder.build().fetch_all(self.reads()).await?;
        rows.iter().map(delivery).collect()
    }

    async fn count_email_deliveries(&self, filter: &DeliveryFilter) -> anyhow::Result<u64> {
        let mut builder = QueryBuilder::<Postgres>::new("SELECT count(*) FROM email_deliveries");
        filtered(&mut builder, filter);
        let n: i64 = builder.build_query_scalar().fetch_one(self.reads()).await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    async fn delete_email_deliveries_before(
        &self,
        tenant: Option<&TenantId>,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        // Only what is finished: an email still being tried is kept.
        let done = sqlx::query(
            "DELETE FROM email_deliveries
              WHERE tenant_id IS NOT DISTINCT FROM $1 AND created_at < $2
                AND status IN ('sent', 'failed')",
        )
        .bind(tenant.map(|t| t.to_string()))
        .bind(at(before))
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected())
    }
}
