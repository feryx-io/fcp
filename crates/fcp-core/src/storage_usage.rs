//! Each tenant's storage by kind (`docs/STORAGE_MONITORING.md` T3), counted
//! from the rows that name files: what each holds, how many, and how many
//! of their sizes are not known yet (never counted as nothing).

use serde::{Deserialize, Serialize};

/// The kinds of file a tenant keeps.
pub const KINDS: [&str; 6] = [
    "recordings",
    "voicemail",
    "conference_recordings",
    "prompts",
    "captures",
    "exports",
];

/// One tenant's files of one kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct KindUsage {
    pub tenant_id: String,
    pub kind: String,
    pub bytes: u64,
    pub files: u64,
    /// Files whose size no node has told yet.
    pub unknown_files: u64,
}

/// A file whose row has no size yet, for whoever can see it to fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsized {
    /// `call_recordings` or `voicemail_greetings`.
    pub table: &'static str,
    pub id: String,
    pub path: String,
}

#[async_trait::async_trait]
pub trait StorageUsageStore: Send + Sync {
    /// Every tenant's usage by kind, counted now from the rows.
    async fn measure_tenant_storage(&self) -> anyhow::Result<Vec<KindUsage>>;
    /// Keep a day's usage (the latest of the day wins); forget days before
    /// `forget_before` (unix s).
    async fn put_tenant_storage(
        &self,
        rows: &[KindUsage],
        forget_before: u64,
    ) -> anyhow::Result<()>;
    /// The latest usage, every tenant's or one's.
    async fn tenant_storage(&self, tenant: Option<&str>) -> anyhow::Result<Vec<KindUsage>>;
    /// One tenant's daily totals since `since` (unix s): (day, bytes).
    async fn tenant_storage_history(
        &self,
        tenant: &str,
        since: u64,
    ) -> anyhow::Result<Vec<(u64, u64)>>;
    /// Files without a size, optionally only those `node` holds.
    async fn unsized_files(&self, node: Option<&str>, limit: usize)
        -> anyhow::Result<Vec<Unsized>>;
    /// The size of one, once someone could see it.
    async fn set_file_size(&self, table: &str, id: &str, bytes: u64) -> anyhow::Result<()>;

    /// The database's size and largest tables (T5: a site's link sends
    /// its own up); `None` where the store cannot tell.
    async fn database_size(
        &self,
        _largest: usize,
    ) -> anyhow::Result<Option<crate::service_health::DatabaseSize>> {
        Ok(None)
    }
}

/// Fill the sizes of the files this process can see; how many.
pub async fn fill_sizes(
    store: &dyn StorageUsageStore,
    node: Option<&str>,
    limit: usize,
) -> anyhow::Result<usize> {
    let mut filled = 0;
    for f in store.unsized_files(node, limit).await? {
        if let Ok(meta) = tokio::fs::metadata(&f.path).await {
            store.set_file_size(f.table, &f.id, meta.len()).await?;
            filled += 1;
        }
    }
    Ok(filled)
}
