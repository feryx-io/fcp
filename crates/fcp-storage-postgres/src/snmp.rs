//! SNMP destinations (`docs/SNMP.md` §2.6, migration 200).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::snmp::{
    SnmpAuth, SnmpDestination, SnmpFilter, SnmpNotify, SnmpPrivacy, SnmpStore, SnmpUser,
    SnmpVersion, StoredDestination,
};
use sqlx::postgres::PgRow;
use sqlx::Row;

use crate::PostgresStorage;

const COLUMNS: &str = "id, name, host, port, version, community, user_name, auth, auth_password,
     privacy, privacy_password, notify, timeout_ms, retries, filter, rate_per_sec, burst,
     enabled, created_at, updated_by, updated_at";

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
                  burst, enabled, updated_by, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, $18, $19, now())
             ON CONFLICT (id) DO UPDATE SET
                 name = EXCLUDED.name, host = EXCLUDED.host, port = EXCLUDED.port,
                 version = EXCLUDED.version, community = EXCLUDED.community,
                 user_name = EXCLUDED.user_name, auth = EXCLUDED.auth,
                 auth_password = EXCLUDED.auth_password, privacy = EXCLUDED.privacy,
                 privacy_password = EXCLUDED.privacy_password, notify = EXCLUDED.notify,
                 timeout_ms = EXCLUDED.timeout_ms, retries = EXCLUDED.retries,
                 filter = EXCLUDED.filter, rate_per_sec = EXCLUDED.rate_per_sec,
                 burst = EXCLUDED.burst, enabled = EXCLUDED.enabled,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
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
        .execute(self.writes())
        .await?;
        Ok(())
    }

    async fn delete_snmp_destination(&self, id: &str) -> anyhow::Result<bool> {
        let done = sqlx::query("DELETE FROM snmp_destinations WHERE id = $1 AND site_id IS NULL")
            .bind(id)
            .execute(self.writes())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
