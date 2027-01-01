//! The platform's and tenants' phone models (`docs/PHONE_MODELS.md`).

use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::phone_model::{PhoneModel, PhoneModelStore};
use fcp_core::TenantId;
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const MODEL: &str = "id, tenant_id, vendor, name, aliases, line_keys, blf, video, sidecar, \
                     template_id, overrides, hidden, discontinued, created_at, updated_at";

fn row_to_model(row: &sqlx::postgres::PgRow) -> anyhow::Result<PhoneModel> {
    let tenant_id: Option<String> = row.try_get("tenant_id")?;
    let vendor: String = row.try_get("vendor")?;
    Ok(PhoneModel {
        id: row.try_get("id")?,
        tenant_id: tenant_id.as_deref().map(TenantId::from_str).transpose()?,
        vendor: vendor
            .parse()
            .map_err(|e: String| anyhow::anyhow!("a phone model's vendor: {e}"))?,
        name: row.try_get("name")?,
        aliases: row.try_get("aliases")?,
        line_keys: row.try_get::<i16, _>("line_keys")?.clamp(1, 255) as u8,
        blf: row.try_get("blf")?,
        video: row.try_get("video")?,
        sidecar: row.try_get("sidecar")?,
        template_id: row.try_get("template_id")?,
        overrides: row.try_get("overrides")?,
        hidden: row.try_get("hidden")?,
        discontinued: row.try_get("discontinued")?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

#[async_trait]
impl PhoneModelStore for PostgresStorage {
    async fn list_platform_phone_models(&self) -> anyhow::Result<Vec<PhoneModel>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MODEL} FROM phone_models WHERE tenant_id IS NULL ORDER BY vendor, name, id"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(row_to_model).collect()
    }

    async fn list_tenant_phone_models(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<PhoneModel>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MODEL} FROM phone_models WHERE tenant_id = $1 ORDER BY vendor, name, id"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(row_to_model).collect()
    }

    async fn list_all_tenant_phone_models(&self) -> anyhow::Result<Vec<PhoneModel>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MODEL} FROM phone_models
             WHERE tenant_id IS NOT NULL AND overrides IS NULL
             ORDER BY vendor, name, id"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(row_to_model).collect()
    }

    async fn get_phone_model(&self, id: &str) -> anyhow::Result<Option<PhoneModel>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MODEL} FROM phone_models WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.reads())
        .await?;
        row.as_ref().map(row_to_model).transpose()
    }

    async fn put_phone_model(&self, m: &PhoneModel) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO phone_models (id, tenant_id, vendor, name, aliases, line_keys, blf,
                 video, sidecar, template_id, overrides, hidden, discontinued, created_at,
                 updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
             ON CONFLICT (id) DO UPDATE SET
                vendor = EXCLUDED.vendor, name = EXCLUDED.name, aliases = EXCLUDED.aliases,
                line_keys = EXCLUDED.line_keys, blf = EXCLUDED.blf, video = EXCLUDED.video,
                sidecar = EXCLUDED.sidecar, template_id = EXCLUDED.template_id,
                hidden = EXCLUDED.hidden, discontinued = EXCLUDED.discontinued,
                updated_at = EXCLUDED.updated_at
             WHERE phone_models.tenant_id IS NOT DISTINCT FROM EXCLUDED.tenant_id
               AND phone_models.overrides IS NOT DISTINCT FROM EXCLUDED.overrides",
        )
        .bind(&m.id)
        .bind(m.tenant_id.map(|t| t.to_string()))
        .bind(m.vendor.to_string())
        .bind(&m.name)
        .bind(&m.aliases)
        .bind(m.line_keys as i16)
        .bind(m.blf)
        .bind(m.video)
        .bind(m.sidecar)
        .bind(&m.template_id)
        .bind(&m.overrides)
        .bind(m.hidden)
        .bind(m.discontinued)
        .bind(system_time_to_datetime(m.created_at))
        .bind(system_time_to_datetime(m.updated_at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_phone_model(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM phone_models WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn count_devices_with_phone_model(&self, id: &str) -> anyhow::Result<u64> {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM devices WHERE phone_model_id = $1")
            .bind(id)
            .fetch_one(self.reads())
            .await?;
        Ok(n.max(0) as u64)
    }
}

impl PostgresStorage {
    /// Gives a device with a model but no catalog entry the entry its
    /// model names for its vendor, as the Devices form does
    /// (`docs/PHONE_MODELS.md` §3.5): what a phone reported at its
    /// registration or fetch. Its capabilities stay its own. Whether one
    /// was given.
    pub(crate) async fn match_device_phone_model(&self, id: &str) -> anyhow::Result<bool> {
        let Some(row) = sqlx::query(
            "SELECT tenant_id, vendor, model FROM devices
             WHERE id = $1 AND phone_model_id IS NULL AND model IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(self.writes())
        .await?
        else {
            return Ok(false);
        };
        let tenant = TenantId::from_str(&row.try_get::<String, _>("tenant_id")?)?;
        let vendor = row
            .try_get::<Option<String>, _>("vendor")?
            .and_then(|v| v.parse().ok());
        let model: String = row.try_get("model")?;
        let catalog = self.catalog_for_tenant(&tenant).await?;
        let Some(entry) = fcp_core::phone_model::find_in_catalog(&catalog, vendor, &model) else {
            return Ok(false);
        };
        let done = sqlx::query(
            "UPDATE devices SET phone_model_id = $2, vendor = COALESCE(vendor, $3),
                                updated_at = now()
             WHERE id = $1 AND phone_model_id IS NULL",
        )
        .bind(id)
        .bind(&entry.model.id)
        .bind(entry.model.vendor.to_string())
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected() > 0)
    }
}
