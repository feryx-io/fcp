//! The settings store (`docs/CONFIGURATION_IN_DATABASE.md` §2.4, migration
//! 185): a row per key and layer, a secret sealed in its own row, and the
//! history of every change.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::settings::{
    ConflictSeen, Layer, NewSettingsChange, NewSettingsImport, SettingAddress, SettingHistoryEntry,
    SettingValue, SettingsChange, SettingsConflict, SettingsImportRecord, SettingsStore,
    StoredSetting,
};
use sqlx::Row;

use crate::{datetime_to_system_time, PostgresStorage};

fn address(row: &sqlx::postgres::PgRow) -> anyhow::Result<SettingAddress> {
    let layer: String = row.try_get("layer")?;
    Ok(SettingAddress {
        layer: Layer::parse(&layer)
            .ok_or_else(|| anyhow::anyhow!("a setting's layer is {layer}"))?,
        target: row.try_get("target")?,
        service: row.try_get("service")?,
        key: row.try_get("key")?,
    })
}

impl PostgresStorage {
    /// A row's value: plain, a reference, or a secret opened or left sealed.
    async fn setting_value(
        &self,
        row: &sqlx::postgres::PgRow,
        open: bool,
    ) -> anyhow::Result<SettingValue> {
        if let Some(v) = row.try_get::<Option<serde_json::Value>, _>("value")? {
            return Ok(SettingValue::Value(v));
        }
        if let Some(r) = row.try_get::<Option<String>, _>("reference")? {
            return Ok(SettingValue::Reference(r));
        }
        if !open {
            return Ok(SettingValue::Sealed);
        }
        let opened = self
            .open_opt(row.try_get::<Option<String>, _>("sealed")?)
            .await?
            .unwrap_or_default();
        Ok(SettingValue::Secret(
            serde_json::from_str(&opened).unwrap_or(serde_json::Value::String(opened)),
        ))
    }

    async fn settings_changes_where(&self, ids: &[i64]) -> anyhow::Result<Vec<SettingsChange>> {
        let rows = sqlx::query(
            "SELECT change_id, layer, target, service, key, secret, old_set, new_set,
                    old_value, new_value, reverts, actor, request_id, at
               FROM settings_history WHERE change_id = ANY($1)
              ORDER BY change_id DESC, id",
        )
        .bind(ids)
        .fetch_all(self.writes())
        .await?;
        let mut changes: Vec<SettingsChange> = Vec::new();
        for row in rows {
            let id: i64 = row.try_get("change_id")?;
            let entry = SettingHistoryEntry {
                address: address(&row)?,
                secret: row.try_get("secret")?,
                old_set: row.try_get("old_set")?,
                new_set: row.try_get("new_set")?,
                old_value: row.try_get("old_value")?,
                new_value: row.try_get("new_value")?,
            };
            match changes.last_mut() {
                Some(c) if c.id == id => c.entries.push(entry),
                _ => changes.push(SettingsChange {
                    id,
                    actor: row.try_get("actor")?,
                    request_id: row.try_get("request_id")?,
                    reverts: row.try_get("reverts")?,
                    at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("at")?),
                    entries: vec![entry],
                }),
            }
        }
        Ok(changes)
    }
}

impl PostgresStorage {
    /// A change checked, and each secret sealed: sealing needs no
    /// connection, so it is done before the transaction.
    fn seal_change(&self, change: &NewSettingsChange) -> anyhow::Result<Vec<Option<String>>> {
        if change.writes.is_empty() {
            anyhow::bail!("a change needs at least one key");
        }
        for w in &change.writes {
            w.address.check().map_err(anyhow::Error::msg)?;
            if matches!(w.value, Some(SettingValue::Sealed)) {
                anyhow::bail!(
                    "{}: a sealed value cannot be written back",
                    w.address.label()
                );
            }
        }
        let mut sealed = Vec::with_capacity(change.writes.len());
        for w in &change.writes {
            sealed.push(match &w.value {
                Some(SettingValue::Secret(v)) => self.seal_opt(Some(&v.to_string()))?,
                _ => None,
            });
        }
        Ok(sealed)
    }
}

/// Write a change's rows and history in `tx` under a new version, which
/// is returned.
async fn write_change(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    change: &NewSettingsChange,
    sealed: Vec<Option<String>>,
) -> anyhow::Result<i64> {
    let id: i64 = sqlx::query_scalar("SELECT nextval('settings_version_seq')")
        .fetch_one(&mut **tx)
        .await?;
    for (w, sealed) in change.writes.iter().zip(sealed) {
        let a = &w.address;
        let before = sqlx::query(
            "SELECT value, sealed, reference FROM settings
              WHERE layer = $1 AND target = $2 AND service = $3 AND key = $4
              FOR UPDATE",
        )
        .bind(a.layer.as_str())
        .bind(&a.target)
        .bind(&a.service)
        .bind(&a.key)
        .fetch_optional(&mut **tx)
        .await?;
        let (old_set, old_secret, old_value) = match &before {
            None => (false, false, None),
            Some(row) => {
                let value: Option<serde_json::Value> = row.try_get("value")?;
                let secret = value.is_none();
                (true, secret, value)
            }
        };
        let new_secret = w.value.as_ref().is_some_and(SettingValue::is_secret);
        let secret = old_secret || new_secret;
        match &w.value {
            None => {
                sqlx::query(
                    "DELETE FROM settings
                      WHERE layer = $1 AND target = $2 AND service = $3 AND key = $4",
                )
                .bind(a.layer.as_str())
                .bind(&a.target)
                .bind(&a.service)
                .bind(&a.key)
                .execute(&mut **tx)
                .await?;
            }
            Some(value) => {
                let (plain, reference) = match value {
                    SettingValue::Value(v) => (Some(v.clone()), None),
                    SettingValue::Reference(r) => (None, Some(r.clone())),
                    _ => (None, None),
                };
                sqlx::query(
                    "INSERT INTO settings (layer, target, service, key, value, sealed,
                                           reference, version, updated_by, updated_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())
                     ON CONFLICT (layer, target, service, key) DO UPDATE SET
                         value = EXCLUDED.value, sealed = EXCLUDED.sealed,
                         reference = EXCLUDED.reference, version = EXCLUDED.version,
                         updated_by = EXCLUDED.updated_by, updated_at = now()",
                )
                .bind(a.layer.as_str())
                .bind(&a.target)
                .bind(&a.service)
                .bind(&a.key)
                .bind(plain)
                .bind(sealed)
                .bind(reference)
                .bind(id)
                .bind(&change.actor)
                .execute(&mut **tx)
                .await?;
            }
        }
        let new_value = match &w.value {
            Some(SettingValue::Value(v)) if !secret => Some(v.clone()),
            _ => None,
        };
        sqlx::query(
            "INSERT INTO settings_history (change_id, layer, target, service, key, secret,
                                           old_set, new_set, old_value, new_value,
                                           reverts, actor, request_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(id)
        .bind(a.layer.as_str())
        .bind(&a.target)
        .bind(&a.service)
        .bind(&a.key)
        .bind(secret)
        .bind(old_set)
        .bind(w.value.is_some())
        .bind(if secret { None } else { old_value })
        .bind(new_value)
        .bind(change.reverts)
        .bind(&change.actor)
        .bind(&change.request_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(id)
}

#[async_trait]
impl SettingsStore for PostgresStorage {
    async fn list_settings(&self, open_secrets: bool) -> anyhow::Result<Vec<StoredSetting>> {
        let rows = sqlx::query(
            "SELECT layer, target, service, key, value, sealed, reference, version,
                    updated_by, updated_at
               FROM settings ORDER BY service, key, layer, target",
        )
        .fetch_all(self.writes())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(StoredSetting {
                address: address(&row)?,
                value: self.setting_value(&row, open_secrets).await?,
                version: row.try_get("version")?,
                updated_by: row.try_get("updated_by")?,
                updated_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("updated_at")?),
            });
        }
        Ok(out)
    }

    async fn settings_version(&self) -> anyhow::Result<i64> {
        let v: Option<i64> = sqlx::query_scalar("SELECT MAX(change_id) FROM settings_history")
            .fetch_one(self.writes())
            .await?;
        Ok(v.unwrap_or(0))
    }

    async fn save_settings_change(
        &self,
        change: &NewSettingsChange,
    ) -> anyhow::Result<SettingsChange> {
        let sealed = self.seal_change(change)?;
        let mut tx = self.writes().begin().await?;
        let id = write_change(&mut tx, change, sealed).await?;
        tx.commit().await?;
        self.get_settings_change(id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("change {id} was not kept"))
    }

    async fn list_settings_changes(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> anyhow::Result<Vec<SettingsChange>> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT change_id FROM settings_history
              WHERE $1::BIGINT IS NULL OR change_id < $1
              ORDER BY change_id DESC LIMIT $2",
        )
        .bind(before)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(self.writes())
        .await?;
        self.settings_changes_where(&ids).await
    }

    async fn count_settings_changes(&self) -> anyhow::Result<u64> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT change_id) FROM settings_history")
            .fetch_one(self.writes())
            .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    async fn get_settings_change(&self, id: i64) -> anyhow::Result<Option<SettingsChange>> {
        Ok(self.settings_changes_where(&[id]).await?.into_iter().next())
    }

    async fn known_nodes(&self) -> anyhow::Result<Vec<(String, String)>> {
        let rows = sqlx::query(
            "SELECT id, kind FROM service_instances WHERE site_id = '' ORDER BY kind, id",
        )
        .fetch_all(self.writes())
        .await?;
        rows.iter()
            .map(|r| Ok((r.try_get("id")?, r.try_get("kind")?)))
            .collect()
    }

    async fn known_node(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<fcp_core::service_registry::ServiceInstance>> {
        let all =
            fcp_core::service_registry::ServiceInstanceStore::list_service_instances(self).await?;
        Ok(all.into_iter().find(|i| i.site_id.is_none() && i.id == id))
    }

    async fn save_settings_import(
        &self,
        import: &NewSettingsImport,
    ) -> anyhow::Result<Option<SettingsImportRecord>> {
        let sealed = match &import.change {
            Some(c) if !c.writes.is_empty() => Some(self.seal_change(c)?),
            _ => None,
        };
        let mut tx = self.writes().begin().await?;
        // The import's row first: a second import under the same `once`
        // name stops here, saving nothing.
        let import_id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO settings_imports (source, kind, node, once, actor, report)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (once) DO NOTHING
             RETURNING id",
        )
        .bind(&import.source)
        .bind(&import.kind)
        .bind(&import.node)
        .bind(&import.once)
        .bind(&import.actor)
        .bind(&import.report)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(import_id) = import_id else {
            tx.rollback().await?;
            return Ok(None);
        };
        let change_id = match (&import.change, sealed) {
            (Some(change), Some(sealed)) => {
                let id = write_change(&mut tx, change, sealed).await?;
                sqlx::query("UPDATE settings_imports SET change_id = $1 WHERE id = $2")
                    .bind(id)
                    .bind(import_id)
                    .execute(&mut *tx)
                    .await?;
                Some(id)
            }
            _ => None,
        };
        let mut conflicts = Vec::with_capacity(import.conflicts.len());
        for c in &import.conflicts {
            let a = &c.address;
            let mut seen = c.seen.clone();
            if c.secret {
                seen.value = None;
            }
            let seen = serde_json::to_value(vec![seen])?;
            // Added to the key's open conflict when there is one, unless
            // it already saw that value from that source.
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO settings_conflicts (layer, target, service, key, secret, kept,
                                                 seen, import_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (layer, target, service, key) WHERE status = 'open'
                 DO UPDATE SET
                     secret = settings_conflicts.secret OR EXCLUDED.secret,
                     kept = CASE WHEN settings_conflicts.secret OR EXCLUDED.secret
                                 THEN NULL ELSE settings_conflicts.kept END,
                     seen = CASE WHEN settings_conflicts.seen @> EXCLUDED.seen
                                 THEN settings_conflicts.seen
                                 ELSE settings_conflicts.seen || EXCLUDED.seen END
                 RETURNING id",
            )
            .bind(a.layer.as_str())
            .bind(&a.target)
            .bind(&a.service)
            .bind(&a.key)
            .bind(c.secret)
            .bind(if c.secret { None } else { c.kept.clone() })
            .bind(seen)
            .bind(import_id)
            .fetch_one(&mut *tx)
            .await?;
            conflicts.push(id);
        }
        tx.commit().await?;
        let change = match change_id {
            Some(id) => self.get_settings_change(id).await?,
            None => None,
        };
        Ok(Some(SettingsImportRecord {
            id: import_id,
            change,
            conflicts,
        }))
    }

    async fn settings_import_done(&self, once: &str) -> anyhow::Result<bool> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings_imports WHERE once = $1")
            .bind(once)
            .fetch_one(self.writes())
            .await?;
        Ok(n > 0)
    }

    async fn recorded_sip_realm(&self) -> anyhow::Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT realm FROM sip_hash_realm WHERE id")
                .fetch_optional(self.writes())
                .await?,
        )
    }

    async fn record_sip_realm(&self, realm: &str) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO sip_hash_realm (id, realm, recorded_at) VALUES (true, $1, now())
             ON CONFLICT (id) DO UPDATE SET realm = EXCLUDED.realm, recorded_at = now()",
        )
        .bind(realm)
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn list_settings_conflicts(
        &self,
        open_only: bool,
    ) -> anyhow::Result<Vec<SettingsConflict>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{CONFLICT_SELECT} WHERE (NOT $1 OR status = 'open') ORDER BY id DESC"
        )))
        .bind(open_only)
        .fetch_all(self.writes())
        .await?;
        rows.iter().map(conflict).collect()
    }

    async fn get_settings_conflict(&self, id: i64) -> anyhow::Result<Option<SettingsConflict>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{CONFLICT_SELECT} WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.writes())
        .await?;
        row.as_ref().map(conflict).transpose()
    }

    async fn settle_settings_conflict(
        &self,
        id: i64,
        actor: &str,
        resolution: &str,
        change_id: Option<i64>,
    ) -> anyhow::Result<Option<SettingsConflict>> {
        let done = sqlx::query(
            "UPDATE settings_conflicts
                SET status = 'settled', settled_at = now(), settled_by = $2,
                    resolution = $3, change_id = $4
              WHERE id = $1 AND status = 'open'",
        )
        .bind(id)
        .bind(actor)
        .bind(resolution)
        .bind(change_id)
        .execute(self.writes())
        .await?;
        if done.rows_affected() == 0 {
            return Ok(None);
        }
        self.get_settings_conflict(id).await
    }
}

const CONFLICT_SELECT: &str = "SELECT id, layer, target, service, key, secret, kept, seen,
        status, import_id, found_at, settled_at, settled_by, resolution, change_id
   FROM settings_conflicts";

fn conflict(row: &sqlx::postgres::PgRow) -> anyhow::Result<SettingsConflict> {
    let seen: serde_json::Value = row.try_get("seen")?;
    let status: String = row.try_get("status")?;
    Ok(SettingsConflict {
        id: row.try_get("id")?,
        address: address(row)?,
        secret: row.try_get("secret")?,
        kept: row.try_get("kept")?,
        seen: serde_json::from_value::<Vec<ConflictSeen>>(seen)?,
        open: status == "open",
        import_id: row.try_get("import_id")?,
        found_at: datetime_to_system_time(row.try_get::<DateTime<Utc>, _>("found_at")?),
        settled_at: row
            .try_get::<Option<DateTime<Utc>>, _>("settled_at")?
            .map(datetime_to_system_time),
        settled_by: row.try_get("settled_by")?,
        resolution: row.try_get("resolution")?,
        change_id: row.try_get("change_id")?,
    })
}
