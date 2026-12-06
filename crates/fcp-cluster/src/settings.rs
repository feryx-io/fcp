//! The settings store's version on Redis
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C3a).
//!
//! The admin writes the store's version to `fcp:settings:version` whenever
//! a change is saved (and checks it every few seconds, so a change made
//! while it was away, or by another admin, is told too). Every process's
//! [`crate::ServiceBeacon`] reads it on its tick and hands it to the
//! process's settings client ([`SettingsBeacon`]), which fetches its
//! settings from the admin when it moved. The beacon reports back what the
//! client applied.

use fcp_core::service_health::SettingsStatus;
use fcp_storage_redis::RedisStorage;

/// The key (under the Redis prefix) the store's version is kept at.
pub const VERSION_KEY: &str = "settings:version";

/// What a beacon asks of a process's settings client on each tick.
pub trait SettingsBeacon: Send + Sync {
    /// The version on Redis this tick (`None`: not written yet, or not
    /// read). A client fetches when it moved.
    fn version_seen(&self, version: Option<i64>);
    /// What the process runs on, for its beacon record.
    fn status(&self) -> Option<SettingsStatus>;
}

/// Write the store's version for every node to see.
pub async fn write_version(storage: &RedisStorage, version: i64) -> Result<(), String> {
    let mut conn = storage.connection();
    redis::cmd("SET")
        .arg(storage.key(VERSION_KEY))
        .arg(version)
        .query_async::<()>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

/// The store's version as last written; `None` when it never was.
pub async fn read_version(storage: &RedisStorage) -> Result<Option<i64>, String> {
    let mut conn = storage.connection();
    redis::cmd("GET")
        .arg(storage.key(VERSION_KEY))
        .query_async::<Option<i64>>(&mut conn)
        .await
        .map_err(|e| e.to_string())
}
