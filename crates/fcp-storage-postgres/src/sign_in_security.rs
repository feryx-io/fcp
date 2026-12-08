//! Sign-in security's settings, rules and block history
//! (`docs/SIGN_IN_SECURITY.md` S2, migration 164).

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use fcp_core::sign_in_security::{
    BlockReason, BlockRecord, LockoutKind, LockoutRecord, LockoutSummary, RecordedBlock,
    RecordedLockout, RuleAction, SignInSecuritySettings, SignInSecurityStore, SourceRule,
    StoredRule,
};
use fcp_core::TenantId;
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
            "SELECT id, network, action, note, created_by, created_at, expires_at, service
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
                    service: row.try_get("service")?,
                })
            })
            .collect()
    }

    async fn put_source_rule(&self, rule: &StoredRule) -> anyhow::Result<()> {
        put_rule(self.writes(), rule).await
    }

    async fn add_source_rules(&self, rules: &[StoredRule]) -> anyhow::Result<()> {
        let mut tx = self.writes().begin().await?;
        for rule in rules {
            put_rule(&mut *tx, rule).await?;
        }
        tx.commit().await?;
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

    async fn count_blocks(&self, source: Option<&str>) -> anyhow::Result<u64> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sip_auth_blocks WHERE ($1::text IS NULL OR source = $1)",
        )
        .bind(source)
        .fetch_one(self.reads())
        .await?;
        Ok(n.max(0) as u64)
    }

    async fn record_lockout(&self, record: &LockoutRecord) -> anyhow::Result<i64> {
        Ok(sqlx::query_scalar(
            "INSERT INTO sign_in_lockouts
                 (kind, tenant_id, user_id, username, source_ips, usernames, attempts,
                  locked_at, locked_until)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             RETURNING id",
        )
        .bind(record.kind.as_str())
        .bind(record.tenant_id.map(|t| *t.as_uuid()))
        .bind(record.user_id)
        .bind(&record.username)
        .bind(&record.source_ips)
        .bind(&record.usernames)
        .bind(record.attempts.min(i32::MAX as u32) as i32)
        .bind(at(record.locked_at))
        .bind(record.locked_until.map(at))
        .fetch_one(self.writes())
        .await?)
    }

    async fn list_lockouts(
        &self,
        kind: Option<LockoutKind>,
        subject: Option<&str>,
        before_id: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<Vec<RecordedLockout>> {
        let rows = sqlx::query(
            "SELECT id, kind, tenant_id, user_id, username, source_ips, usernames, attempts,
                    locked_at, locked_until, unlocked_at, unlocked_by, site_id
               FROM sign_in_lockouts
              WHERE ($1::text IS NULL OR kind = $1)
                AND ($2::text IS NULL OR lower(username) = lower($2) OR $2 = ANY(source_ips))
                AND ($3::bigint IS NULL OR id < $3)
              ORDER BY id DESC
              LIMIT $4",
        )
        .bind(kind.map(LockoutKind::as_str))
        .bind(subject)
        .bind(before_id)
        .bind(limit)
        .fetch_all(self.reads())
        .await?;
        rows.iter().map(lockout_from_row).collect()
    }

    async fn count_lockouts(
        &self,
        kind: Option<LockoutKind>,
        subject: Option<&str>,
    ) -> anyhow::Result<u64> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sign_in_lockouts
              WHERE ($1::text IS NULL OR kind = $1)
                AND ($2::text IS NULL OR lower(username) = lower($2) OR $2 = ANY(source_ips))",
        )
        .bind(kind.map(LockoutKind::as_str))
        .bind(subject)
        .fetch_one(self.reads())
        .await?;
        Ok(n.max(0) as u64)
    }

    async fn lockout_summary(
        &self,
        offset: i64,
        limit: i64,
    ) -> anyhow::Result<Vec<LockoutSummary>> {
        let rows = sqlx::query(
            "WITH l AS (
                 SELECT kind, tenant_id,
                        CASE WHEN kind = 'source' THEN source_ips[1] ELSE lower(username) END
                            AS subject,
                        locked_at, source_ips, usernames
                   FROM sign_in_lockouts
             ),
             g AS (
                 SELECT kind, tenant_id, subject, count(*) AS times, max(locked_at) AS last
                   FROM l GROUP BY kind, tenant_id, subject
             )
             SELECT g.kind, g.tenant_id, g.subject, g.times, g.last,
                    COALESCE((SELECT array_agg(DISTINCT ip ORDER BY ip)
                                FROM l, unnest(l.source_ips) AS ip
                               WHERE l.kind = g.kind AND l.subject = g.subject
                                 AND l.tenant_id IS NOT DISTINCT FROM g.tenant_id),
                             '{}') AS source_ips,
                    COALESCE((SELECT array_agg(DISTINCT u ORDER BY u)
                                FROM l, unnest(l.usernames) AS u
                               WHERE l.kind = g.kind AND l.subject = g.subject
                                 AND l.tenant_id IS NOT DISTINCT FROM g.tenant_id),
                             '{}') AS usernames
               FROM g
              ORDER BY g.last DESC, g.subject
             OFFSET $1 LIMIT $2",
        )
        .bind(offset.max(0))
        .bind(limit)
        .fetch_all(self.reads())
        .await?;
        rows.into_iter()
            .map(|row| {
                let kind: String = row.try_get("kind")?;
                let tenant: Option<uuid::Uuid> = row.try_get("tenant_id")?;
                Ok(LockoutSummary {
                    kind: LockoutKind::parse(&kind)
                        .ok_or_else(|| anyhow::anyhow!("lockout kind {kind}"))?,
                    tenant_id: tenant.map(TenantId::from_uuid),
                    subject: row
                        .try_get::<Option<String>, _>("subject")?
                        .unwrap_or_default(),
                    times: row.try_get::<i64, _>("times")?.max(0) as u64,
                    last_locked_at: secs(row.try_get("last")?),
                    source_ips: row.try_get("source_ips")?,
                    usernames: row.try_get("usernames")?,
                })
            })
            .collect()
    }

    async fn count_lockout_summary(&self) -> anyhow::Result<u64> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM (
                 SELECT 1 FROM sign_in_lockouts
                  GROUP BY kind, tenant_id,
                           CASE WHEN kind = 'source' THEN source_ips[1] ELSE lower(username) END
             ) g",
        )
        .fetch_one(self.reads())
        .await?;
        Ok(n.max(0) as u64)
    }

    async fn mark_lockout_lifted(
        &self,
        kind: LockoutKind,
        tenant_id: Option<&TenantId>,
        subject: &str,
        by: Option<&str>,
    ) -> anyhow::Result<u64> {
        let done = sqlx::query(
            "UPDATE sign_in_lockouts SET unlocked_at = now(), unlocked_by = $4
              WHERE kind = $1
                AND (locked_until IS NULL OR locked_until > now()) AND unlocked_at IS NULL
                AND CASE WHEN kind = 'source' THEN source_ips[1] = $3
                         ELSE tenant_id IS NOT DISTINCT FROM $2
                              AND lower(username) = lower($3) END",
        )
        .bind(kind.as_str())
        .bind(tenant_id.map(|t| *t.as_uuid()))
        .bind(subject)
        .bind(by)
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected())
    }

    async fn sweep_lockouts(&self, before: u64) -> anyhow::Result<u64> {
        let done = sqlx::query("DELETE FROM sign_in_lockouts WHERE locked_at < $1")
            .bind(at(before))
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
        // The site's own access rules stand: only sign-in rules come down.
        sqlx::query("DELETE FROM sip_source_rules WHERE service IS NULL")
            .execute(&mut *tx)
            .await?;
        for rule in rules.iter().filter(|r| r.is_sign_in()) {
            put_rule(&mut *tx, rule).await?;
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

    async fn lockouts_after(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<(i64, RecordedLockout)>> {
        let rows = sqlx::query(
            "SELECT ship_seq, id, kind, tenant_id, user_id, username, source_ips, usernames,
                    attempts, locked_at, locked_until, unlocked_at, unlocked_by, site_id
               FROM sign_in_lockouts
              WHERE site_id IS NULL AND ship_seq > $1
              ORDER BY ship_seq LIMIT $2",
        )
        .bind(after)
        .bind(limit as i64)
        .fetch_all(self.reads())
        .await?;
        rows.iter()
            .map(|row| Ok((row.try_get("ship_seq")?, lockout_from_row(row)?)))
            .collect()
    }

    async fn record_site_lockout(
        &self,
        site_id: &str,
        lockout: &RecordedLockout,
    ) -> anyhow::Result<()> {
        let r = &lockout.record;
        sqlx::query(
            "INSERT INTO sign_in_lockouts
                 (kind, tenant_id, user_id, username, source_ips, usernames, attempts,
                  locked_at, locked_until, unlocked_at, unlocked_by, site_id, site_lockout_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (site_id, site_lockout_id) WHERE site_id IS NOT NULL DO UPDATE SET
                 locked_until = EXCLUDED.locked_until,
                 unlocked_at = EXCLUDED.unlocked_at,
                 unlocked_by = EXCLUDED.unlocked_by",
        )
        .bind(r.kind.as_str())
        .bind(r.tenant_id.map(|t| *t.as_uuid()))
        .bind(r.user_id)
        .bind(&r.username)
        .bind(&r.source_ips)
        .bind(&r.usernames)
        .bind(r.attempts.min(i32::MAX as u32) as i32)
        .bind(at(r.locked_at))
        .bind(r.locked_until.map(at))
        .bind(lockout.unlocked_at.map(at))
        .bind(&lockout.unlocked_by)
        .bind(site_id)
        .bind(lockout.id)
        .execute(self.writes())
        .await?;
        Ok(())
    }
}

/// A `sign_in_lockouts` row as kept.
fn lockout_from_row(row: &sqlx::postgres::PgRow) -> anyhow::Result<RecordedLockout> {
    let kind: String = row.try_get("kind")?;
    let tenant: Option<uuid::Uuid> = row.try_get("tenant_id")?;
    let unlocked: Option<DateTime<Utc>> = row.try_get("unlocked_at")?;
    let until: Option<DateTime<Utc>> = row.try_get("locked_until")?;
    Ok(RecordedLockout {
        id: row.try_get("id")?,
        record: LockoutRecord {
            kind: LockoutKind::parse(&kind)
                .ok_or_else(|| anyhow::anyhow!("lockout kind {kind}"))?,
            tenant_id: tenant.map(TenantId::from_uuid),
            user_id: row.try_get("user_id")?,
            username: row.try_get("username")?,
            source_ips: row.try_get("source_ips")?,
            usernames: row.try_get("usernames")?,
            attempts: row.try_get::<i32, _>("attempts")?.max(0) as u32,
            locked_at: secs(row.try_get("locked_at")?),
            locked_until: until.map(secs),
        },
        unlocked_at: unlocked.map(secs),
        unlocked_by: row.try_get("unlocked_by")?,
        site_id: row.try_get("site_id")?,
    })
}

/// Write one rule, made or changed.
async fn put_rule<'e, E>(db: E, rule: &StoredRule) -> anyhow::Result<()>
where
    E: sqlx::PgExecutor<'e>,
{
    sqlx::query(
        "INSERT INTO sip_source_rules (id, network, action, note, created_by, created_at, expires_at, service)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (id) DO UPDATE SET
             network = EXCLUDED.network, action = EXCLUDED.action,
             note = EXCLUDED.note, expires_at = EXCLUDED.expires_at,
             service = EXCLUDED.service",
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
    .bind(&rule.service)
    .execute(db)
    .await?;
    Ok(())
}
