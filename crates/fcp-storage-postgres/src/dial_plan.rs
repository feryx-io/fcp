//! Dial plans (`docs/LOCATION_DIAL_PLANS.md` L1, migration 169).

use async_trait::async_trait;
use fcp_core::dial_plan::{DialPlanStore, LocationDialPlan, TenantDialPlan};
use fcp_core::{LocationId, TenantId};

use crate::PostgresStorage;

#[async_trait]
impl DialPlanStore for PostgresStorage {
    async fn get_tenant_dial_plan(&self, tenant: &TenantId) -> anyhow::Result<TenantDialPlan> {
        let plan: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT plan FROM tenant_dial_plans WHERE tenant_id = $1")
                .bind(tenant.to_string())
                .fetch_optional(self.reads())
                .await?;
        Ok(match plan {
            Some(v) => serde_json::from_value(v)?,
            None => TenantDialPlan::default(),
        })
    }

    async fn put_tenant_dial_plan(
        &self,
        tenant: &TenantId,
        plan: &TenantDialPlan,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO tenant_dial_plans (tenant_id, plan, updated_at) VALUES ($1, $2, now())
             ON CONFLICT (tenant_id) DO UPDATE SET plan = EXCLUDED.plan, updated_at = now()",
        )
        .bind(tenant.to_string())
        .bind(serde_json::to_value(plan)?)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn list_location_dial_plans(
        &self,
        tenant: &TenantId,
    ) -> anyhow::Result<Vec<(LocationId, LocationDialPlan)>> {
        let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT location_id, plan FROM location_dial_plans WHERE tenant_id = $1",
        )
        .bind(tenant.to_string())
        .fetch_all(self.reads())
        .await?;
        rows.into_iter()
            .map(|(id, plan)| Ok((id.parse()?, serde_json::from_value(plan)?)))
            .collect()
    }

    async fn get_location_dial_plan(
        &self,
        tenant: &TenantId,
        location: &LocationId,
    ) -> anyhow::Result<LocationDialPlan> {
        let plan: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT plan FROM location_dial_plans WHERE location_id = $1 AND tenant_id = $2",
        )
        .bind(location.to_string())
        .bind(tenant.to_string())
        .fetch_optional(self.reads())
        .await?;
        Ok(match plan {
            Some(v) => serde_json::from_value(v)?,
            None => LocationDialPlan::default(),
        })
    }

    async fn put_location_dial_plan(
        &self,
        tenant: &TenantId,
        location: &LocationId,
        plan: &LocationDialPlan,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO location_dial_plans (location_id, tenant_id, plan, updated_at)
             VALUES ($1, $2, $3, now())
             ON CONFLICT (location_id) DO UPDATE SET plan = EXCLUDED.plan, updated_at = now()",
        )
        .bind(location.to_string())
        .bind(tenant.to_string())
        .bind(serde_json::to_value(plan)?)
        .execute(self.writes())
        .await?;
        Ok(())
    }
}
