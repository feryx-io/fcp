//! The platform's SIPREC recording servers and selective recording rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d3).

use chrono::{DateTime, Utc};
use fcp_core::siprec::{SiprecEntry, StoredSiprec};
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const COLUMNS: &str = "id, entry, created_at, updated_at";

fn row_to_entry(row: &sqlx::postgres::PgRow) -> anyhow::Result<StoredSiprec> {
    let entry: serde_json::Value = row.try_get("entry")?;
    Ok(StoredSiprec {
        id: row.try_get("id")?,
        entry: serde_json::from_value::<SiprecEntry>(entry)?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

impl PostgresStorage {
    pub(crate) async fn siprec_list(&self) -> anyhow::Result<Vec<StoredSiprec>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM siprec ORDER BY kind DESC, priority, name"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(row_to_entry).collect()
    }

    pub(crate) async fn siprec_get(&self, id: &str) -> anyhow::Result<Option<StoredSiprec>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM siprec WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.writes())
        .await?;
        row.as_ref().map(row_to_entry).transpose()
    }

    pub(crate) async fn siprec_put(&self, stored: &StoredSiprec) -> anyhow::Result<()> {
        let entry = &stored.entry;
        sqlx::query(
            "INSERT INTO siprec (id, kind, name, enabled, priority, entry, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (id) DO UPDATE SET kind = EXCLUDED.kind, name = EXCLUDED.name,
                 enabled = EXCLUDED.enabled, priority = EXCLUDED.priority,
                 entry = EXCLUDED.entry, updated_at = EXCLUDED.updated_at",
        )
        .bind(&stored.id)
        .bind(entry.kind())
        .bind(entry.name())
        .bind(entry.enabled())
        .bind(entry.priority().min(i32::MAX as u32) as i32)
        .bind(serde_json::to_value(entry)?)
        .bind(system_time_to_datetime(stored.created_at))
        .bind(system_time_to_datetime(stored.updated_at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    pub(crate) async fn siprec_delete(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM siprec WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
