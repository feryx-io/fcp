//! The platform's header manipulation rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d).

use chrono::{DateTime, Utc};
use fcp_core::header_rules::{HmrRule, StoredHeaderRule};
use sqlx::Row;

use crate::{datetime_to_system_time, system_time_to_datetime, PostgresStorage};

const COLUMNS: &str = "id, rule, created_at, updated_at";

fn row_to_rule(row: &sqlx::postgres::PgRow) -> anyhow::Result<StoredHeaderRule> {
    let rule: serde_json::Value = row.try_get("rule")?;
    Ok(StoredHeaderRule {
        id: row.try_get("id")?,
        rule: serde_json::from_value::<HmrRule>(rule)?,
        created_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("created_at")?),
        updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
    })
}

impl PostgresStorage {
    pub(crate) async fn header_rules_list(&self) -> anyhow::Result<Vec<StoredHeaderRule>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM header_rules ORDER BY priority, name"
        )))
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(row_to_rule).collect()
    }

    pub(crate) async fn header_rule_get(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<StoredHeaderRule>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM header_rules WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.writes())
        .await?;
        row.as_ref().map(row_to_rule).transpose()
    }

    pub(crate) async fn header_rule_put(&self, rule: &StoredHeaderRule) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO header_rules (id, name, priority, enabled, rule, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name,
                 priority = EXCLUDED.priority, enabled = EXCLUDED.enabled,
                 rule = EXCLUDED.rule, updated_at = EXCLUDED.updated_at",
        )
        .bind(&rule.id)
        .bind(&rule.rule.name)
        .bind(rule.rule.priority as i32)
        .bind(rule.rule.enabled)
        .bind(serde_json::to_value(&rule.rule)?)
        .bind(system_time_to_datetime(rule.created_at))
        .bind(system_time_to_datetime(rule.updated_at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    pub(crate) async fn header_rule_delete(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM header_rules WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
