//! Cloud PSTN provider accounts and their connections
//! (`docs/CLOUD_PSTN_PROVIDERS.md` §3.1–§3.2, migrations 180–181).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::pstn::{
    NameTaken, PstnAccount, PstnAccountSettings, PstnAccountStatus, PstnAccountStore,
    PstnConnection, PstnCredentials, PstnOffer,
};
use fcp_core::{TenantId, TrunkId};
use sqlx::postgres::PgRow;
use sqlx::Row;

use crate::PostgresStorage;

const ACCOUNT_COLUMNS: &str = "id, tenant_id, provider, name, credentials, settings, status, \
     status_reason, checked_at, created_by, created_at, updated_at";

impl PostgresStorage {
    async fn pstn_account_of(&self, row: &PgRow) -> anyhow::Result<PstnAccount> {
        let tenant: Option<String> = row.try_get("tenant_id")?;
        let provider: String = row.try_get("provider")?;
        let sealed: String = row.try_get("credentials")?;
        let opened = self.open_opt(Some(sealed)).await?.unwrap_or_default();
        let credentials: PstnCredentials = serde_json::from_str(&opened)
            // Where and what kind, never serde's message: it quotes the
            // value it could not read, which is the secret
            // (docs/DEEP_TESTING_2.md §9, D3).
            .map_err(|e| {
                anyhow::anyhow!(
                    "an account's credentials cannot be read: {:?} error at line {} column {}",
                    e.classify(),
                    e.line(),
                    e.column()
                )
            })?;
        let settings: serde_json::Value = row.try_get("settings")?;
        let status: String = row.try_get("status")?;
        let checked_at: Option<DateTime<Utc>> = row.try_get("checked_at")?;
        let created_at: DateTime<Utc> = row.try_get("created_at")?;
        let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
        Ok(PstnAccount {
            id: row.try_get("id")?,
            tenant_id: tenant.map(|t| t.parse()).transpose()?,
            provider: provider.parse().map_err(anyhow::Error::msg)?,
            name: row.try_get("name")?,
            credentials,
            settings: serde_json::from_value::<PstnAccountSettings>(settings).unwrap_or_default(),
            status: PstnAccountStatus::parse(&status),
            status_reason: row.try_get("status_reason")?,
            checked_at: checked_at.map(Into::into),
            created_by: row.try_get("created_by")?,
            created_at: created_at.into(),
            updated_at: updated_at.into(),
        })
    }
}

/// Every column `row_to_phone_number` reads.
const NUMBER_COLUMNS: &str = "id, e164, country_code, npa, nxx, line, state, tenant_id, \
     e911_address_json, e911_callback, cnam, spam_score, carrier, lrn, ocn, rate_center, lata, \
     acquired_at, activated_at, ported_at, loa_date, foc_date, recording_enabled, \
     block_anonymous, allow_list, block_list, tags, location_id, site_id, pstn_account_id, \
     provider, created_at, updated_at";

const CONNECTION_COLUMNS: &str =
    "account_id, refs, trunk_id, drift, checked_at, created_at, updated_at";

fn connection_of(row: &PgRow) -> anyhow::Result<PstnConnection> {
    let refs: serde_json::Value = row.try_get("refs")?;
    let drift: serde_json::Value = row.try_get("drift")?;
    let trunk: Option<String> = row.try_get("trunk_id")?;
    let checked_at: Option<DateTime<Utc>> = row.try_get("checked_at")?;
    let created_at: DateTime<Utc> = row.try_get("created_at")?;
    let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
    Ok(PstnConnection {
        account_id: row.try_get("account_id")?,
        refs: serde_json::from_value(refs).unwrap_or_default(),
        trunk_id: trunk.map(TrunkId::from_string),
        drift: serde_json::from_value(drift).unwrap_or_default(),
        checked_at: checked_at.map(Into::into),
        created_at: created_at.into(),
        updated_at: updated_at.into(),
    })
}

fn offer_of(row: &PgRow) -> anyhow::Result<PstnOffer> {
    let max: Option<i32> = row.try_get("max_numbers")?;
    let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
    Ok(PstnOffer {
        account_id: row.try_get("account_id")?,
        tenant_id: row.try_get::<String, _>("tenant_id")?.parse()?,
        may_buy: row.try_get("may_buy")?,
        max_numbers: max.and_then(|m| u32::try_from(m).ok()),
        updated_at: updated_at.into(),
    })
}

#[async_trait]
impl PstnAccountStore for PostgresStorage {
    async fn list_pstn_accounts(
        &self,
        tenant: Option<&TenantId>,
    ) -> anyhow::Result<Vec<PstnAccount>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ACCOUNT_COLUMNS} FROM pstn_accounts
              WHERE tenant_id IS NOT DISTINCT FROM $1
              ORDER BY lower(name), id"
        )))
        .bind(tenant.map(|t| t.to_string()))
        .fetch_all(self.reads())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(self.pstn_account_of(row).await?);
        }
        Ok(out)
    }

    async fn get_pstn_account(&self, id: &str) -> anyhow::Result<Option<PstnAccount>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ACCOUNT_COLUMNS} FROM pstn_accounts WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.reads())
        .await?;
        match row {
            Some(row) => Ok(Some(self.pstn_account_of(&row).await?)),
            None => Ok(None),
        }
    }

    async fn put_pstn_account(&self, account: &PstnAccount) -> anyhow::Result<()> {
        let credentials = serde_json::to_string(&account.credentials)?;
        let sealed = self.seal_opt(Some(&credentials))?.unwrap_or(credentials);
        let checked_at: Option<DateTime<Utc>> = account.checked_at.map(Into::into);
        let done = sqlx::query(
            "INSERT INTO pstn_accounts (id, tenant_id, provider, name, credentials, settings,
                                        status, status_reason, checked_at, created_by,
                                        created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, now(), now())
             ON CONFLICT (id) DO UPDATE SET
                 name = EXCLUDED.name, credentials = EXCLUDED.credentials,
                 settings = EXCLUDED.settings, status = EXCLUDED.status,
                 status_reason = EXCLUDED.status_reason, checked_at = EXCLUDED.checked_at,
                 updated_at = now()",
        )
        .bind(&account.id)
        .bind(account.tenant_id.map(|t| t.to_string()))
        .bind(account.provider.as_str())
        .bind(&account.name)
        .bind(sealed)
        .bind(serde_json::to_value(&account.settings)?)
        .bind(account.status.as_str())
        .bind(&account.status_reason)
        .bind(checked_at)
        .bind(&account.created_by)
        .execute(self.writes())
        .await;
        match done {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db)) if db.code().as_deref() == Some("23505") => {
                Err(NameTaken(account.name.clone()).into())
            }
            Err(e) => Err(e.into()),
        }
    }

    async fn set_pstn_account_status(
        &self,
        id: &str,
        status: PstnAccountStatus,
        reason: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE pstn_accounts SET status = $2, status_reason = $3, checked_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .bind(status.as_str())
        .bind(reason)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_pstn_account(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM pstn_accounts WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_pstn_offers(&self, account_id: &str) -> anyhow::Result<Vec<PstnOffer>> {
        let rows = sqlx::query(
            "SELECT account_id, tenant_id, may_buy, max_numbers, updated_at
               FROM pstn_account_tenants WHERE account_id = $1 ORDER BY tenant_id",
        )
        .bind(account_id)
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(offer_of).collect()
    }

    async fn pstn_offers_for_tenant(&self, tenant: &TenantId) -> anyhow::Result<Vec<PstnOffer>> {
        let rows = sqlx::query(
            "SELECT account_id, tenant_id, may_buy, max_numbers, updated_at
               FROM pstn_account_tenants WHERE tenant_id = $1 ORDER BY account_id",
        )
        .bind(tenant.to_string())
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(offer_of).collect()
    }

    async fn put_pstn_offer(&self, offer: &PstnOffer) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO pstn_account_tenants (account_id, tenant_id, may_buy, max_numbers,
                                               updated_at)
             VALUES ($1, $2, $3, $4, now())
             ON CONFLICT (account_id, tenant_id) DO UPDATE SET
                 may_buy = EXCLUDED.may_buy, max_numbers = EXCLUDED.max_numbers,
                 updated_at = now()",
        )
        .bind(&offer.account_id)
        .bind(offer.tenant_id.to_string())
        .bind(offer.may_buy)
        .bind(
            offer
                .max_numbers
                .map(|m| i32::try_from(m).unwrap_or(i32::MAX)),
        )
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_pstn_offer(&self, account_id: &str, tenant: &TenantId) -> anyhow::Result<bool> {
        let done = sqlx::query(
            "DELETE FROM pstn_account_tenants WHERE account_id = $1 AND tenant_id = $2",
        )
        .bind(account_id)
        .bind(tenant.to_string())
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn get_pstn_connection(
        &self,
        account_id: &str,
    ) -> anyhow::Result<Option<PstnConnection>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CONNECTION_COLUMNS} FROM pstn_connections WHERE account_id = $1"
        )))
        .bind(account_id)
        .fetch_optional(self.reads())
        .await?;
        row.as_ref().map(connection_of).transpose()
    }

    async fn list_pstn_connections(&self) -> anyhow::Result<Vec<PstnConnection>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CONNECTION_COLUMNS} FROM pstn_connections ORDER BY account_id"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(connection_of).collect()
    }

    async fn put_pstn_connection(&self, c: &PstnConnection) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO pstn_connections
                 (account_id, refs, trunk_id, drift, checked_at, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, now())
             ON CONFLICT (account_id) DO UPDATE SET
                 refs = EXCLUDED.refs,
                 trunk_id = EXCLUDED.trunk_id,
                 drift = EXCLUDED.drift,
                 checked_at = EXCLUDED.checked_at,
                 updated_at = now()",
        )
        .bind(&c.account_id)
        .bind(serde_json::to_value(&c.refs)?)
        .bind(c.trunk_id.as_ref().map(|t| t.to_string()))
        .bind(serde_json::to_value(&c.drift)?)
        .bind(c.checked_at.map(DateTime::<Utc>::from))
        .bind(DateTime::<Utc>::from(c.created_at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn set_pstn_connection_drift(
        &self,
        account_id: &str,
        drift: &[String],
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE pstn_connections SET drift = $2, checked_at = now() WHERE account_id = $1",
        )
        .bind(account_id)
        .bind(serde_json::to_value(drift)?)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_pstn_connection(&self, account_id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM pstn_connections WHERE account_id = $1")
            .bind(account_id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_pstn_numbers(
        &self,
        account_id: &str,
    ) -> anyhow::Result<Vec<fcp_core::PhoneNumber>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NUMBER_COLUMNS} FROM phone_numbers WHERE pstn_account_id = $1 ORDER BY e164"
        )))
        .bind(account_id)
        .fetch_all(self.reads())
        .await?;
        rows.into_iter().map(crate::row_to_phone_number).collect()
    }

    async fn list_ordering_numbers(&self) -> anyhow::Result<Vec<fcp_core::PhoneNumber>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NUMBER_COLUMNS} FROM phone_numbers
             WHERE provider->>'state' = 'ordering' ORDER BY e164"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.into_iter().map(crate::row_to_phone_number).collect()
    }

    async fn list_emergency_pending_numbers(&self) -> anyhow::Result<Vec<fcp_core::PhoneNumber>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NUMBER_COLUMNS} FROM phone_numbers
             WHERE provider->'emergency'->>'state' IN ('registering', 'unregistering') ORDER BY e164"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.into_iter().map(crate::row_to_phone_number).collect()
    }
}
