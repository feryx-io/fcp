//! Tenants' account codes (`docs/CONFIGURATION_IN_DATABASE.md` C9c2). An
//! authorization code's `code` is sealed by the field cipher when
//! encryption at rest is on, as every credential the store keeps is.

use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::account_codes::{
    AccountCodePolicy, AccountCodeStore, AuthorizationCode, ClientMatterCode,
};
use fcp_core::TenantId;
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const CMC: &str = "id, tenant_id, code, description, created_at, updated_at";
const FAC: &str = "id, tenant_id, name, code, enabled, created_at, updated_at";

fn tenant_of(row: &sqlx::postgres::PgRow) -> anyhow::Result<TenantId> {
    Ok(TenantId::from_str(&row.try_get::<String, _>("tenant_id")?)?)
}

fn row_to_cmc(row: &sqlx::postgres::PgRow) -> anyhow::Result<ClientMatterCode> {
    Ok(ClientMatterCode {
        id: row.try_get("id")?,
        tenant_id: tenant_of(row)?,
        code: row.try_get("code")?,
        description: row.try_get("description")?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

impl PostgresStorage {
    async fn row_to_fac(&self, row: &sqlx::postgres::PgRow) -> anyhow::Result<AuthorizationCode> {
        let sealed: String = row.try_get("code")?;
        Ok(AuthorizationCode {
            id: row.try_get("id")?,
            tenant_id: tenant_of(row)?,
            name: row.try_get("name")?,
            code: self.open_opt(Some(sealed)).await?.unwrap_or_default(),
            enabled: row.try_get("enabled")?,
            created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
            updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
        })
    }
}

#[async_trait]
impl AccountCodeStore for PostgresStorage {
    async fn get_account_code_policy(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Option<AccountCodePolicy>> {
        let row = sqlx::query(
            "SELECT tenant_id, cmc, fac, updated_at FROM account_code_policies
             WHERE tenant_id = $1",
        )
        .bind(tenant_id.to_string())
        .fetch_optional(self.pool())
        .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(AccountCodePolicy {
            tenant_id: tenant_of(&row)?,
            cmc: serde_json::from_value(row.try_get::<serde_json::Value, _>("cmc")?)?,
            fac: serde_json::from_value(row.try_get::<serde_json::Value, _>("fac")?)?,
            updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
        }))
    }

    async fn put_account_code_policy(&self, p: &AccountCodePolicy) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO account_code_policies (tenant_id, cmc, fac, updated_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (tenant_id) DO UPDATE SET
                cmc = EXCLUDED.cmc, fac = EXCLUDED.fac, updated_at = EXCLUDED.updated_at",
        )
        .bind(p.tenant_id.to_string())
        .bind(serde_json::to_value(&p.cmc)?)
        .bind(serde_json::to_value(&p.fac)?)
        .bind(system_time_to_datetime(p.updated_at))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_account_code_policy(&self, tenant_id: &TenantId) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM account_code_policies WHERE tenant_id = $1")
            .bind(tenant_id.to_string())
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_client_matter_codes(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<ClientMatterCode>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CMC} FROM client_matter_codes WHERE tenant_id = $1 ORDER BY code, id"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(row_to_cmc).collect()
    }

    async fn get_client_matter_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<ClientMatterCode>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CMC} FROM client_matter_codes WHERE tenant_id = $1 AND id = $2"
        )))
        .bind(tenant_id.to_string())
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(row_to_cmc).transpose()
    }

    async fn put_client_matter_code(&self, c: &ClientMatterCode) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO client_matter_codes (id, tenant_id, code, description, created_at,
                 updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET
                code = EXCLUDED.code, description = EXCLUDED.description,
                updated_at = EXCLUDED.updated_at
             WHERE client_matter_codes.tenant_id = EXCLUDED.tenant_id",
        )
        .bind(&c.id)
        .bind(c.tenant_id.to_string())
        .bind(&c.code)
        .bind(&c.description)
        .bind(system_time_to_datetime(c.created_at))
        .bind(system_time_to_datetime(c.updated_at))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_client_matter_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM client_matter_codes WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id.to_string())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_authorization_codes(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<AuthorizationCode>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {FAC} FROM authorization_codes WHERE tenant_id = $1 ORDER BY lower(name), id"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.pool())
        .await?;
        let mut codes = Vec::with_capacity(rows.len());
        for row in &rows {
            codes.push(self.row_to_fac(row).await?);
        }
        Ok(codes)
    }

    async fn get_authorization_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<AuthorizationCode>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {FAC} FROM authorization_codes WHERE tenant_id = $1 AND id = $2"
        )))
        .bind(tenant_id.to_string())
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        match row {
            Some(row) => Ok(Some(self.row_to_fac(&row).await?)),
            None => Ok(None),
        }
    }

    async fn put_authorization_code(&self, c: &AuthorizationCode) -> anyhow::Result<()> {
        let sealed = self.seal_opt(Some(&c.code))?.unwrap_or_default();
        sqlx::query(
            "INSERT INTO authorization_codes (id, tenant_id, name, code, enabled, created_at,
                 updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name, code = EXCLUDED.code, enabled = EXCLUDED.enabled,
                updated_at = EXCLUDED.updated_at
             WHERE authorization_codes.tenant_id = EXCLUDED.tenant_id",
        )
        .bind(&c.id)
        .bind(c.tenant_id.to_string())
        .bind(&c.name)
        .bind(sealed)
        .bind(c.enabled)
        .bind(system_time_to_datetime(c.created_at))
        .bind(system_time_to_datetime(c.updated_at))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn delete_authorization_code(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM authorization_codes WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id.to_string())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
