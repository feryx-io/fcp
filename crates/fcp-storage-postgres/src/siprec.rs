//! The platform's SIPREC recording servers and selective recording rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d3).

use chrono::{DateTime, Utc};
use fcp_core::siprec::{RecordingServer, SiprecEntry, StoredSiprec};
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const COLUMNS: &str = "id, tenant_id, entry, secret, created_at, updated_at";

impl PostgresStorage {
    async fn row_to_entry(&self, row: &sqlx::postgres::PgRow) -> anyhow::Result<StoredSiprec> {
        let entry: serde_json::Value = row.try_get("entry")?;
        let mut entry = serde_json::from_value::<SiprecEntry>(entry)?;
        let password = self.open_opt(row.try_get("secret")?).await?;
        if let SiprecEntry::Server(RecordingServer {
            auth: Some(auth), ..
        }) = &mut entry
        {
            auth.password = password;
        }
        Ok(StoredSiprec {
            id: row.try_get("id")?,
            tenant_id: row
                .try_get::<Option<String>, _>("tenant_id")?
                .map(|t| t.parse())
                .transpose()
                .map_err(|e| anyhow::anyhow!("a siprec row's tenant: {e}"))?,
            entry,
            created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
            updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
        })
    }

    async fn rows_to_entries(
        &self,
        rows: &[sqlx::postgres::PgRow],
    ) -> anyhow::Result<Vec<StoredSiprec>> {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.row_to_entry(row).await?);
        }
        Ok(out)
    }

    /// The platform's servers and rules.
    pub(crate) async fn siprec_list(&self) -> anyhow::Result<Vec<StoredSiprec>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM siprec WHERE tenant_id IS NULL ORDER BY kind DESC, priority, name"
        )))
        .fetch_all(self.reads())
        .await?;
        self.rows_to_entries(&rows).await
    }

    /// `tenant`'s own servers, or every tenant's.
    pub(crate) async fn siprec_list_tenant(
        &self,
        tenant: Option<&fcp_core::TenantId>,
    ) -> anyhow::Result<Vec<StoredSiprec>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM siprec
             WHERE tenant_id IS NOT NULL AND ($1::text IS NULL OR tenant_id = $1)
             ORDER BY tenant_id, priority, name"
        )))
        .bind(tenant.map(|t| t.to_string()))
        .fetch_all(self.reads())
        .await?;
        self.rows_to_entries(&rows).await
    }

    pub(crate) async fn siprec_get(&self, id: &str) -> anyhow::Result<Option<StoredSiprec>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM siprec WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.writes())
        .await?;
        match row {
            Some(row) => Ok(Some(self.row_to_entry(&row).await?)),
            None => Ok(None),
        }
    }

    pub(crate) async fn siprec_put(&self, stored: &StoredSiprec) -> anyhow::Result<()> {
        // The password goes in `secret`, sealed; `entry` never holds it.
        let mut entry = stored.entry.clone();
        let password = match &mut entry {
            SiprecEntry::Server(RecordingServer {
                auth: Some(auth), ..
            }) => auth.password.take(),
            _ => None,
        };
        sqlx::query(
            "INSERT INTO siprec (id, tenant_id, kind, name, enabled, priority, entry, secret,
                                 created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (id) DO UPDATE SET tenant_id = EXCLUDED.tenant_id, kind = EXCLUDED.kind,
                 name = EXCLUDED.name, enabled = EXCLUDED.enabled, priority = EXCLUDED.priority,
                 entry = EXCLUDED.entry, secret = EXCLUDED.secret, updated_at = EXCLUDED.updated_at",
        )
        .bind(&stored.id)
        .bind(stored.tenant_id.as_ref().map(|t| t.to_string()))
        .bind(entry.kind())
        .bind(entry.name())
        .bind(entry.enabled())
        .bind(entry.priority().min(i32::MAX as u32) as i32)
        .bind(serde_json::to_value(&entry)?)
        .bind(self.seal_opt(password.as_deref())?)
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
