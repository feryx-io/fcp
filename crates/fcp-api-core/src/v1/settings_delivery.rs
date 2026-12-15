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
//! - `GET /internal/v1/emergency-numbers`: every tenant's emergency number
//!   lists together with the platform's defaults, for the WebRTC gateway,
//!   which serves every tenant and has no database (C9f2).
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
use fcp_core::settings::SettingsStore;
use fcp_core::snmp::DeliveredDestinations;
use fcp_settings::client::{FetchError, Source};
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

    /// Ask a node to send a test trap and wait for what it did
    /// (`docs/SNMP.md` N3b).
    async fn snmp_test(
        &self,
        ask: &SnmpTestAsk,
    ) -> Result<crate::v1::snmp::SnmpTestResult, String> {
        let _ = ask;
        Err("this admin cannot ask nodes to send a test trap".into())
    }
}

/// A test trap asked of one node.
#[derive(Debug, Clone)]
pub struct SnmpTestAsk {
    pub node: String,
    /// The id its answer is left under.
    pub request: String,
    pub destination: String,
    pub by: String,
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
    let store_ = settings_store(&state)?;
    match delivery_for(store_.as_ref(), &q.node, &q.service, q.since).await? {
        Some(d) => Ok(Json(d).into_response()),
        None => Ok(StatusCode::NOT_MODIFIED.into_response()),
    }
}

/// What the store resolves to for `node` of `kind`; none when `since` is
/// still the version. The same for a node over HTTP and the admin itself
/// ([`StoreSource`]).
pub async fn delivery_for(
    store_: &dyn SettingsStore,
    node: &str,
    kind: &str,
    since: Option<i64>,
) -> Result<Option<Delivery>, ApiError> {
    if node.trim().is_empty() {
        return Err(ApiError::BadRequest("A node is named".into()));
    }
    let catalog = catalog()?;
    let (service, keys) = catalog
        .service(kind)
        .ok_or_else(|| ApiError::NotFound(format!("{kind} is not a service")))?;
    // The version first: a change saved while the rows are read is seen
    // again at the next fetch, never missed.
    let version = store_.settings_version().await.map_err(internal)?;
    if since == Some(version) {
        return Ok(None);
    }
    // Only this kind's keys are resolved, so only the secrets it reads
    // leave the admin.
    let stored = store_.list_settings(true).await.map_err(internal)?;
    let resolved = store::resolve(service, keys, &rows_of(&stored), Some(node));
    let imported = store_
        .settings_import_done(&node_file_once(service.kind, node))
        .await
        .map_err(internal)?;
    let mut moved = Vec::new();
    for m in fcp_settings::content::moved_for(service.kind) {
        if store_
            .settings_import_done(&fcp_settings::content::once(service.kind, node, m.key))
            .await
            .map_err(internal)?
        {
            moved.push(m.key.to_string());
        }
    }
    let mut promoted = Vec::new();
    for since in fcp_settings::promoted::releases_for(service.kind) {
        if store_
            .settings_import_done(&fcp_settings::promoted::once(service.kind, node, since))
            .await
            .map_err(internal)?
        {
            promoted.push(since.to_string());
        }
    }
    Ok(Some(Delivery {
        version,
        kind: service.kind.to_string(),
        node: node.to_string(),
        config: resolved.config,
        sources: resolved.sources,
        imported,
        moved,
        promoted,
    }))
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
        moved: Vec::new(),
    }
}

/// GET /internal/v1/emergency-numbers — every tenant's emergency numbers,
/// test numbers and dial prefixes together, with the platform's defaults
/// (`docs/CONFIGURATION_IN_DATABASE.md` C9f2).
pub async fn emergency_numbers(
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Result<Json<fcp_core::e911::EmergencyNumberLists>, ApiError> {
    check_node(&state, &headers)?;
    let store = state
        .storage
        .as_ref()
        .and_then(|s| s.emergency_store())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable("Emergency configurations are not kept here".into())
        })?;
    let lists = store
        .list_emergency_number_lists()
        .await
        .map_err(|e| ApiError::Internal(format!("emergency configurations: {e}")))?;
    Ok(Json(fcp_core::e911::EmergencyNumberLists::of_every_tenant(
        lists.iter().map(|(_, l)| l),
    )))
}

/// POST /internal/v1/settings/import — a node's own file, once.
pub async fn import(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(input): Json<ImportRequest>,
) -> Result<Json<ImportAnswer>, ApiError> {
    check_node(&state, &headers)?;
    let store_ = settings_store(&state)?;
    let request_id = crate::v1::settings::request_id(&headers);
    // The records first (C9): a move is once per node and group and
    // idempotent, so a settings import that fails after it is made again
    // safely, and the node never runs on settings that drop records the
    // table does not hold yet.
    let moved =
        crate::v1::content_import::move_node_content(&state, store_.as_ref(), &input).await?;
    let outcome = import_node_file(store_.as_ref(), &input, request_id.clone()).await?;
    if let Some(change) = &outcome.change {
        announce(&state, change, &outcome.view.restart, None).await;
    }
    let mut answer = answer(&outcome.view);
    answer.moved = moved;
    for promoted in import_promoted(store_.as_ref(), &input, request_id).await? {
        if let Some(change) = &promoted.change {
            announce(&state, change, &promoted.view.restart, None).await;
        }
        add_to(&mut answer, &promoted.view);
    }
    Ok(Json(answer))
}

/// The keys promoted to the store since the node's file was imported
/// ([`fcp_settings::promoted`]), from its file, each release once. A node
/// importing for the first time takes them with its whole file, and each
/// release is then recorded as taken with nothing left to write.
pub async fn import_promoted(
    store_: &dyn SettingsStore,
    input: &ImportRequest,
    request_id: Option<String>,
) -> Result<Vec<crate::v1::settings_import::ImportOutcome>, ApiError> {
    let mut out = Vec::new();
    for since in fcp_settings::promoted::releases_for(&input.service) {
        out.push(
            run_import(
                store_,
                ImportSource::Promoted {
                    text: &input.toml,
                    kind: &input.service,
                    node: &input.node,
                    since,
                },
                &ImportOptions {
                    dry_run: false,
                    confirm_lifelines: true,
                    strict: false,
                    actor: format!("node {}", input.node),
                    request_id: request_id.clone(),
                },
            )
            .await?,
        );
    }
    Ok(out)
}

/// A promoted keys' import's writes, skips and conflicts, added to the
/// node's answer.
fn add_to(answer: &mut ImportAnswer, view: &SettingsImportView) {
    let more = self::answer(view);
    answer.written.extend(more.written);
    answer.skipped.extend(more.skipped);
    answer.conflicts.extend(more.conflicts);
}

/// A node's own file imported once by §2.7's rules
/// (`settings_import::ImportSource::NodeFile`). The lifelines a file
/// carries (§2.8) are written with it: the admin's own file holds the ones
/// it is running with, and the events server's the signing keys it shares
/// with the admin (§2.10), which an admin takes only at its restart. A
/// value already there stands, and a different one is a conflict.
pub async fn import_node_file(
    store_: &dyn SettingsStore,
    input: &ImportRequest,
    request_id: Option<String>,
) -> Result<crate::v1::settings_import::ImportOutcome, ApiError> {
    if input.node.trim().is_empty() {
        return Err(ApiError::BadRequest("A node is named".into()));
    }
    run_import(
        store_,
        ImportSource::NodeFile {
            text: &input.toml,
            kind: &input.service,
            node: &input.node,
        },
        &ImportOptions {
            dry_run: false,
            confirm_lifelines: true,
            // What a service would refuse is left out and named, rather
            // than holding the node's whole file back.
            strict: false,
            actor: format!("node {}", input.node),
            request_id,
        },
    )
    .await
}

/// The admin's own settings, from its store
/// (`docs/CONFIGURATION_IN_DATABASE.md` C8b): the same delivery and import
/// as a node's over HTTP, without the HTTP.
pub struct StoreSource {
    pub store: std::sync::Arc<dyn SettingsStore>,
    /// Where the SNMP destinations its own traps go to are kept.
    pub snmp: Option<std::sync::Arc<dyn fcp_core::snmp::SnmpStore>>,
}

fn source_error(e: ApiError) -> FetchError {
    match e {
        ApiError::Internal(m) | ApiError::ServiceUnavailable(m) => FetchError::Unreachable(m),
        other => FetchError::Refused(other.message().to_string()),
    }
}

#[async_trait::async_trait]
impl Source for StoreSource {
    async fn import(&self, request: ImportRequest) -> Result<ImportAnswer, FetchError> {
        let outcome = import_node_file(self.store.as_ref(), &request, None)
            .await
            .map_err(source_error)?;
        let mut answer = answer(&outcome.view);
        for promoted in import_promoted(self.store.as_ref(), &request, None)
            .await
            .map_err(source_error)?
        {
            add_to(&mut answer, &promoted.view);
        }
        Ok(answer)
    }

    async fn fetch(
        &self,
        node: &str,
        kind: &str,
        since: Option<i64>,
    ) -> Result<Option<Delivery>, FetchError> {
        delivery_for(self.store.as_ref(), node, kind, since)
            .await
            .map_err(source_error)
    }

    fn unreachable_hint(&self) -> String {
        "the settings store (this admin's database)".into()
    }

    async fn snmp_destinations(
        &self,
        _node: &str,
        since: Option<&str>,
    ) -> Result<Option<DeliveredDestinations>, FetchError> {
        let Some(store) = &self.snmp else {
            return Err(FetchError::Refused(
                "no SNMP destinations are kept here".into(),
            ));
        };
        let delivered = delivered_destinations(store.as_ref())
            .await
            .map_err(source_error)?;
        Ok((since != Some(delivered.version.as_str())).then_some(delivered))
    }
}

/// Every SNMP destination as nodes take it: secrets opened, by id, with
/// its version (`docs/SNMP.md` §2.9, N3).
pub async fn delivered_destinations(
    store: &dyn fcp_core::snmp::SnmpStore,
) -> Result<DeliveredDestinations, ApiError> {
    let kept = store.list_snmp_destinations().await.map_err(internal)?;
    Ok(DeliveredDestinations::of(
        kept.into_iter().map(|k| k.destination).collect(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct SnmpQuery {
    /// The node asking, for the log.
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
}

/// GET /internal/v1/snmp/destinations — the destinations a node sends its
/// own traps to, by the node's settings token; `304` while `since` is
/// still their version.
pub async fn snmp_destinations(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(q): Query<SnmpQuery>,
) -> Result<Response, ApiError> {
    check_node(&state, &headers)?;
    let store = state
        .storage
        .as_ref()
        .and_then(|s| s.snmp_store())
        .ok_or_else(|| ApiError::NotFound("SNMP destinations are not kept here".into()))?;
    let delivered = delivered_destinations(store.as_ref()).await?;
    if q.since.as_deref() == Some(delivered.version.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    tracing::debug!(node = ?q.node, count = delivered.destinations.len(), "SNMP: destinations delivered to a node");
    Ok(Json(delivered).into_response())
}
