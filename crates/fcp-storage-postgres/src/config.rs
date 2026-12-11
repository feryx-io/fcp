//! The old operational configuration (`config_settings`), read once by
//! the admin's import into the settings store
//! (`fcp_core::config_store`). Dropped in the next release.

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::config_store::{ConfigEntry, ConfigStore};
use sqlx::Row;

use crate::PostgresStorage;

fn row_to_config_entry(row: sqlx::postgres::PgRow) -> Result<ConfigEntry> {
    Ok(ConfigEntry {
        service: row.try_get("service").context("missing service column")?,
        section: row.try_get("section").context("missing section column")?,
        tenant_id: row
            .try_get("tenant_id")
            .context("missing tenant_id column")?,
        value: row.try_get("value").context("missing value column")?,
        version: row.try_get("version").context("missing version column")?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .context("missing updated_at column")?,
        updated_by: row.try_get("updated_by").ok(),
    })
}

#[async_trait]
impl ConfigStore for PostgresStorage {
    async fn config_settings_rows(&self) -> fcp_core::Result<Vec<ConfigEntry>> {
        let rows = sqlx::query(
            "SELECT service, section, tenant_id, value, version, updated_at, updated_by
             FROM config_settings ORDER BY service, section, tenant_id",
        )
        .fetch_all(self.writes())
        .await
        .map_err(|e| fcp_core::Error::Storage(fcp_core::StorageError::Database(e.to_string())))?;
        rows.into_iter()
            .map(|row| {
                row_to_config_entry(row).map_err(|e| {
                    fcp_core::Error::Storage(fcp_core::StorageError::Database(e.to_string()))
                })
            })
            .collect()
    }
}
