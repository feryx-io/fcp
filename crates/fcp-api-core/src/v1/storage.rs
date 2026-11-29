//! Each tenant's storage by kind (`docs/STORAGE_MONITORING.md` T3): the
//! platform's view of every tenant, a tenant's of its own with its history,
//! and the hourly count that keeps them, filling the sizes of files this
//! admin can see on the way.

use crate::auth::{AuthIdentity, TenantContext};
use crate::error::ApiError;
use crate::page::{Page, PageQuery};
use crate::state::ApiState;
use axum::extract::{Query, State};
use axum::{Extension, Json};
use fcp_core::storage_usage::{KindUsage, StorageUsageStore, KINDS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

/// How long daily usage is kept.
const KEEP_DAYS: u64 = 90;

fn store(state: &ApiState) -> Result<&Arc<dyn StorageUsageStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.storage_usage_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Storage usage is not kept here".into()))
}

/// One kind of a tenant's files.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct KindView {
    pub bytes: u64,
    pub files: u64,
    /// Files whose size is not known yet; never counted as nothing.
    pub unknown_files: u64,
}

/// A tenant's storage, by kind.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TenantStorageView {
    pub tenant_id: String,
    pub total_bytes: u64,
    /// By kind: recordings, voicemail, conference_recordings, prompts,
    /// captures, exports.
    pub kinds: BTreeMap<String, KindView>,
}

fn views(rows: Vec<KindUsage>) -> Vec<TenantStorageView> {
    let mut by: BTreeMap<String, TenantStorageView> = BTreeMap::new();
    for r in rows {
        let v = by
            .entry(r.tenant_id.clone())
            .or_insert_with(|| TenantStorageView {
                tenant_id: r.tenant_id.clone(),
                total_bytes: 0,
                kinds: KINDS
                    .iter()
                    .map(|k| {
                        (
                            k.to_string(),
                            KindView {
                                bytes: 0,
                                files: 0,
                                unknown_files: 0,
                            },
                        )
                    })
                    .collect(),
            });
        v.total_bytes += r.bytes;
        v.kinds.insert(
            r.kind,
            KindView {
                bytes: r.bytes,
                files: r.files,
                unknown_files: r.unknown_files,
            },
        );
    }
    by.into_values().collect()
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TenantsQuery {
    /// `total` (largest first, the default) or `tenant`.
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

/// GET /system/storage/tenants — every tenant's storage by kind, as last
/// counted (hourly). Platform administrators.
#[utoipa::path(
    get,
    path = "/api/v1/system/storage/tenants",
    tag = "storage",
    operation_id = "storage_tenants",
    params(TenantsQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<TenantStorageView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn tenants(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<TenantsQuery>,
) -> Result<Json<Page<TenantStorageView>>, ApiError> {
    if !identity.is_platform_admin() {
        return Err(ApiError::Forbidden("Platform admin access required".into()));
    }
    let mut list = views(
        store(&state)?
            .tenant_storage(None)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?,
    );
    let by_total = q.sort.as_deref() != Some("tenant");
    let page = PageQuery {
        limit: q.limit,
        cursor: q.cursor,
    };
    if by_total {
        list.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then(a.tenant_id.cmp(&b.tenant_id))
        });
        // Largest first: the key orders by inverted total, then tenant.
        crate::page::paginate(list, &page, crate::page::Order::Ascending, |v| {
            format!("{:020}/{}", u64::MAX - v.total_bytes, v.tenant_id)
        })
        .map(Json)
    } else {
        crate::page::paginate(list, &page, crate::page::Order::Ascending, |v| {
            v.tenant_id.clone()
        })
        .map(Json)
    }
}

/// A tenant's own storage and its daily history.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct OwnStorageView {
    pub total_bytes: u64,
    pub kinds: BTreeMap<String, KindView>,
    /// Daily totals over the last 90 days, oldest first.
    pub history: Vec<StorageDay>,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StorageDay {
    /// The day's start, RFC 3339.
    pub day: String,
    pub bytes: u64,
}

/// GET /storage — the tenant's own storage by kind, with its history.
#[utoipa::path(
    get,
    path = "/api/v1/storage",
    tag = "storage",
    operation_id = "storage_own",
    responses(
        (status = 200, description = "OK", body = OwnStorageView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn own(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: TenantContext,
) -> Result<Json<OwnStorageView>, ApiError> {
    crate::auth::check_permission(
        &identity,
        fcp_core::permissions::Permission::StorageRead,
        state.deployment_mode,
    )?;
    let store = store(&state)?;
    let tenant = tenant.0.to_string();
    let internal = |e: anyhow::Error| ApiError::Internal(e.to_string());
    let rows = store
        .tenant_storage(Some(&tenant))
        .await
        .map_err(internal)?;
    let view = views(rows).into_iter().next();
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(KEEP_DAYS * 86_400);
    let history = store
        .tenant_storage_history(&tenant, since)
        .await
        .map_err(internal)?
        .into_iter()
        .map(|(day, bytes)| StorageDay {
            day: crate::time::format_system_time(UNIX_EPOCH + Duration::from_secs(day)),
            bytes,
        })
        .collect();
    Ok(Json(match view {
        Some(v) => OwnStorageView {
            total_bytes: v.total_bytes,
            kinds: v.kinds,
            history,
        },
        None => OwnStorageView {
            total_bytes: 0,
            kinds: views(vec![KindUsage {
                tenant_id: tenant,
                kind: "recordings".into(),
                bytes: 0,
                files: 0,
                unknown_files: 0,
            }])
            .remove(0)
            .kinds,
            history,
        },
    }))
}

/// Count every tenant's storage now: fill the sizes this admin can see,
/// then keep the day's usage. Returns the rows kept.
pub async fn count(state: &ApiState) -> Result<usize, ApiError> {
    let store = store(state)?;
    let internal = |e: anyhow::Error| ApiError::Internal(e.to_string());
    let filled = fcp_core::storage_usage::fill_sizes(store.as_ref(), None, 1000)
        .await
        .map_err(internal)?;
    if filled > 0 {
        info!(
            filled,
            "Storage: file sizes filled from the files this admin can see"
        );
    }
    let rows = store.measure_tenant_storage().await.map_err(internal)?;
    let forget = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(KEEP_DAYS * 86_400);
    store
        .put_tenant_storage(&rows, forget)
        .await
        .map_err(internal)?;
    Ok(rows.len())
}

/// Count hourly, from the admin's start.
pub fn spawn_count(state: ApiState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            if let Err(e) = count(&state).await {
                warn!(error = ?e, "Storage: tenants' usage not counted this hour");
            }
        }
    });
}
