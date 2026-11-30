//! Sign-in security's settings, rules and block history
//! (`docs/SIGN_IN_SECURITY.md` S2, migration 164).

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use fcp_core::sign_in_security::{
    BlockReason, BlockRecord, RecordedBlock, RuleAction, SignInSecuritySettings,
    SignInSecurityStore, SourceRule, StoredRule,
};
use sqlx::Row;

use crate::PostgresStorage;

fn at(secs: u64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs as i64, 0)
        .single()
        .unwrap_or_else(Utc::now)
}

fn secs(t: DateTime<Utc>) -> u64 {
    t.timestamp().max(0) as u64
}

#[async_trait]
impl SignInSecurityStore for PostgresStorage {
    async fn get_sign_in_security(&self) -> anyhow::Result<Option<SignInSecuritySettings>> {
        let row = sqlx::query("SELECT sip, web FROM sign_in_security WHERE id = 1")
            .fetch_optional(self.reads())
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(SignInSecuritySettings {
            sip: serde_json::from_value(row.try_get("sip")?)?,
            web: serde_json::from_value(row.try_get("web")?)?,
        }))
    }

    async fn put_sign_in_security(
        &self,
        settings: &SignInSecuritySettings,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO sign_in_security (id, sip, web, updated_by, updated_at)
             VALUES (1, $1, $2, $3, now())
             ON CONFLICT (id) DO UPDATE SET
                 sip = EXCLUDED.sip, web = EXCLUDED.web,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(serde_json::to_value(&settings.sip)?)
        .bind(serde_json::to_value(&settings.web)?)
        .bind(by)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn list_source_rules(&self) -> anyhow::Result<Vec<StoredRule>> {
        let rows = sqlx::query(
            "SELECT id, network, action, note, created_by, created_at, expires_at
               FROM sip_source_rules ORDER BY created_at, id",
        )
        .fetch_all(self.reads())
        .await?;
        rows.into_iter()
            .map(|row| {
                let network: String = row.try_get("network")?;
                let action: String = row.try_get("action")?;
                let expires: Option<DateTime<Utc>> = row.try_get("expires_at")?;
                Ok(StoredRule {
                    id: row.try_get("id")?,
                    rule: SourceRule {
                        network: network.parse()?,
                        action: if action == "deny" {
                            RuleAction::Deny
                        } else {
                            RuleAction::Allow
                        },
                        expires_at: expires.map(secs),
                    },
                    note: row.try_get("note")?,
                    created_by: row.try_get("created_by")?,
                    created_at: secs(row.try_get("created_at")?),
                })
            })
            .collect()
    }

    async fn put_source_rule(&self, rule: &StoredRule) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO sip_source_rules (id, network, action, note, created_by, created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET
                 network = EXCLUDED.network, action = EXCLUDED.action,
                 note = EXCLUDED.note, expires_at = EXCLUDED.expires_at",
        )
        .bind(rule.id)
        .bind(rule.rule.network.to_string())
        .bind(match rule.rule.action {
            RuleAction::Allow => "allow",
            RuleAction::Deny => "deny",
        })
        .bind(&rule.note)
        .bind(&rule.created_by)
        .bind(at(rule.created_at))
        .bind(rule.rule.expires_at.map(at))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_source_rule(&self, id: &uuid::Uuid) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM sip_source_rules WHERE id = $1")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() == 1)
    }

    async fn record_block(
        &self,
        stream_id: &str,
        record: &BlockRecord,
        site_id: Option<&str>,
    ) -> anyhow::Result<bool> {
        let done = sqlx::query(
            "INSERT INTO sip_auth_blocks
                 (stream_id, source, node_id, site_id, blocked_at, until, failures, usernames, realm, repeat, reason)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (stream_id) DO NOTHING",
        )
        .bind(stream_id)
        .bind(record.source.to_string())
        .bind(&record.node)
        .bind(site_id)
        .bind(at(record.at))
        .bind(at(record.until))
        .bind(record.failures as i32)
        .bind(&record.usernames)
        .bind(&record.realm)
        .bind(record.repeat.min(i32::MAX as u32) as i32)
        .bind(record.reason.as_str())
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected() == 1)
    }

    async fn last_recorded_stream_id(&self) -> anyhow::Result<Option<String>> {
        // Stream ids are `<ms>-<seq>`: the newest row by its own id was
        // recorded last, and the stream is read in order.
        Ok(sqlx::query_scalar(
            "SELECT stream_id FROM sip_auth_blocks WHERE site_id IS NULL ORDER BY id DESC LIMIT 1",
        )
        .fetch_optional(self.reads())
        .await?)
    }

    async fn list_blocks(
        &self,
        source: Option<&str>,
        before_id: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<RecordedBlock>> {
        let rows = sqlx::query(
            "SELECT id, source, node_id, site_id, blocked_at, until, failures, usernames, realm,
                    repeat, reason, unblocked_at, unblocked_by
               FROM sip_auth_blocks
              WHERE ($1::text IS NULL OR source = $1)
                AND ($2::bigint IS NULL OR id < $2)
              ORDER BY id DESC
              LIMIT $3",
        )
        .bind(source)
        .bind(before_id)
        .bind(limit)
        .fetch_all(self.reads())
        .await?;
        rows.into_iter()
            .map(|row| {
                let source: String = row.try_get("source")?;
                let failures: i32 = row.try_get("failures")?;
                let unblocked: Option<DateTime<Utc>> = row.try_get("unblocked_at")?;
                Ok(RecordedBlock {
                    id: row.try_get("id")?,
                    record: BlockRecord {
                        source: source.parse()?,
                        node: row.try_get("node_id")?,
                        failures: failures.max(0) as u32,
                        usernames: row.try_get("usernames")?,
                        realm: row.try_get("realm")?,
                        at: secs(row.try_get("blocked_at")?),
                        until: secs(row.try_get("until")?),
                        repeat: row.try_get::<i32, _>("repeat")?.max(0) as u32,
                        reason: BlockReason::parse(row.try_get("reason")?),
                    },
                    site_id: row.try_get("site_id")?,
                    unblocked_at: unblocked.map(secs),
                    unblocked_by: row.try_get("unblocked_by")?,
                })
            })
            .collect()
    }

    async fn mark_unblocked(&self, source: &str, by: Option<&str>) -> anyhow::Result<u64> {
        let done = sqlx::query(
            "UPDATE sip_auth_blocks SET unblocked_at = now(), unblocked_by = $2
              WHERE source = $1 AND until > now() AND unblocked_at IS NULL",
        )
        .bind(source)
        .bind(by)
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected())
    }

    async fn sweep_blocks(&self, before: u64) -> anyhow::Result<u64> {
        let done = sqlx::query("DELETE FROM sip_auth_blocks WHERE blocked_at < $1")
            .bind(at(before))
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected())
    }

    async fn replace_source_rules(&self, rules: &[StoredRule]) -> anyhow::Result<()> {
        let mut tx = self.writes().begin().await?;
        sqlx::query("DELETE FROM sip_source_rules")
            .execute(&mut *tx)
            .await?;
        for rule in rules {
            sqlx::query(
                "INSERT INTO sip_source_rules (id, network, action, note, created_by, created_at, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(rule.id)
            .bind(rule.rule.network.to_string())
            .bind(match rule.rule.action {
                RuleAction::Allow => "allow",
                RuleAction::Deny => "deny",
            })
            .bind(&rule.note)
            .bind(&rule.created_by)
            .bind(at(rule.created_at))
            .bind(rule.rule.expires_at.map(at))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn blocks_after(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<(i64, String, BlockRecord)>> {
        let rows = sqlx::query(
            "SELECT ship_seq, stream_id, source, node_id, blocked_at, until, failures, usernames, realm, repeat, reason
               FROM sip_auth_blocks
              WHERE site_id IS NULL AND ship_seq > $1
              ORDER BY ship_seq LIMIT $2",
        )
        .bind(after)
        .bind(limit as i64)
        .fetch_all(self.reads())
        .await?;
        rows.into_iter()
            .map(|row| {
                let source: String = row.try_get("source")?;
                let failures: i32 = row.try_get("failures")?;
                Ok((
                    row.try_get("ship_seq")?,
                    row.try_get("stream_id")?,
                    BlockRecord {
                        source: source.parse()?,
                        node: row.try_get("node_id")?,
                        failures: failures.max(0) as u32,
                        usernames: row.try_get("usernames")?,
                        realm: row.try_get("realm")?,
                        at: secs(row.try_get("blocked_at")?),
                        until: secs(row.try_get("until")?),
                        repeat: row.try_get::<i32, _>("repeat")?.max(0) as u32,
                        reason: BlockReason::parse(row.try_get("reason")?),
                    },
                ))
            })
            .collect()
    }
}
