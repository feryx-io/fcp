//! Settings delivered to nodes (`docs/CONFIGURATION_IN_DATABASE.md` §2.5,
//! §2.7, C3a).
//!
//! Two routes on the admin, outside the API (`/internal/v1/...`), for
//! nodes rather than people, behind `[settings] node_token`:
//! - `GET /internal/v1/settings?node=&service=&since=`: what the store
//!   resolves to for the node (the platform's values of its kind's platform
//!   keys, then the kind's, then the node's), with the secrets its kind
//!   reads opened and no other, the version, each key's source, and whether
//!   the node's file was imported. `304` when `since` is the version.
//! - `POST /internal/v1/settings/import`: the node's own file, imported once
//!   per node by §2.7's rules (`settings_import::ImportSource::NodeFile`).
//!
//! The store's version is told to every node through Redis
//! (`fcp:settings:version`) by [`SettingsHub`] whenever a change is saved;
//! each node's beacon reads it on its tick.

use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::settings::{announce, catalog, internal, rows_of, settings_store};
use crate::v1::settings_import::{
    node_file_once, run_import, ImportOptions, ImportSource, SettingsImportView,
};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use fcp_settings::delivery::{Delivery, ImportAnswer, ImportRequest};
use fcp_settings::store;
use serde::Deserialize;

/// Where the store's version reaches every node: the admin's Redis.
#[async_trait::async_trait]
pub trait SettingsHub: Send + Sync {
    async fn publish_version(&self, version: i64) -> Result<(), String>;

    /// Ask a node to drain and restart (C3b): hold its kind as restarting
    /// and leave the node the request its beacon takes. `Ok(Err(node))`
    /// when a node of the kind (`node`) is restarting already.
    async fn request_restart(&self, ask: &RestartAsk) -> Result<Result<(), String>, String> {
        let _ = ask;
        Err("this admin cannot ask nodes to restart".into())
    }
}

/// A request to drain and restart one node (C3b).
#[derive(Debug, Clone)]
pub struct RestartAsk {
    pub node: String,
    /// Its kind as its beacon names it (`call_manager`): one node of a kind
    /// at a time.
    pub kind: String,
    /// When the process asked had started, so the new one is told apart.
    pub started_at: u64,
    pub by: String,
    /// Unix seconds.
    pub at: u64,
}

/// Tell every node the store's version now, when there is a Redis to tell
/// them through.
pub async fn tell_nodes(state: &ApiState) {
    let Some(hub) = &state.settings_hub else {
        return;
    };
    let Ok(store) = settings_store(state) else {
        return;
    };
    match store.settings_version().await {
        Ok(version) => {
            if let Err(e) = hub.publish_version(version).await {
                tracing::warn!(error = %e, "Settings: the version could not be told to the nodes");
            }
        }
        Err(e) => tracing::warn!(error = %e, "Settings: the store's version could not be read"),
    }
}

/// A node's token, as `[settings] node_token` has it: 404 when this admin
/// delivers no settings, 401 for another.
fn check_node(state: &ApiState, headers: &HeaderMap) -> Result<(), ApiError> {
    let expected = state
        .settings_node_token
        .as_deref()
        .ok_or_else(|| ApiError::NotFound("This admin delivers no settings".into()))?;
    let given = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if given.is_empty() || !fcp_core::secret::constant_time_eq(given, expected) {
        return Err(ApiError::Unauthorized("Not a node's settings token".into()));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct FetchQuery {
    pub node: String,
    pub service: String,
    #[serde(default)]
    pub since: Option<i64>,
}

/// GET /internal/v1/settings — a node's resolved settings.
pub async fn fetch(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(q): Query<FetchQuery>,
) -> Result<Response, ApiError> {
    check_node(&state, &headers)?;
    if q.node.trim().is_empty() {
        return Err(ApiError::BadRequest("A node is named".into()));
    }
    let catalog = catalog()?;
    let (service, keys) = catalog
        .service(&q.service)
        .ok_or_else(|| ApiError::NotFound(format!("{} is not a service", q.service)))?;
    let store_ = settings_store(&state)?;
    // The version first: a change saved while the rows are read is seen
    // again at the next fetch, never missed.
    let version = store_.settings_version().await.map_err(internal)?;
    if q.since == Some(version) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    // Only this kind's keys are resolved, so only the secrets it reads
    // leave the admin.
    let stored = store_.list_settings(true).await.map_err(internal)?;
    let resolved = store::resolve(service, keys, &rows_of(&stored), Some(&q.node));
    let imported = store_
        .settings_import_done(&node_file_once(service.kind, &q.node))
        .await
        .map_err(internal)?;
    Ok(Json(Delivery {
        version,
        kind: service.kind.to_string(),
        node: q.node,
        config: resolved.config,
        sources: resolved.sources,
        imported,
    })
    .into_response())
}

fn answer(view: &SettingsImportView) -> ImportAnswer {
    ImportAnswer {
        imported: true,
        already: view.already_imported,
        written: view
            .writes
            .iter()
            .map(|w| format!("{} {}", w.layer.as_str(), w.key))
            .collect(),
        skipped: view
            .skipped
            .iter()
            .map(|s| format!("{}: {}", s.key, s.why))
            .collect(),
        conflicts: view.conflicts.iter().map(|c| c.key.clone()).collect(),
    }
}

/// POST /internal/v1/settings/import — a node's own file, once.
pub async fn import(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(input): Json<ImportRequest>,
) -> Result<Json<ImportAnswer>, ApiError> {
    check_node(&state, &headers)?;
    if input.node.trim().is_empty() {
        return Err(ApiError::BadRequest("A node is named".into()));
    }
    let store_ = settings_store(&state)?;
    let outcome = run_import(
        store_.as_ref(),
        None,
        ImportSource::NodeFile {
            text: &input.toml,
            kind: &input.service,
            node: &input.node,
        },
        &ImportOptions {
            dry_run: false,
            confirm_lifelines: false,
            // What a service would refuse is left out and named, rather
            // than holding the node's whole file back.
            strict: false,
            actor: format!("node {}", input.node),
            request_id: crate::v1::settings::request_id(&headers),
        },
    )
    .await?;
    if let Some(change) = &outcome.change {
        announce(&state, change, &outcome.view.restart, None).await;
    }
    Ok(Json(answer(&outcome.view)))
}
