//! PostgreSQL implementation of the API token store.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::storage::{ApiToken, ApiTokenScope, ApiTokenStore};
use fcp_core::{ApiTokenId, TenantId};
use sqlx::{Pool, Postgres, Row};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn system_time_to_datetime(st: SystemTime) -> DateTime<Utc> {
    let duration = st.duration_since(UNIX_EPOCH).unwrap_or_default();
    DateTime::from_timestamp(duration.as_secs() as i64, duration.subsec_nanos()).unwrap_or_default()
}

fn datetime_to_system_time(dt: DateTime<Utc>) -> SystemTime {
    UNIX_EPOCH
        + Duration::from_secs(dt.timestamp() as u64)
        + Duration::from_nanos(dt.timestamp_subsec_nanos() as u64)
}

/// Every column a token is read with.
const TOKEN_COLUMNS: &str =
    "id, name, token_hash, prefix, user_id, tenant_id, permissions, expires_at, \
     created_at, last_used_at, scope, revoked_at, revoked_by, previous_token_hash, \
     previous_expires_at, rotated_at";

/// PostgreSQL-backed API token store.
#[derive(Clone)]
pub struct PostgresApiTokenStore {
    pool: crate::PoolGate,
}

impl PostgresApiTokenStore {
    pub fn new(pool: impl Into<crate::PoolGate>) -> Self {
        Self { pool: pool.into() }
    }

    fn pool(&self) -> &Pool<Postgres> {
        self.pool.pool()
    }
}

#[async_trait]
impl ApiTokenStore for PostgresApiTokenStore {
    async fn create_api_token(&self, token: ApiToken) -> anyhow::Result<()> {
        let permissions_json = serde_json::to_value(&token.permissions)?;
        let expires_at = token.expires_at.map(system_time_to_datetime);

        sqlx::query(
            "INSERT INTO api_tokens (id, name, token_hash, prefix, user_id, tenant_id, permissions, expires_at, created_at, scope)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(token.id.to_string())
        .bind(&token.name)
        .bind(&token.token_hash)
        .bind(&token.prefix)
        .bind(&token.user_id)
        .bind(token.tenant_id.to_string())
        .bind(permissions_json)
        .bind(expires_at)
        .bind(system_time_to_datetime(token.created_at))
        .bind(token.scope.as_str())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn list_api_tokens(&self, tenant_id: &TenantId) -> anyhow::Result<Vec<ApiToken>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOKEN_COLUMNS}
             FROM api_tokens
             WHERE tenant_id = $1
             ORDER BY created_at DESC"
        )))
        .bind(tenant_id.to_string())
        .fetch_all(self.pool())
        .await?;

        Ok(rows.iter().map(row_to_api_token).collect())
    }

    async fn get_api_token(&self, id: &ApiTokenId) -> anyhow::Result<Option<ApiToken>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOKEN_COLUMNS}
             FROM api_tokens
             WHERE id = $1"
        )))
        .bind(id.to_string())
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(row_to_api_token))
    }

    async fn get_api_token_by_hash(&self, token_hash: &str) -> anyhow::Result<Option<ApiToken>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOKEN_COLUMNS}
             FROM api_tokens
             WHERE token_hash = $1
                OR (previous_token_hash = $1 AND previous_expires_at > NOW())"
        )))
        .bind(token_hash)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(row_to_api_token))
    }

    async fn delete_api_token(&self, id: &ApiTokenId) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM api_tokens WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        Ok(())
    }

    async fn revoke_api_token(&self, id: &ApiTokenId, revoked_by: &str) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE api_tokens SET revoked_at = COALESCE(revoked_at, NOW()),
                    revoked_by = COALESCE(revoked_by, $2)
             WHERE id = $1",
        )
        .bind(id.to_string())
        .bind(revoked_by)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn rotate_api_token(
        &self,
        id: &ApiTokenId,
        new_hash: &str,
        new_prefix: &str,
        previous_valid_until: SystemTime,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE api_tokens SET previous_token_hash = token_hash,
                    previous_expires_at = $4,
                    token_hash = $2, prefix = $3, rotated_at = NOW()
             WHERE id = $1 AND revoked_at IS NULL",
        )
        .bind(id.to_string())
        .bind(new_hash)
        .bind(new_prefix)
        .bind(system_time_to_datetime(previous_valid_until))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn update_last_used(&self, id: &ApiTokenId) -> anyhow::Result<()> {
        sqlx::query("UPDATE api_tokens SET last_used_at = NOW() WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        Ok(())
    }

    async fn set_api_token_maker(
        &self,
        id: &ApiTokenId,
        maker: &fcp_core::UserId,
    ) -> anyhow::Result<()> {
        sqlx::query("UPDATE api_tokens SET user_id = $2 WHERE id = $1")
            .bind(id.to_string())
            .bind(maker.to_string())
            .execute(self.pool())
            .await?;
        Ok(())
    }
}

fn row_to_api_token(row: &sqlx::postgres::PgRow) -> ApiToken {
    let created_at: DateTime<Utc> = row.get("created_at");
    let expires_at: Option<DateTime<Utc>> = row.get("expires_at");
    let last_used_at: Option<DateTime<Utc>> = row.get("last_used_at");
    let permissions_json: serde_json::Value = row.get("permissions");
    let permissions: Vec<String> = serde_json::from_value(permissions_json).unwrap_or_default();

    let id_str: String = row.get("id");
    let tenant_str: String = row.get("tenant_id");

    ApiToken {
        id: id_str.parse().unwrap_or_else(|_| ApiTokenId::new()),
        name: row.get("name"),
        token_hash: row.get("token_hash"),
        prefix: row.get("prefix"),
        user_id: row.get("user_id"),
        tenant_id: tenant_str.parse().unwrap_or_else(|_| TenantId::nil()),
        permissions,
        expires_at: expires_at.map(datetime_to_system_time),
        created_at: datetime_to_system_time(created_at),
        last_used_at: last_used_at.map(datetime_to_system_time),
        scope: row
            .get::<String, _>("scope")
            .parse()
            .unwrap_or(ApiTokenScope::Admin),
        revoked_at: row
            .get::<Option<DateTime<Utc>>, _>("revoked_at")
            .map(datetime_to_system_time),
        revoked_by: row.get("revoked_by"),
        previous_token_hash: row.get("previous_token_hash"),
        previous_expires_at: row
            .get::<Option<DateTime<Utc>>, _>("previous_expires_at")
            .map(datetime_to_system_time),
        rotated_at: row
            .get::<Option<DateTime<Utc>>, _>("rotated_at")
            .map(datetime_to_system_time),
    }
}
