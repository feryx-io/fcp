//! The admin's record of every service it has seen (`docs/SERVICES.md`,
//! phase S2).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::service_registry::{ServiceInstance, ServiceInstanceStore};
use sqlx::Row;
use std::time::SystemTime;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const COLUMNS: &str =
    "site_id, id, kind, host, version, first_seen, last_seen, up, down_since, stopped, last";

fn row_to_instance(row: &sqlx::postgres::PgRow) -> anyhow::Result<ServiceInstance> {
    let site: String = row.try_get("site_id")?;
    Ok(ServiceInstance {
        id: row.try_get("id")?,
        site_id: (!site.is_empty()).then_some(site),
        kind: row.try_get("kind")?,
        host: row.try_get("host")?,
        version: row.try_get("version")?,
        first_seen: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("first_seen")?),
        last_seen: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("last_seen")?),
        up: row.try_get("up")?,
        down_since: row
            .try_get::<Option<DateTime<Utc>>, _>("down_since")?
            .map(datetime_to_system_time),
        stopped: row.try_get("stopped")?,
        last: row.try_get("last")?,
    })
}

#[async_trait]
impl ServiceInstanceStore for PostgresStorage {
    async fn list_service_instances(&self) -> anyhow::Result<Vec<ServiceInstance>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM service_instances ORDER BY site_id, id"
        )))
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(row_to_instance).collect()
    }

    async fn put_service_instance(&self, i: &ServiceInstance) -> anyhow::Result<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO service_instances ({COLUMNS})
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (site_id, id) DO UPDATE SET
                kind = EXCLUDED.kind, host = EXCLUDED.host, version = EXCLUDED.version,
                first_seen = EXCLUDED.first_seen, last_seen = EXCLUDED.last_seen,
                up = EXCLUDED.up, down_since = EXCLUDED.down_since,
                stopped = EXCLUDED.stopped, last = EXCLUDED.last"
        )))
        .bind(i.site_id.clone().unwrap_or_default())
        .bind(&i.id)
        .bind(&i.kind)
        .bind(&i.host)
        .bind(&i.version)
        .bind(system_time_to_datetime(i.first_seen))
        .bind(system_time_to_datetime(i.last_seen))
        .bind(i.up)
        .bind(i.down_since.map(system_time_to_datetime))
        .bind(i.stopped)
        .bind(&i.last)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_service_instance(
        &self,
        site_id: Option<&str>,
        id: &str,
    ) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM service_instances WHERE site_id = $1 AND id = $2")
            .bind(site_id.unwrap_or_default())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn forget_service_instances_down_before(
        &self,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        let done = sqlx::query("DELETE FROM service_instances WHERE NOT up AND down_since < $1")
            .bind(system_time_to_datetime(before))
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected())
    }

    async fn storage_levels(&self) -> anyhow::Result<fcp_core::service_health::StorageLevels> {
        let row: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT levels FROM storage_levels WHERE id = 1")
                .fetch_optional(self.reads())
                .await?;
        Ok(match row {
            Some(v) => serde_json::from_value(v)?,
            None => Default::default(),
        })
    }

    async fn put_storage_levels(
        &self,
        levels: &fcp_core::service_health::StorageLevels,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO storage_levels (id, levels, updated_at) VALUES (1, $1, now())
             ON CONFLICT (id) DO UPDATE SET levels = EXCLUDED.levels, updated_at = now()",
        )
        .bind(serde_json::to_value(levels)?)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn storage_noticed(
        &self,
        disk: &str,
    ) -> anyhow::Result<Option<fcp_core::service_health::DiskLevel>> {
        let level: Option<String> =
            sqlx::query_scalar("SELECT level FROM storage_notices WHERE disk = $1")
                .bind(disk)
                .fetch_optional(self.reads())
                .await?;
        Ok(level.and_then(|l| serde_json::from_value(serde_json::Value::String(l)).ok()))
    }

    async fn note_storage(
        &self,
        disk: &str,
        level: fcp_core::service_health::DiskLevel,
    ) -> anyhow::Result<()> {
        let level = serde_json::to_value(level)?;
        sqlx::query(
            "INSERT INTO storage_notices (disk, level, noticed_at) VALUES ($1, $2, now())
             ON CONFLICT (disk) DO UPDATE SET level = EXCLUDED.level, noticed_at = now()",
        )
        .bind(disk)
        .bind(level.as_str().unwrap_or("ok"))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn registrations_now(&self) -> anyhow::Result<Option<u64>> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM registrations WHERE expires_at > NOW()")
                .fetch_one(self.writes())
                .await?;
        Ok(Some(n.max(0) as u64))
    }

    async fn trunk_outcomes(
        &self,
        since: SystemTime,
        min_calls: u64,
    ) -> anyhow::Result<Vec<fcp_core::service_health::TrunkOutcome>> {
        let rows: Vec<(String, Option<String>, Option<String>, i64, i64)> = sqlx::query_as(
            "SELECT c.trunk_id, MAX(t.name), MAX(t.tenant_id), COUNT(*),
                    COUNT(*) FILTER (WHERE c.disposition = 'failed')
               FROM cdrs c LEFT JOIN trunks t ON t.id = c.trunk_id
              WHERE c.start_time >= $1 AND c.trunk_id IS NOT NULL
              GROUP BY c.trunk_id
             HAVING COUNT(*) >= $2",
        )
        .bind(system_time_to_datetime(since))
        .bind(min_calls as i64)
        .fetch_all(self.reads())
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(id, name, tenant, calls, failed)| fcp_core::service_health::TrunkOutcome {
                    trunk_name: name.unwrap_or_else(|| id.clone()),
                    trunk_id: id,
                    tenant_id: tenant,
                    calls: calls.max(0) as u64,
                    failed: failed.max(0) as u64,
                },
            )
            .collect())
    }

    async fn threshold_notices(
        &self,
    ) -> anyhow::Result<
        std::collections::BTreeMap<String, fcp_core::service_registry::ThresholdNotice>,
    > {
        let rows: Vec<(String, String, serde_json::Value)> =
            sqlx::query_as("SELECT key, level, detail FROM threshold_notices")
                .fetch_all(self.writes())
                .await?;
        Ok(rows
            .into_iter()
            .map(|(key, level, detail)| {
                (
                    key,
                    fcp_core::service_registry::ThresholdNotice { level, detail },
                )
            })
            .collect())
    }

    async fn note_threshold(
        &self,
        key: &str,
        notice: Option<&fcp_core::service_registry::ThresholdNotice>,
    ) -> anyhow::Result<()> {
        match notice {
            Some(n) => {
                sqlx::query(
                    "INSERT INTO threshold_notices (key, level, detail, noticed_at)
                     VALUES ($1, $2, $3, now())
                     ON CONFLICT (key) DO UPDATE SET level = EXCLUDED.level,
                         detail = EXCLUDED.detail, noticed_at = now()",
                )
                .bind(key)
                .bind(&n.level)
                .bind(&n.detail)
                .execute(self.writes())
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM threshold_notices WHERE key = $1")
                    .bind(key)
                    .execute(self.writes())
                    .await?;
            }
        }
        Ok(())
    }

    async fn database_size(
        &self,
        largest: usize,
    ) -> anyhow::Result<Option<fcp_core::service_health::DatabaseSize>> {
        let size: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
            .fetch_one(self.writes())
            .await?;
        // Ordinary and partitioned tables, a partition's size summed under
        // its root (CDRs by month).
        let rows = sqlx::query(
            "WITH RECURSIVE tree AS (
                 SELECT c.oid AS root, c.oid AS rel
                   FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                  WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p')
                    AND NOT c.relispartition
                 UNION ALL
                 SELECT tree.root, i.inhrelid FROM tree JOIN pg_inherits i ON i.inhparent = tree.rel
             )
             SELECT r.relname AS name,
                    SUM(pg_total_relation_size(tree.rel))::bigint AS bytes,
                    SUM(GREATEST(c.reltuples, 0))::bigint AS rows
               FROM tree
               JOIN pg_class r ON r.oid = tree.root
               JOIN pg_class c ON c.oid = tree.rel
              GROUP BY r.relname
              ORDER BY bytes DESC
              LIMIT $1",
        )
        .bind(largest as i64)
        .fetch_all(self.writes())
        .await?;
        let tables = rows
            .into_iter()
            .map(|row| {
                Ok(fcp_core::service_health::TableSize {
                    name: row.try_get("name")?,
                    bytes: row.try_get::<i64, _>("bytes")?.max(0) as u64,
                    rows: row.try_get::<i64, _>("rows")?.max(0) as u64,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Some(fcp_core::service_health::DatabaseSize {
            at: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            size_bytes: size.max(0) as u64,
            tables,
        }))
    }

    async fn record_database_size(
        &self,
        sample: &fcp_core::service_health::DatabaseSize,
        forget_before: u64,
    ) -> anyhow::Result<()> {
        let at = |s: u64| DateTime::<Utc>::from_timestamp(s as i64, 0).unwrap_or_else(Utc::now);
        sqlx::query(
            "INSERT INTO storage_samples (at, size_bytes, tables) VALUES ($1, $2, $3)
             ON CONFLICT (at) DO NOTHING",
        )
        .bind(at(sample.at))
        .bind(sample.size_bytes as i64)
        .bind(serde_json::to_value(&sample.tables)?)
        .execute(self.writes())
        .await?;
        sqlx::query("DELETE FROM storage_samples WHERE at < $1")
            .bind(at(forget_before))
            .execute(self.writes())
            .await?;
        Ok(())
    }

    async fn database_sizes_since(&self, since: u64) -> anyhow::Result<Vec<(u64, u64)>> {
        let since = DateTime::<Utc>::from_timestamp(since as i64, 0).unwrap_or_else(Utc::now);
        let rows: Vec<(DateTime<Utc>, i64)> =
            sqlx::query_as("SELECT at, size_bytes FROM storage_samples WHERE at >= $1 ORDER BY at")
                .bind(since)
                .fetch_all(self.reads())
                .await?;
        Ok(rows
            .into_iter()
            .map(|(at, size)| (at.timestamp().max(0) as u64, size.max(0) as u64))
            .collect())
    }
}
