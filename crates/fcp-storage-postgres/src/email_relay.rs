//! Email relays (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5, migration 176).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::email_relay::{EmailRelay, EmailRelayStore, RelaySecurity, StoredRelay};
use fcp_core::TenantId;
use sqlx::Row;

use crate::PostgresStorage;

/// The row's id: `platform`, or the tenant's id.
fn row_id(tenant: Option<&TenantId>) -> String {
    tenant
        .map(|t| t.to_string())
        .unwrap_or_else(|| "platform".to_string())
}

#[async_trait]
impl EmailRelayStore for PostgresStorage {
    async fn get_email_relay(
        &self,
        tenant: Option<&TenantId>,
    ) -> anyhow::Result<Option<StoredRelay>> {
        let row = sqlx::query(
            "SELECT host, port, security, username, password, from_address, from_name,
                    reply_to, updated_by, updated_at
               FROM email_relays WHERE id = $1",
        )
        .bind(row_id(tenant))
        .fetch_optional(self.reads())
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let port: i32 = row.try_get("port")?;
        let security: String = row.try_get("security")?;
        let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
        Ok(Some(StoredRelay {
            relay: EmailRelay {
                host: row.try_get("host")?,
                port: u16::try_from(port).unwrap_or(587),
                security: RelaySecurity::parse(&security),
                username: row.try_get("username")?,
                password: self.open_opt(row.try_get("password")?).await?,
                from_address: row.try_get("from_address")?,
                from_name: row.try_get("from_name")?,
                reply_to: row.try_get("reply_to")?,
            },
            updated_by: row.try_get("updated_by")?,
            updated_at: updated_at.into(),
        }))
    }

    async fn put_email_relay(
        &self,
        tenant: Option<&TenantId>,
        relay: &EmailRelay,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO email_relays (id, tenant_id, host, port, security, username, password,
                                       from_address, from_name, reply_to, updated_by, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now())
             ON CONFLICT (id) DO UPDATE SET
                 host = EXCLUDED.host, port = EXCLUDED.port, security = EXCLUDED.security,
                 username = EXCLUDED.username, password = EXCLUDED.password,
                 from_address = EXCLUDED.from_address, from_name = EXCLUDED.from_name,
                 reply_to = EXCLUDED.reply_to, updated_by = EXCLUDED.updated_by,
                 updated_at = now()",
        )
        .bind(row_id(tenant))
        .bind(tenant.map(|t| t.to_string()))
        .bind(&relay.host)
        .bind(i32::from(relay.port))
        .bind(relay.security.as_str())
        .bind(&relay.username)
        .bind(self.seal_opt(relay.password.as_deref())?)
        .bind(&relay.from_address)
        .bind(&relay.from_name)
        .bind(&relay.reply_to)
        .bind(by)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_email_relay(&self, tenant: Option<&TenantId>) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM email_relays WHERE id = $1")
            .bind(row_id(tenant))
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
