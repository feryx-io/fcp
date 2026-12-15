//! The platform's push apps (`docs/CONFIGURATION_IN_DATABASE.md` C9e), each
//! secret sealed at rest.

use chrono::{DateTime, Utc};
use fcp_core::push::{PushApp, PushAppEntry};
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const COLUMNS: &str = "id, entry, secret, created_at, updated_at";

impl PostgresStorage {
    async fn row_to_push_app(&self, row: &sqlx::postgres::PgRow) -> anyhow::Result<PushApp> {
        let entry: serde_json::Value = row.try_get("entry")?;
        Ok(PushApp {
            id: row.try_get("id")?,
            entry: serde_json::from_value::<PushAppEntry>(entry)?,
            secret: self
                .open_opt(row.try_get::<Option<String>, _>("secret")?)
                .await?,
            created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
            updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
        })
    }

    pub(crate) async fn push_apps_list(&self) -> anyhow::Result<Vec<PushApp>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM push_apps ORDER BY provider, app_id"
        )))
        .fetch_all(self.reads())
        .await?;
        let mut apps = Vec::with_capacity(rows.len());
        for row in &rows {
            apps.push(self.row_to_push_app(row).await?);
        }
        Ok(apps)
    }

    pub(crate) async fn push_app_get(&self, id: &str) -> anyhow::Result<Option<PushApp>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM push_apps WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.writes())
        .await?;
        match row {
            Some(row) => Ok(Some(self.row_to_push_app(&row).await?)),
            None => Ok(None),
        }
    }

    pub(crate) async fn push_app_put(&self, app: &PushApp) -> anyhow::Result<()> {
        let secret = self.seal_opt(app.secret.as_deref())?;
        sqlx::query(
            "INSERT INTO push_apps (id, provider, app_id, entry, secret, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET provider = EXCLUDED.provider,
                 app_id = EXCLUDED.app_id, entry = EXCLUDED.entry,
                 secret = EXCLUDED.secret, updated_at = EXCLUDED.updated_at",
        )
        .bind(&app.id)
        .bind(app.entry.provider())
        .bind(app.entry.app_id())
        .bind(serde_json::to_value(&app.entry)?)
        .bind(secret)
        .bind(system_time_to_datetime(app.created_at))
        .bind(system_time_to_datetime(app.updated_at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    pub(crate) async fn push_app_delete(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM push_apps WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
