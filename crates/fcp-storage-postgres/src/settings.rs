//! The settings store (`docs/CONFIGURATION_IN_DATABASE.md` §2.4, migration
//! 185): a row per key and layer, a secret sealed in its own row, and the
//! history of every change.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::settings::{
    Layer, NewSettingsChange, SettingAddress, SettingHistoryEntry, SettingValue, SettingsChange,
    SettingsStore, StoredSetting,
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
        // Sealed before the transaction: sealing needs no connection.
        let mut sealed = Vec::with_capacity(change.writes.len());
        for w in &change.writes {
            sealed.push(match &w.value {
                Some(SettingValue::Secret(v)) => self.seal_opt(Some(&v.to_string()))?,
                _ => None,
            });
        }
        let mut tx = self.writes().begin().await?;
        let id: i64 = sqlx::query_scalar("SELECT nextval('settings_version_seq')")
            .fetch_one(&mut *tx)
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
            .fetch_optional(&mut *tx)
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
                    .execute(&mut *tx)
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
                    .execute(&mut *tx)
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
            .execute(&mut *tx)
            .await?;
        }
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
}
