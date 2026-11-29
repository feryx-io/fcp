//! Each tenant's storage by kind (`docs/STORAGE_MONITORING.md` T3).

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use fcp_core::storage_usage::{KindUsage, StorageUsageStore, Unsized};
use sqlx::Row;

use crate::PostgresStorage;

/// Every tenant's files by kind: bytes known, how many, how many unsized.
const MEASURE: &str = "
SELECT tenant_id, kind, COALESCE(SUM(bytes), 0)::bigint AS bytes, COUNT(*)::bigint AS files,
       COUNT(*) FILTER (WHERE bytes IS NULL)::bigint AS unknown_files
  FROM (
        SELECT tenant_id, 'recordings' AS kind, size_bytes AS bytes FROM call_recordings
        UNION ALL
        SELECT tenant_id, 'voicemail', size_bytes FROM voicemail_messages
         WHERE tenant_id IS NOT NULL AND deleted_at IS NULL
        UNION ALL
        SELECT mb.tenant_id, 'voicemail', g.size_bytes
          FROM voicemail_greetings g JOIN voicemail_mailboxes mb ON mb.id = g.mailbox_id
        UNION ALL
        SELECT tenant_id, 'conference_recordings', size_bytes FROM conference_recordings
        UNION ALL
        SELECT tenant_id, 'prompts', file_size FROM prompts
         WHERE tenant_id IS NOT NULL AND audio_path IS NOT NULL
        UNION ALL
        SELECT tenant_id, 'captures', size FROM device_captures
        UNION ALL
        SELECT tenant_id, 'exports', (bundle->>'size_bytes')::bigint FROM subject_requests
         WHERE bundle IS NOT NULL AND COALESCE((bundle->>'removed')::boolean, false) = false
       ) files
 GROUP BY tenant_id, kind";

fn day(secs: u64) -> NaiveDate {
    DateTime::<Utc>::from_timestamp(secs as i64, 0)
        .unwrap_or_else(Utc::now)
        .date_naive()
}

fn usage(row: sqlx::postgres::PgRow) -> anyhow::Result<KindUsage> {
    Ok(KindUsage {
        tenant_id: row.try_get("tenant_id")?,
        kind: row.try_get("kind")?,
        bytes: row.try_get::<i64, _>("bytes")?.max(0) as u64,
        files: row.try_get::<i64, _>("files")?.max(0) as u64,
        unknown_files: row.try_get::<i64, _>("unknown_files")?.max(0) as u64,
    })
}

#[async_trait]
impl StorageUsageStore for PostgresStorage {
    async fn measure_tenant_storage(&self) -> anyhow::Result<Vec<KindUsage>> {
        sqlx::query(MEASURE)
            .fetch_all(self.reads())
            .await?
            .into_iter()
            .map(usage)
            .collect()
    }

    async fn put_tenant_storage(
        &self,
        rows: &[KindUsage],
        forget_before: u64,
    ) -> anyhow::Result<()> {
        let today = Utc::now().date_naive();
        let mut tx = self.writes().begin().await?;
        for r in rows {
            sqlx::query(
                "INSERT INTO tenant_storage (tenant_id, kind, day, bytes, files, unknown_files, at)
                 VALUES ($1, $2, $3, $4, $5, $6, now())
                 ON CONFLICT (tenant_id, kind, day) DO UPDATE SET
                     bytes = EXCLUDED.bytes, files = EXCLUDED.files,
                     unknown_files = EXCLUDED.unknown_files, at = now()",
            )
            .bind(&r.tenant_id)
            .bind(&r.kind)
            .bind(today)
            .bind(r.bytes as i64)
            .bind(r.files as i64)
            .bind(r.unknown_files as i64)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("DELETE FROM tenant_storage WHERE day < $1")
            .bind(day(forget_before))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn tenant_storage(&self, tenant: Option<&str>) -> anyhow::Result<Vec<KindUsage>> {
        sqlx::query(
            "SELECT DISTINCT ON (tenant_id, kind) tenant_id, kind, bytes, files, unknown_files
               FROM tenant_storage
              WHERE ($1::text IS NULL OR tenant_id = $1)
              ORDER BY tenant_id, kind, day DESC",
        )
        .bind(tenant)
        .fetch_all(self.reads())
        .await?
        .into_iter()
        .map(usage)
        .collect()
    }

    async fn tenant_storage_history(
        &self,
        tenant: &str,
        since: u64,
    ) -> anyhow::Result<Vec<(u64, u64)>> {
        let rows: Vec<(NaiveDate, i64)> = sqlx::query_as(
            "SELECT day, SUM(bytes)::bigint FROM tenant_storage
              WHERE tenant_id = $1 AND day >= $2 GROUP BY day ORDER BY day",
        )
        .bind(tenant)
        .bind(day(since))
        .fetch_all(self.reads())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(d, b)| {
                let secs = d
                    .and_hms_opt(0, 0, 0)
                    .map(|t| t.and_utc().timestamp())
                    .unwrap_or(0);
                (secs.max(0) as u64, b.max(0) as u64)
            })
            .collect())
    }

    async fn unsized_files(
        &self,
        node: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<Unsized>> {
        let mut out = Vec::new();
        let recordings: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, path FROM call_recordings
              WHERE size_bytes IS NULL AND ended_at IS NOT NULL
                AND ($1::text IS NULL OR node_id = $1)
              LIMIT $2",
        )
        .bind(node)
        .bind(limit as i64)
        .fetch_all(self.reads())
        .await?;
        out.extend(recordings.into_iter().map(|(id, path)| Unsized {
            table: "call_recordings",
            id,
            path,
        }));
        if node.is_none() {
            let greetings: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, audio_path FROM voicemail_greetings WHERE size_bytes IS NULL LIMIT $1",
            )
            .bind(limit as i64)
            .fetch_all(self.reads())
            .await?;
            out.extend(greetings.into_iter().map(|(id, path)| Unsized {
                table: "voicemail_greetings",
                id: id.to_string(),
                path,
            }));
        }
        Ok(out)
    }

    async fn set_file_size(&self, table: &str, id: &str, bytes: u64) -> anyhow::Result<()> {
        match table {
            "call_recordings" => {
                sqlx::query("UPDATE call_recordings SET size_bytes = $2 WHERE id = $1")
                    .bind(id)
                    .bind(bytes as i64)
                    .execute(self.writes())
                    .await?;
            }
            "voicemail_greetings" => {
                sqlx::query("UPDATE voicemail_greetings SET size_bytes = $2 WHERE id = $1")
                    .bind(id.parse::<i64>()?)
                    .bind(bytes as i64)
                    .execute(self.writes())
                    .await?;
            }
            other => anyhow::bail!("no size to keep on {other}"),
        }
        Ok(())
    }

    async fn database_size(
        &self,
        largest: usize,
    ) -> anyhow::Result<Option<fcp_core::service_health::DatabaseSize>> {
        fcp_core::service_registry::ServiceInstanceStore::database_size(self, largest).await
    }
}
