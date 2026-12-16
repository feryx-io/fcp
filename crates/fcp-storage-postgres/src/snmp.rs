//! SNMP destinations (`docs/SNMP.md` §2.6, migration 200).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::snmp::{
    ClearOutcome, Damping, NewAlarm, RaiseOutcome, SiteDestination, SnmpAlarm, SnmpAuth,
    SnmpDelivery, SnmpDestination, SnmpFilter, SnmpNotify, SnmpPrivacy, SnmpStore, SnmpUser,
    SnmpVersion, StoredDestination,
};
use sqlx::postgres::PgRow;
use sqlx::Row;
use std::time::{Duration, SystemTime};

use crate::PostgresStorage;

const ALARM_COLUMNS: &str = "id, alarm_id, trap, severity, text, node_id, service_kind, host,
     region, site_id, tenant_id, raised_at, changed_at, cleared_at, flapping, clear_pending_since,
     acknowledged_at, acknowledged_by, acknowledged_note";

fn time(at: DateTime<Utc>) -> SystemTime {
    at.into()
}

fn alarm_from_row(row: &PgRow) -> anyhow::Result<SnmpAlarm> {
    Ok(SnmpAlarm {
        id: row.try_get("id")?,
        alarm_id: row.try_get("alarm_id")?,
        trap: row.try_get("trap")?,
        severity: row.try_get("severity")?,
        text: row.try_get("text")?,
        node_id: row.try_get("node_id")?,
        service_kind: row.try_get("service_kind")?,
        host: row.try_get("host")?,
        region: row.try_get("region")?,
        site_id: row.try_get("site_id")?,
        tenant_id: row.try_get("tenant_id")?,
        raised_at: time(row.try_get("raised_at")?),
        changed_at: time(row.try_get("changed_at")?),
        cleared_at: row
            .try_get::<Option<DateTime<Utc>>, _>("cleared_at")?
            .map(time),
        flapping: row.try_get("flapping")?,
        clear_pending_since: row
            .try_get::<Option<DateTime<Utc>>, _>("clear_pending_since")?
            .map(time),
        acknowledged_at: row
            .try_get::<Option<DateTime<Utc>>, _>("acknowledged_at")?
            .map(time),
        acknowledged_by: row.try_get("acknowledged_by")?,
        acknowledged_note: row.try_get("acknowledged_note")?,
    })
}

fn delivery_from_row(row: &PgRow) -> anyhow::Result<SnmpDelivery> {
    Ok(SnmpDelivery {
        destination_id: row.try_get("destination_id")?,
        at: time(row.try_get("at")?),
        trap: row.try_get("trap")?,
        event_type: row.try_get("event_type")?,
        alarm_id: row.try_get("alarm_id")?,
        outcome: row.try_get("outcome")?,
        attempts: u32::try_from(row.try_get::<i32, _>("attempts")?).unwrap_or(0),
        error: row.try_get("error")?,
        sender: row.try_get("sender")?,
    })
}

fn interval(d: Duration) -> f64 {
    d.as_secs_f64()
}

const COLUMNS: &str = "id, name, host, port, version, community, user_name, auth, auth_password,
     privacy, privacy_password, notify, timeout_ms, retries, filter, rate_per_sec, burst,
     enabled, created_at, updated_by, updated_at, site_id, tenant_id";

fn auth_str(a: SnmpAuth) -> &'static str {
    match a {
        SnmpAuth::Sha1 => "sha1",
        SnmpAuth::Sha224 => "sha224",
        SnmpAuth::Sha256 => "sha256",
        SnmpAuth::Sha384 => "sha384",
        SnmpAuth::Sha512 => "sha512",
    }
}

fn parse_auth(s: &str) -> SnmpAuth {
    match s {
        "sha1" => SnmpAuth::Sha1,
        "sha224" => SnmpAuth::Sha224,
        "sha384" => SnmpAuth::Sha384,
        "sha512" => SnmpAuth::Sha512,
        _ => SnmpAuth::Sha256,
    }
}

fn privacy_str(p: SnmpPrivacy) -> &'static str {
    match p {
        SnmpPrivacy::None => "none",
        SnmpPrivacy::Aes128 => "aes128",
        SnmpPrivacy::Aes192 => "aes192",
        SnmpPrivacy::Aes256 => "aes256",
    }
}

fn parse_privacy(s: &str) -> SnmpPrivacy {
    match s {
        "none" => SnmpPrivacy::None,
        "aes192" => SnmpPrivacy::Aes192,
        "aes256" => SnmpPrivacy::Aes256,
        _ => SnmpPrivacy::Aes128,
    }
}

impl PostgresStorage {
    async fn site_destination_from_row(&self, row: PgRow) -> anyhow::Result<SiteDestination> {
        let site_id: Option<String> = row.try_get("site_id")?;
        let tenant_id: Option<String> = row.try_get("tenant_id")?;
        let stored = self.destination_from_row(row).await?;
        Ok(SiteDestination {
            site_id: site_id.unwrap_or_default(),
            tenant_id: tenant_id.unwrap_or_default(),
            destination: stored.destination,
        })
    }

    /// Keep a destination, the platform's (`site` none) or a site's
    /// (`(site, tenant)`). An id another owner holds is not taken over.
    async fn put_destination_at(
        &self,
        d: &SnmpDestination,
        by: Option<&str>,
        site: Option<(&str, &str)>,
    ) -> anyhow::Result<()> {
        let user = d.user.as_ref().filter(|_| d.version == SnmpVersion::V3);
        let community = d
            .community
            .as_deref()
            .filter(|_| d.version == SnmpVersion::V2c);
        let privacy_password = user
            .filter(|u| u.privacy != SnmpPrivacy::None)
            .map(|u| u.privacy_password.as_str());
        sqlx::query(
            "INSERT INTO snmp_destinations
                 (id, name, host, port, version, community, user_name, auth, auth_password,
                  privacy, privacy_password, notify, timeout_ms, retries, filter, rate_per_sec,
                  burst, enabled, updated_by, updated_at, site_id, tenant_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, $18, $19, now(), $20, $21)
             ON CONFLICT (id) DO UPDATE SET
                 name = EXCLUDED.name, host = EXCLUDED.host, port = EXCLUDED.port,
                 version = EXCLUDED.version, community = EXCLUDED.community,
                 user_name = EXCLUDED.user_name, auth = EXCLUDED.auth,
                 auth_password = EXCLUDED.auth_password, privacy = EXCLUDED.privacy,
                 privacy_password = EXCLUDED.privacy_password, notify = EXCLUDED.notify,
                 timeout_ms = EXCLUDED.timeout_ms, retries = EXCLUDED.retries,
                 filter = EXCLUDED.filter, rate_per_sec = EXCLUDED.rate_per_sec,
                 burst = EXCLUDED.burst, enabled = EXCLUDED.enabled,
                 updated_by = EXCLUDED.updated_by, updated_at = now()
             WHERE snmp_destinations.site_id IS NOT DISTINCT FROM EXCLUDED.site_id",
        )
        .bind(&d.id)
        .bind(&d.name)
        .bind(&d.host)
        .bind(i32::from(d.port))
        .bind(if d.version == SnmpVersion::V2c {
            "v2c"
        } else {
            "v3"
        })
        .bind(self.seal_opt(community)?)
        .bind(user.map(|u| u.name.as_str()))
        .bind(user.map(|u| auth_str(u.auth)))
        .bind(self.seal_opt(user.map(|u| u.auth_password.as_str()))?)
        .bind(user.map(|u| privacy_str(u.privacy)))
        .bind(self.seal_opt(privacy_password)?)
        .bind(if d.notify == SnmpNotify::Inform {
            "inform"
        } else {
            "trap"
        })
        .bind(i32::try_from(d.timeout_ms).unwrap_or(5_000))
        .bind(i32::try_from(d.retries).unwrap_or(3))
        .bind(serde_json::to_value(&d.filter)?)
        .bind(i32::try_from(d.rate_per_sec).unwrap_or(50))
        .bind(i32::try_from(d.burst).unwrap_or(200))
        .bind(d.enabled)
        .bind(by)
        .bind(site.map(|(s, _)| s))
        .bind(site.map(|(_, t)| t))
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn destination_from_row(&self, row: PgRow) -> anyhow::Result<StoredDestination> {
        let version: String = row.try_get("version")?;
        let version = if version == "v2c" {
            SnmpVersion::V2c
        } else {
            SnmpVersion::V3
        };
        let user = match row.try_get::<Option<String>, _>("user_name")? {
            Some(name) => Some(SnmpUser {
                name,
                auth: parse_auth(
                    &row.try_get::<Option<String>, _>("auth")?
                        .unwrap_or_default(),
                ),
                auth_password: self
                    .open_opt(row.try_get("auth_password")?)
                    .await?
                    .unwrap_or_default(),
                privacy: parse_privacy(
                    &row.try_get::<Option<String>, _>("privacy")?
                        .unwrap_or_default(),
                ),
                privacy_password: self
                    .open_opt(row.try_get("privacy_password")?)
                    .await?
                    .unwrap_or_default(),
            }),
            None => None,
        };
        let notify: String = row.try_get("notify")?;
        let filter: serde_json::Value = row.try_get("filter")?;
        let port: i32 = row.try_get("port")?;
        let timeout_ms: i32 = row.try_get("timeout_ms")?;
        let retries: i32 = row.try_get("retries")?;
        let rate: i32 = row.try_get("rate_per_sec")?;
        let burst: i32 = row.try_get("burst")?;
        let created_at: DateTime<Utc> = row.try_get("created_at")?;
        let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
        Ok(StoredDestination {
            destination: SnmpDestination {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                host: row.try_get("host")?,
                port: u16::try_from(port).unwrap_or(162),
                version,
                community: self.open_opt(row.try_get("community")?).await?,
                user,
                notify: if notify == "inform" {
                    SnmpNotify::Inform
                } else {
                    SnmpNotify::Trap
                },
                timeout_ms: u32::try_from(timeout_ms).unwrap_or(5_000),
                retries: u32::try_from(retries).unwrap_or(3),
                filter: serde_json::from_value::<SnmpFilter>(filter).unwrap_or_default(),
                rate_per_sec: u32::try_from(rate).unwrap_or(50),
                burst: u32::try_from(burst).unwrap_or(200),
                enabled: row.try_get("enabled")?,
            },
            created_at: created_at.into(),
            updated_by: row.try_get("updated_by")?,
            updated_at: updated_at.into(),
        })
    }
}

#[async_trait]
impl SnmpStore for PostgresStorage {
    async fn list_snmp_destinations(&self) -> anyhow::Result<Vec<StoredDestination>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM snmp_destinations WHERE site_id IS NULL ORDER BY lower(name), id"
        )))
        .fetch_all(self.reads())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.destination_from_row(row).await?);
        }
        Ok(out)
    }

    async fn get_snmp_destination(&self, id: &str) -> anyhow::Result<Option<StoredDestination>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM snmp_destinations WHERE id = $1 AND site_id IS NULL"
        )))
        .bind(id)
        .fetch_optional(self.reads())
        .await?;
        match row {
            Some(row) => Ok(Some(self.destination_from_row(row).await?)),
            None => Ok(None),
        }
    }

    async fn put_snmp_destination(
        &self,
        d: &SnmpDestination,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        self.put_destination_at(d, by, None).await
    }

    async fn list_site_snmp_destinations(
        &self,
        site_id: &str,
    ) -> anyhow::Result<Vec<StoredDestination>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM snmp_destinations WHERE site_id = $1 ORDER BY lower(name), id"
        )))
        .bind(site_id)
        .fetch_all(self.reads())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.destination_from_row(row).await?);
        }
        Ok(out)
    }

    async fn list_tenant_site_snmp_destinations(
        &self,
        tenant_id: &str,
    ) -> anyhow::Result<Vec<SiteDestination>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM snmp_destinations WHERE tenant_id = $1 ORDER BY site_id, id"
        )))
        .bind(tenant_id)
        .fetch_all(self.reads())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.site_destination_from_row(row).await?);
        }
        Ok(out)
    }

    async fn get_site_snmp_destination(&self, id: &str) -> anyhow::Result<Option<SiteDestination>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM snmp_destinations WHERE id = $1 AND site_id IS NOT NULL"
        )))
        .bind(id)
        .fetch_optional(self.reads())
        .await?;
        match row {
            Some(row) => Ok(Some(self.site_destination_from_row(row).await?)),
            None => Ok(None),
        }
    }

    async fn put_site_snmp_destination(
        &self,
        site: &SiteDestination,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        self.put_destination_at(
            &site.destination,
            by,
            Some((site.site_id.as_str(), site.tenant_id.as_str())),
        )
        .await
    }

    async fn delete_site_snmp_destination(&self, site_id: &str, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM snmp_destinations WHERE id = $1 AND site_id = $2")
            .bind(id)
            .bind(site_id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn delete_snmp_destination(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM snmp_destinations WHERE id = $1 AND site_id IS NULL")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn raise_snmp_alarm(&self, a: &NewAlarm) -> anyhow::Result<RaiseOutcome> {
        let mut tx = self.writes().begin().await?;
        let inserted = sqlx::query(
            "INSERT INTO snmp_alarms (alarm_id, trap, severity, text, node_id, service_kind,
                                      host, region, site_id, tenant_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (alarm_id) WHERE cleared_at IS NULL DO NOTHING
             RETURNING id",
        )
        .bind(&a.alarm_id)
        .bind(&a.trap)
        .bind(&a.severity)
        .bind(&a.text)
        .bind(&a.node_id)
        .bind(&a.service_kind)
        .bind(&a.host)
        .bind(&a.region)
        .bind(&a.site_id)
        .bind(&a.tenant_id)
        .fetch_optional(&mut *tx)
        .await?;
        if inserted.is_some() {
            tx.commit().await?;
            return Ok(RaiseOutcome::Raised);
        }
        // Raised already: a held clear is called off, a new severity sent.
        let row = sqlx::query(
            "SELECT severity, clear_pending_since IS NOT NULL AS held FROM snmp_alarms
             WHERE alarm_id = $1 AND cleared_at IS NULL FOR UPDATE",
        )
        .bind(&a.alarm_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            // Cleared between the two statements: raise it anew.
            tx.rollback().await?;
            return Box::pin(self.raise_snmp_alarm(a)).await;
        };
        let previous: String = row.try_get("severity")?;
        let held: bool = row.try_get("held")?;
        let changed = previous != a.severity;
        if changed || held {
            sqlx::query(
                "UPDATE snmp_alarms SET severity = $2, text = $3, clear_pending_since = NULL,
                        changed_at = CASE WHEN severity <> $2 THEN now() ELSE changed_at END,
                        acknowledged_at = CASE WHEN severity <> $2 THEN NULL ELSE acknowledged_at END,
                        acknowledged_by = CASE WHEN severity <> $2 THEN NULL ELSE acknowledged_by END,
                        acknowledged_note = CASE WHEN severity <> $2 THEN '' ELSE acknowledged_note END
                 WHERE alarm_id = $1 AND cleared_at IS NULL",
            )
            .bind(&a.alarm_id)
            .bind(&a.severity)
            .bind(&a.text)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(if changed {
            RaiseOutcome::Changed { previous }
        } else {
            RaiseOutcome::Unchanged
        })
    }

    async fn clear_snmp_alarm(
        &self,
        alarm_id: &str,
        damping: &Damping,
    ) -> anyhow::Result<ClearOutcome> {
        let mut tx = self.writes().begin().await?;
        let row = sqlx::query(
            "SELECT flapping,
                    (SELECT count(*) FROM snmp_alarms r
                      WHERE r.alarm_id = a.alarm_id
                        AND r.raised_at > now() - make_interval(secs => $2)) AS raises
             FROM snmp_alarms a WHERE alarm_id = $1 AND cleared_at IS NULL FOR UPDATE",
        )
        .bind(alarm_id)
        .bind(interval(damping.window))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(ClearOutcome::NotRaised);
        };
        let flapping: bool = row.try_get("flapping")?;
        let raises: i64 = row.try_get("raises")?;
        if flapping || raises > i64::from(damping.raises) {
            sqlx::query(
                "UPDATE snmp_alarms SET flapping = true,
                        clear_pending_since = COALESCE(clear_pending_since, now())
                 WHERE alarm_id = $1 AND cleared_at IS NULL",
            )
            .bind(alarm_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(ClearOutcome::Held);
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE snmp_alarms SET cleared_at = now()
             WHERE alarm_id = $1 AND cleared_at IS NULL RETURNING {ALARM_COLUMNS}"
        )))
        .bind(alarm_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ClearOutcome::Cleared(Box::new(alarm_from_row(&row)?)))
    }

    async fn release_flapping_snmp_alarms(
        &self,
        quiet: Duration,
    ) -> anyhow::Result<Vec<SnmpAlarm>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE snmp_alarms SET cleared_at = now()
             WHERE cleared_at IS NULL AND clear_pending_since IS NOT NULL
               AND clear_pending_since < now() - make_interval(secs => $1)
             RETURNING {ALARM_COLUMNS}"
        )))
        .bind(interval(quiet))
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(alarm_from_row).collect()
    }

    async fn list_snmp_alarms(&self, active: bool, limit: u32) -> anyhow::Result<Vec<SnmpAlarm>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ALARM_COLUMNS} FROM snmp_alarms
             WHERE NOT $1 OR cleared_at IS NULL
             ORDER BY raised_at DESC, id DESC LIMIT $2"
        )))
        .bind(active)
        .bind(i64::from(limit))
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(alarm_from_row).collect()
    }

    async fn acknowledge_snmp_alarm(
        &self,
        id: i64,
        acknowledgement: Option<(&str, &str)>,
    ) -> anyhow::Result<bool> {
        let (by, note) = match acknowledgement {
            Some((by, note)) => (Some(by), note),
            None => (None, ""),
        };
        let done = sqlx::query(
            "UPDATE snmp_alarms
             SET acknowledged_at = CASE WHEN $2::text IS NULL THEN NULL ELSE now() END,
                 acknowledged_by = $2, acknowledged_note = $3
             WHERE id = $1 AND cleared_at IS NULL",
        )
        .bind(id)
        .bind(by)
        .bind(note)
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn prune_snmp_alarms(&self, older_than: Duration) -> anyhow::Result<u64> {
        let done = sqlx::query(
            "DELETE FROM snmp_alarms
             WHERE cleared_at IS NOT NULL AND cleared_at < now() - make_interval(secs => $1)",
        )
        .bind(interval(older_than))
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected())
    }

    async fn record_snmp_deliveries(&self, deliveries: &[SnmpDelivery]) -> anyhow::Result<()> {
        if deliveries.is_empty() {
            return Ok(());
        }
        let mut q = sqlx::QueryBuilder::new(
            "INSERT INTO snmp_deliveries (destination_id, at, trap, event_type, alarm_id,
                                          outcome, attempts, error, sender) ",
        );
        q.push_values(deliveries, |mut b, d| {
            b.push_bind(&d.destination_id)
                .push_bind(DateTime::<Utc>::from(d.at))
                .push_bind(&d.trap)
                .push_bind(&d.event_type)
                .push_bind(&d.alarm_id)
                .push_bind(&d.outcome)
                .push_bind(i32::try_from(d.attempts).unwrap_or(i32::MAX))
                .push_bind(&d.error)
                .push_bind(&d.sender);
        });
        q.build().execute(self.writes()).await?;
        Ok(())
    }

    async fn list_snmp_deliveries(
        &self,
        destination_id: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<SnmpDelivery>> {
        let rows = sqlx::query(
            "SELECT destination_id, at, trap, event_type, alarm_id, outcome, attempts, error,
                    sender
             FROM snmp_deliveries WHERE destination_id = $1 ORDER BY id DESC LIMIT $2",
        )
        .bind(destination_id)
        .bind(i64::from(limit))
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(delivery_from_row).collect()
    }

    async fn list_recent_snmp_deliveries(&self, limit: u32) -> anyhow::Result<Vec<SnmpDelivery>> {
        let rows = sqlx::query(
            "SELECT destination_id, at, trap, event_type, alarm_id, outcome, attempts, error,
                    sender
             FROM snmp_deliveries ORDER BY id DESC LIMIT $1",
        )
        .bind(i64::from(limit))
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(delivery_from_row).collect()
    }

    async fn prune_snmp_deliveries(&self, keep: u32) -> anyhow::Result<u64> {
        let done = sqlx::query(
            "DELETE FROM snmp_deliveries d USING (
                 SELECT id FROM (
                     SELECT id, row_number() OVER (PARTITION BY destination_id ORDER BY id DESC) AS n
                     FROM snmp_deliveries) ranked
                 WHERE n > $1) old
             WHERE d.id = old.id",
        )
        .bind(i64::from(keep))
        .execute(self.writes())
        .await?;
        Ok(done.rows_affected())
    }
}
