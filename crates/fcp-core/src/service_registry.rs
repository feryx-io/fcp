//! The admin's record of every service it has seen (`docs/SERVICES.md`
//! §2, phase S2): a beacon lasts fifteen seconds, so a service that stops
//! would simply vanish; the record keeps it, says since when it is down,
//! and lets an operator forget one that was decommissioned.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// One service as last seen. `site_id` is none for the platform's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceInstance {
    pub id: String,
    pub site_id: Option<String>,
    pub kind: String,
    pub host: String,
    pub version: String,
    pub first_seen: SystemTime,
    pub last_seen: SystemTime,
    /// Its beacon was there at the last look.
    pub up: bool,
    /// When it went down; none while up.
    pub down_since: Option<SystemTime>,
    /// Its last beacon said `stopping`: shut down on purpose.
    pub stopped: bool,
    /// Its last beacon as written (the `ServiceRecord`), for the page.
    pub last: serde_json::Value,
}

/// What was told of one thing judged against a threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdNotice {
    /// `high`, or a certificate's `warning`, `major` or `expired`.
    pub level: String,
    /// What the raise said, so its clear can say the same thing (the
    /// service's kind and host, a certificate's subject).
    pub detail: serde_json::Value,
}

/// Where the records are kept.
#[async_trait]
pub trait ServiceInstanceStore: Send + Sync {
    /// Every record, the platform's and every site's.
    async fn list_service_instances(&self) -> anyhow::Result<Vec<ServiceInstance>>;

    /// Write a record, replacing the one with its site and id.
    async fn put_service_instance(&self, instance: &ServiceInstance) -> anyhow::Result<()>;

    /// Forget one; whether it was there.
    async fn delete_service_instance(
        &self,
        site_id: Option<&str>,
        id: &str,
    ) -> anyhow::Result<bool>;

    /// Forget every record down since before `before`; how many.
    async fn forget_service_instances_down_before(&self, before: SystemTime)
        -> anyhow::Result<u64>;

    /// The platform's storage levels (`docs/STORAGE_MONITORING.md` T1);
    /// the defaults where none are kept.
    async fn storage_levels(&self) -> anyhow::Result<crate::service_health::StorageLevels> {
        Ok(Default::default())
    }
    async fn put_storage_levels(
        &self,
        _levels: &crate::service_health::StorageLevels,
    ) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no storage levels")
    }
    /// The level last told for one disk (`<site>/<host>/<device>`).
    async fn storage_noticed(
        &self,
        _disk: &str,
    ) -> anyhow::Result<Option<crate::service_health::DiskLevel>> {
        Ok(None)
    }
    async fn note_storage(
        &self,
        _disk: &str,
        _level: crate::service_health::DiskLevel,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// What was last told of each thing the admin judges against a
    /// threshold (`docs/SNMP.md` §2.4), by key: its level and what it said.
    async fn threshold_notices(
        &self,
    ) -> anyhow::Result<std::collections::BTreeMap<String, ThresholdNotice>> {
        Ok(Default::default())
    }
    /// Keep what was told of one thing; `None` when it is normal again.
    async fn note_threshold(
        &self,
        _key: &str,
        _notice: Option<&ThresholdNotice>,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// The platform's live registrations now (`docs/SNMP.md` §2.4); `None`
    /// where this store cannot tell.
    async fn registrations_now(&self) -> anyhow::Result<Option<u64>> {
        Ok(None)
    }
    /// Each trunk's calls that started since `since`, of those with at least
    /// `min_calls`.
    async fn trunk_outcomes(
        &self,
        _since: SystemTime,
        _min_calls: u64,
    ) -> anyhow::Result<Vec<crate::service_health::TrunkOutcome>> {
        Ok(Vec::new())
    }

    /// The database's size and its `largest` tables now (T2); `None` where
    /// this store cannot tell.
    async fn database_size(
        &self,
        _largest: usize,
    ) -> anyhow::Result<Option<crate::service_health::DatabaseSize>> {
        Ok(None)
    }
    /// Keep a sample, and forget those before `forget_before` (unix s).
    async fn record_database_size(
        &self,
        _sample: &crate::service_health::DatabaseSize,
        _forget_before: u64,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// The samples since `since` (unix s), oldest first, sizes only.
    async fn database_sizes_since(&self, _since: u64) -> anyhow::Result<Vec<(u64, u64)>> {
        Ok(Vec::new())
    }
}
