//! Tenants' hunt and pickup groups (`docs/CONFIGURATION_IN_DATABASE.md` C9c).

use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::pbx_groups::{HuntGroupRecord, PbxGroupStore, PickupGroupRecord};
use fcp_core::TenantId;
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const HUNT: &str = "id, tenant_id, extension, name, strategy, members, ring_timeout_secs, \
                    total_timeout_secs, no_answer_destination, skip_busy, enabled, created_at, \
                    updated_at";
const PICKUP: &str = "id, tenant_id, name, members, created_at, updated_at";

fn members(row: &sqlx::postgres::PgRow) -> anyhow::Result<Vec<String>> {
    Ok(serde_json::from_value(
        row.try_get::<serde_json::Value, _>("members")?,
    )?)
}

fn row_to_hunt(row: &sqlx::postgres::PgRow) -> anyhow::Result<HuntGroupRecord> {
    Ok(HuntGroupRecord {
        id: row.try_get("id")?,
        tenant_id: TenantId::from_str(&row.try_get::<String, _>("tenant_id")?)?,
        extension: row.try_get("extension")?,
        name: row.try_get("name")?,
        strategy: row.try_get("strategy")?,
        members: members(row)?,
        ring_timeout_secs: row.try_get::<i32, _>("ring_timeout_secs")?.max(0) as u32,
        total_timeout_secs: row.try_get::<i32, _>("total_timeout_secs")?.max(0) as u32,
        no_answer_destination: row.try_get("no_answer_destination")?,
        skip_busy: row.try_get("skip_busy")?,
        enabled: row.try_get("enabled")?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

fn row_to_pickup(row: &sqlx::postgres::PgRow) -> anyhow::Result<PickupGroupRecord> {
    Ok(PickupGroupRecord {
        id: row.try_get("id")?,
        tenant_id: TenantId::from_str(&row.try_get::<String, _>("tenant_id")?)?,
        name: row.try_get("name")?,
        members: members(row)?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

#[async_trait]
impl PbxGroupStore for PostgresStorage {
    async fn list_hunt_groups(&self, tenant_id: &TenantId) -> anyhow::Result<Vec<HuntGroupRecord>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {HUNT} FROM hunt_groups WHERE tenant_id = $1
             ORDER BY char_length(extension), extension, id"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(row_to_hunt).collect()
    }

    async fn get_hunt_group(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<HuntGroupRecord>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {HUNT} FROM hunt_groups WHERE tenant_id = $1 AND id = $2"
        )))
        .bind(tenant_id.to_string())
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(row_to_hunt).transpose()
    }

    async fn put_hunt_group(&self, g: &HuntGroupRecord) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO hunt_groups (id, tenant_id, extension, name, strategy, members,
                 ring_timeout_secs, total_timeout_secs, no_answer_destination, skip_busy,
                 enabled, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (id) DO UPDATE SET
                extension = EXCLUDED.extension, name = EXCLUDED.name,
                strategy = EXCLUDED.strategy, members = EXCLUDED.members,
                ring_timeout_secs = EXCLUDED.ring_timeout_secs,
                total_timeout_secs = EXCLUDED.total_timeout_secs,
                no_answer_destination = EXCLUDED.no_answer_destination,
                skip_busy = EXCLUDED.skip_busy, enabled = EXCLUDED.enabled,
                updated_at = EXCLUDED.updated_at
             WHERE hunt_groups.tenant_id = EXCLUDED.tenant_id",
        )
        .bind(&g.id)
        .bind(g.tenant_id.to_string())
        .bind(&g.extension)
        .bind(&g.name)
        .bind(&g.strategy)
        .bind(serde_json::to_value(&g.members)?)
        .bind(g.ring_timeout_secs.min(i32::MAX as u32) as i32)
        .bind(g.total_timeout_secs.min(i32::MAX as u32) as i32)
        .bind(&g.no_answer_destination)
        .bind(g.skip_busy)
        .bind(g.enabled)
        .bind(system_time_to_datetime(g.created_at))
        .bind(system_time_to_datetime(g.updated_at))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_hunt_group(&self, tenant_id: &TenantId, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM hunt_groups WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id.to_string())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_pickup_groups(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<PickupGroupRecord>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PICKUP} FROM pickup_groups WHERE tenant_id = $1 ORDER BY lower(name), id"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(row_to_pickup).collect()
    }

    async fn get_pickup_group(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<PickupGroupRecord>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PICKUP} FROM pickup_groups WHERE tenant_id = $1 AND id = $2"
        )))
        .bind(tenant_id.to_string())
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(row_to_pickup).transpose()
    }

    async fn put_pickup_group(&self, g: &PickupGroupRecord) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO pickup_groups (id, tenant_id, name, members, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name, members = EXCLUDED.members,
                updated_at = EXCLUDED.updated_at
             WHERE pickup_groups.tenant_id = EXCLUDED.tenant_id",
        )
        .bind(&g.id)
        .bind(g.tenant_id.to_string())
        .bind(&g.name)
        .bind(serde_json::to_value(&g.members)?)
        .bind(system_time_to_datetime(g.created_at))
        .bind(system_time_to_datetime(g.updated_at))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_pickup_group(&self, tenant_id: &TenantId, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM pickup_groups WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id.to_string())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
