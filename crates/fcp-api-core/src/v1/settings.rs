//! The settings store's API (`docs/CONFIGURATION_IN_DATABASE.md` §3, C2a):
//! the catalog, the effective settings by service and by node, changes
//! validated as a whole and saved as one, history and revert. Platform
//! administrators only.
//!
//! A saved change reaches the nodes that read the store (C3a: the
//! registrar; C5–C8 move the rest) through `settings_delivery`. A node's
//! pending restarts and drift are on its beacon; a "restart" in an answer
//! says which known nodes a restart-only key concerns.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::page::{Page, PageQuery};
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fcp_core::service_health::{ServiceRecord, ServiceState};
use fcp_core::settings::{
    Layer, NewSettingsChange, SettingAddress, SettingValue, SettingWrite, SettingsChange,
    SettingsStore, StoredSetting,
};
use fcp_settings::store::{self, Catalog, Row, StoreKey};
use fcp_settings::{Apply, Scope};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

pub(crate) fn settings_store(state: &ApiState) -> Result<&Arc<dyn SettingsStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.settings_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Settings are not stored here".into()))
}

pub(crate) fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

pub(crate) fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

/// The catalog, read once.
pub(crate) fn catalog() -> Result<&'static Catalog, ApiError> {
    static CATALOG: OnceLock<Result<Catalog, String>> = OnceLock::new();
    CATALOG
        .get_or_init(Catalog::new)
        .as_ref()
        .map_err(|e| ApiError::Internal(format!("The settings catalog: {e}")))
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Platform => "platform",
        Scope::Service => "service",
        Scope::Node => "node",
    }
}

// ─── Views ───────────────────────────────────────────────────────────────

/// One key the store takes, as the page draws it.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingKeyView {
    /// The key within its service, as its file writes it.
    pub key: String,
    pub description: String,
    /// `platform`, `service` or `node`.
    pub scope: String,
    /// The layers it may be set at.
    pub layers: Vec<Layer>,
    /// `live` or `restart`.
    pub apply: String,
    /// A live setting applied to what starts after the change, and what:
    /// `calls`, `connections`, `requests`, `rooms`, `records` or `passes`.
    /// None when applied at once (`docs/LIVE_SETTINGS.md` §2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_new: Option<String>,
    /// Why it takes a restart.
    pub restart_reason: Option<String>,
    /// Which of the closed list of reasons it is (`docs/LIVE_SETTINGS.md`
    /// §3.1): `socket`, `pool`, `directory`, `device`, `lifeline`,
    /// `counting`, `store`, or `not_yet_live`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_because: Option<String>,
    /// Kept sealed, shown as set or not, never returned.
    pub secret: bool,
    pub format: Option<String>,
    /// The code's default (never a secret's).
    pub default: Option<Value>,
    /// The value's shape in words: `integer`, `string or none`, …
    pub kind: String,
    /// A list or table of tables, set whole.
    pub collection: bool,
    /// One of the admin's own listener and access keys (§2.8): a change
    /// needs the value typed back in `confirm` (a removal, the key).
    pub lifeline: bool,
    /// The platform setting it is, when that is shared and named otherwise
    /// (§2.10): set at the platform under this name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<String>,
    /// Its JSON Schema, with `$ref`s into the service's `defs`.
    pub schema: Value,
}

impl SettingKeyView {
    fn of(service: &fcp_settings::Service, k: &StoreKey) -> Self {
        let (apply, restart_reason, restart_because) = match &k.apply {
            Apply::Restart(r) => (
                "restart".to_string(),
                Some(r.reason.clone()),
                Some(r.because.name().to_string()),
            ),
            _ => ("live".to_string(), None, None),
        };
        let for_new = match &k.apply {
            Apply::Live(fcp_settings::Takes::ForNew(new)) => Some(new.to_string()),
            _ => None,
        };
        Self {
            key: k.key.clone(),
            description: k.description.clone(),
            scope: scope_name(k.scope).into(),
            layers: k.layers().to_vec(),
            apply,
            for_new,
            restart_reason,
            restart_because,
            secret: k.secret,
            format: k.format.clone(),
            default: k.default.clone(),
            kind: k.kind.clone(),
            collection: k.collection,
            lifeline: if k.scope == Scope::Platform {
                store::ADMIN_LIFELINES.contains(&store::platform_name(service.kind, &k.key))
            } else {
                service.kind == "admin" && store::ADMIN_LIFELINES.contains(&k.key.as_str())
            },
            stored_as: (k.scope == Scope::Platform)
                .then(|| store::platform_name(service.kind, &k.key))
                .filter(|n| *n != k.key)
                .map(str::to_string),
            schema: k.schema.clone(),
        }
    }
}

/// A key of a service's file the store does not take: shown, not set.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NotStoredKeyView {
    /// The key, or the list or table of tables holding it.
    pub key: String,
    pub description: String,
    /// `bootstrap` (stays in the node's file or environment),
    /// `never_read` (no binary reads it) or `content` (records, moving to
    /// tables of their own).
    pub mode: String,
    /// Why it is not a setting here.
    pub why: String,
}

/// A service's keys.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ServiceSchemaView {
    /// `call-manager`, `sbc`, …
    pub kind: String,
    pub binary: String,
    /// Whether the binary reads the store yet; until it does, every change
    /// takes effect at its next start, whatever a key's mark says.
    pub reads_store: bool,
    pub keys: Vec<SettingKeyView>,
    /// The keys of its file the store does not take, each with why.
    pub not_stored: Vec<NotStoredKeyView>,
    /// The `$defs` the keys' schemas refer to.
    #[schema(value_type = Object)]
    pub defs: Value,
}

/// The catalog.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsSchemaView {
    pub services: Vec<ServiceSchemaView>,
}

/// `?service=`: one service's alone.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ServiceQuery {
    /// A kind: `call-manager`, `sbc`, …
    pub service: Option<String>,
}

/// Where an effective value comes from.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceView {
    pub layer: Layer,
    /// Empty for the platform; the kind or the node's id.
    pub target: String,
}

/// A value set at one node.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NodeValueView {
    pub node: String,
    /// The value; none for a secret.
    pub value: Option<Value>,
    /// A secret's secret-manager reference, when it is given as one.
    pub reference: Option<String>,
}

/// One key's effective value.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EffectiveSettingView {
    pub key: String,
    pub secret: bool,
    /// The value in effect; none for a secret, and for a key left at its
    /// default.
    pub value: Option<Value>,
    /// Whether any layer sets it (for a secret: whether it is set where it
    /// takes effect).
    pub set: bool,
    /// A secret's secret-manager reference, when it is given as one.
    pub reference: Option<String>,
    /// Where it comes from; none for the code's default.
    pub source: Option<SourceView>,
    /// Nodes with values of their own (a node setting, for the kind).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<NodeValueView>,
}

/// A service's effective settings.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ServiceSettingsView {
    pub kind: String,
    pub reads_store: bool,
    pub settings: Vec<EffectiveSettingView>,
}

/// Every service's effective settings.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EffectiveSettingsView {
    /// The store's version: the last change's number.
    pub version: i64,
    pub services: Vec<ServiceSettingsView>,
}

/// One node's resolved settings, and what its beacon last said it runs on
/// (C3b).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NodeSettingsView {
    pub node: String,
    pub kind: String,
    /// Whether the admin has seen the node (`/system/services`).
    pub known: bool,
    /// The store's version.
    pub version: i64,
    /// Whether its beacon is there now; false for a node never seen.
    pub up: bool,
    /// Its state as its last beacon said (`serving`, `draining`,
    /// `restarting`, `stopping`, …); none for a node never seen.
    pub state: Option<String>,
    /// Asked to drain and restart, and not yet back.
    pub restarting: bool,
    /// What it applied, from its last beacon; none for a node never seen
    /// or one still on its file alone. Kept after the node has gone.
    pub applied: Option<NodeAppliedView>,
    pub settings: Vec<EffectiveSettingView>,
}

/// What a node's beacon says it runs on of the store
/// (`fcp_core::service_health::SettingsStatus`).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NodeAppliedView {
    /// The store's version it applied; 0 before it has any.
    pub version: i64,
    /// `admin` (fetched), `last_known_good` (its cache, the admin not
    /// reached) or `bootstrap_only` (`FCP_SETTINGS=bootstrap-only`).
    pub source: String,
    /// Its version is older than the store's.
    pub behind: bool,
    /// Restart-only keys whose stored value differs from the one it started
    /// with: taken at its next start.
    pub pending_restart: Vec<String>,
    /// Keys its file still sets after the import: not applied.
    pub drift: Vec<String>,
    /// Keys its environment or command line pins: they win over the store.
    pub pins: Vec<String>,
    /// Whether its file has been imported.
    pub imported: bool,
    /// The last thing that went wrong fetching or applying.
    pub error: Option<String>,
    /// When its beacon was last read.
    pub seen_at: String,
}

/// A restart asked for.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NodeRestartView {
    pub node: String,
    pub kind: String,
    /// The keys waiting for it, as its beacon last said.
    pub pending_restart: Vec<String>,
    /// `requested`: its beacon takes the request within seconds, drains,
    /// exits and is started again by its supervisor.
    pub status: String,
}

/// One key of a change, as kept.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsEntryView {
    pub layer: Layer,
    pub target: String,
    pub service: String,
    pub key: String,
    /// A secret's values are never kept, only whether it was set.
    pub secret: bool,
    pub old_set: bool,
    pub new_set: bool,
    pub old_value: Option<Value>,
    pub new_value: Option<Value>,
}

/// A change: keys saved together.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsChangeView {
    /// Its number, and the store's version after it.
    pub id: i64,
    pub actor: String,
    /// The request's `X-Request-Id`, as its audit row has it.
    pub api_request_id: Option<String>,
    /// The change it undid.
    pub reverts: Option<i64>,
    pub at: String,
    pub entries: Vec<SettingsEntryView>,
}

impl From<SettingsChange> for SettingsChangeView {
    fn from(c: SettingsChange) -> Self {
        Self {
            id: c.id,
            actor: c.actor,
            api_request_id: c.request_id,
            reverts: c.reverts,
            at: crate::time::format_system_time(c.at),
            entries: c
                .entries
                .into_iter()
                .map(|e| SettingsEntryView {
                    layer: e.address.layer,
                    target: e.address.target,
                    service: e.address.service,
                    key: e.address.key,
                    secret: e.secret,
                    old_set: e.old_set,
                    new_set: e.new_set,
                    old_value: e.old_value,
                    new_value: e.new_value,
                })
                .collect(),
        }
    }
}

/// A known node a change's restart-only keys concern.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RestartNoticeView {
    pub node: String,
    pub kind: String,
    /// The restart-only keys it takes at its next start.
    pub keys: Vec<String>,
}

/// A saved change, and the known nodes that need a restart to take it.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsSavedView {
    pub change: SettingsChangeView,
    pub restart: Vec<RestartNoticeView>,
}

/// What a change would do.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsValidationView {
    pub valid: bool,
    /// Why it would be refused.
    pub problems: Vec<String>,
    /// The admin's own lifelines it touches (§2.8): each needs `confirm`.
    pub confirm_required: Vec<String>,
    pub restart: Vec<RestartNoticeView>,
}

// ─── Requests ────────────────────────────────────────────────────────────

/// One key to set or remove.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct SettingChangeInput {
    pub layer: Layer,
    /// A node's id, for the node layer; ignored otherwise.
    #[serde(default)]
    pub target: Option<String>,
    /// The kind, for the service and node layers (for a node the admin
    /// has seen, or one with values already, it may be left out).
    #[serde(default)]
    pub service: Option<String>,
    pub key: String,
    /// The value (`null` is a value: an optional setting left unset). For
    /// a secret, the secret itself: sealed, never returned.
    #[serde(default, deserialize_with = "present")]
    pub value: Option<Value>,
    /// A secret given as a secret-manager reference (`gcp-sm://…`,
    /// `aws-sm://…`) instead of a value.
    #[serde(default)]
    pub reference: Option<String>,
    /// Remove the key at this layer: back to the layer below.
    #[serde(default)]
    pub remove: bool,
    /// The value typed back, for the admin's own listener and access
    /// (§2.8); for a removal, the key.
    #[serde(default, deserialize_with = "present")]
    pub confirm: Option<Value>,
}

/// A field given, even as `null`, is `Some`; one left out is `None`.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// A change set: validated as a whole, saved as one change.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SettingsChangeInput {
    pub changes: Vec<SettingChangeInput>,
}

/// `?confirm=` on a removal of one of the admin's lifelines: the key.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConfirmQuery {
    pub confirm: Option<String>,
}

/// How to revert a change.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
pub struct RevertInput {
    /// A secret's old value is never kept, so a change that set one
    /// cannot put it back: revert the rest and leave the secrets as they
    /// are.
    #[serde(default)]
    pub skip_secrets: bool,
    /// The admin's lifelines the revert touches, each key typed back.
    #[serde(default)]
    pub confirm: Vec<String>,
}

// ─── The work ────────────────────────────────────────────────────────────

/// A write checked: its address, its value, the services it applies to.
pub(crate) struct Planned {
    pub(crate) write: SettingWrite,
    pub(crate) restart_keys: Vec<(String, String)>,
    pub(crate) lifeline: bool,
    pub(crate) confirmed: bool,
}

/// The node's kind, as the catalog names it: given, else from the
/// service registry, else from the node's rows.
pub(crate) fn node_kind(
    given: Option<&str>,
    node: &str,
    known: &[(String, String)],
    rows: &[StoredSetting],
) -> Option<String> {
    if let Some(g) = given.filter(|g| !g.is_empty()) {
        return Some(g.to_string());
    }
    if let Some((_, k)) = known.iter().find(|(id, _)| id == node) {
        return Some(store::kind_of_beacon(k));
    }
    rows.iter()
        .find(|r| r.address.layer == Layer::Node && r.address.target == node)
        .map(|r| r.address.service.clone())
}

fn address_of(
    input: &SettingChangeInput,
    known: &[(String, String)],
    rows: &[StoredSetting],
) -> Result<SettingAddress, String> {
    let key = input.key.trim();
    Ok(match input.layer {
        Layer::Platform => SettingAddress::platform(key),
        Layer::Service => {
            let kind = input
                .service
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("`{key}`: a service value names its `service`"))?;
            SettingAddress::service(kind, key)
        }
        Layer::Node => {
            let node = input
                .target
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("`{key}`: a node value names its node in `target`"))?;
            let kind = node_kind(input.service.as_deref(), node, known, rows).ok_or_else(|| {
                format!(
                    "`{key}`: node {node} is not one the admin has seen: name its kind in \
                     `service`"
                )
            })?;
            SettingAddress::node(&kind, node, key)
        }
    })
}

/// Check one input against the catalog and make its write.
fn plan(
    catalog: &Catalog,
    input: &SettingChangeInput,
    address: SettingAddress,
) -> Result<Planned, String> {
    let applies = catalog.resolve_address(&address)?;
    let secret = applies.iter().any(|(_, k)| k.secret);
    let value = if input.remove {
        if input.value.is_some() || input.reference.is_some() {
            return Err(format!("{}: a removal takes no value", address.label()));
        }
        None
    } else if let Some(reference) = &input.reference {
        if !secret {
            return Err(format!(
                "{}: only a secret may be given as a secret-manager reference",
                address.label()
            ));
        }
        match fcp_core::secrets::parse_reference(reference) {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(format!(
                    "{}: `{reference}` is not a secret-manager reference (gcp-sm://… or \
                     aws-sm://…)",
                    address.label()
                ))
            }
            Err(e) => return Err(format!("{}: {e:#}", address.label())),
        }
        for (service, key) in &applies {
            store::check_value(service, key, &Value::String(reference.clone()))?;
        }
        Some(SettingValue::Reference(reference.clone()))
    } else {
        let value = input
            .value
            .clone()
            .ok_or_else(|| format!("{}: give a `value`, or `remove`", address.label()))?;
        for (service, key) in &applies {
            store::check_value(service, key, &value)?;
        }
        Some(if secret {
            SettingValue::Secret(value)
        } else {
            SettingValue::Value(value)
        })
    };
    let lifeline = store::is_admin_lifeline(catalog, &address);
    let confirmed = match (&value, &input.confirm) {
        (_, None) => false,
        (None, Some(c)) => c.as_str() == Some(address.key.as_str()),
        (Some(SettingValue::Reference(r)), Some(c)) => c.as_str() == Some(r.as_str()),
        (Some(v), Some(c)) => v.resolved().as_ref() == Some(c),
    };
    let restart_keys = applies
        .iter()
        .filter(|(_, k)| matches!(k.apply, Apply::Restart(_)))
        .map(|(s, k)| (s.kind.to_string(), k.key.clone()))
        .collect();
    Ok(Planned {
        write: SettingWrite { address, value },
        restart_keys,
        lifeline,
        confirmed,
    })
}

/// The known nodes a change's restart-only keys concern.
pub(crate) fn restarts(planned: &[Planned], known: &[(String, String)]) -> Vec<RestartNoticeView> {
    let mut by_node: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for p in planned {
        for (kind, key) in &p.restart_keys {
            for (node, beacon) in known {
                let node_kind = store::kind_of_beacon(beacon);
                if &node_kind != kind {
                    continue;
                }
                let a = &p.write.address;
                if a.layer == Layer::Node && &a.target != node {
                    continue;
                }
                by_node
                    .entry((node.clone(), node_kind))
                    .or_default()
                    .insert(key.clone());
            }
        }
    }
    by_node
        .into_iter()
        .map(|((node, kind), keys)| RestartNoticeView {
            node,
            kind,
            keys: keys.into_iter().collect(),
        })
        .collect()
}

/// Rows as resolution takes them.
pub(crate) fn rows_of(stored: &[StoredSetting]) -> Vec<Row> {
    stored
        .iter()
        .filter_map(|s| {
            s.value.resolved().map(|value| Row {
                address: s.address.clone(),
                value,
            })
        })
        .collect()
}

/// The rows after `writes`.
fn apply_writes(before: &[Row], writes: &[SettingWrite]) -> Vec<Row> {
    let mut rows: BTreeMap<SettingAddress, Value> = before
        .iter()
        .map(|r| (r.address.clone(), r.value.clone()))
        .collect();
    for w in writes {
        match w.value.as_ref().and_then(SettingValue::resolved) {
            Some(v) => {
                rows.insert(w.address.clone(), v);
            }
            None => {
                rows.remove(&w.address);
            }
        }
    }
    rows.into_iter()
        .map(|(address, value)| Row { address, value })
        .collect()
}

/// What a change would come to: its writes and restarts, or every
/// problem found.
pub(crate) struct Checked {
    pub(crate) planned: Vec<Planned>,
    pub(crate) problems: Vec<String>,
    pub(crate) confirm_required: Vec<String>,
    pub(crate) restart: Vec<RestartNoticeView>,
}

pub(crate) async fn check_change(
    state: &ApiState,
    inputs: &[SettingChangeInput],
) -> Result<Checked, ApiError> {
    check_change_in(settings_store(state)?.as_ref(), inputs).await
}

/// A change set checked against the catalog, the layers and the services'
/// own checks, as the store holds it now.
pub(crate) async fn check_change_in(
    store: &dyn SettingsStore,
    inputs: &[SettingChangeInput],
) -> Result<Checked, ApiError> {
    let catalog = catalog()?;
    if inputs.is_empty() {
        return Err(ApiError::BadRequest(
            "A change needs at least one key".into(),
        ));
    }
    let stored = store.list_settings(true).await.map_err(internal)?;
    let known = store.known_nodes().await.map_err(internal)?;
    let mut planned = Vec::new();
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for input in inputs {
        let address = match address_of(input, &known, &stored) {
            Ok(a) => a,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        if !seen.insert(address.clone()) {
            problems.push(format!("{}: named twice in one change", address.label()));
            continue;
        }
        match plan(catalog, input, address) {
            Ok(p) => planned.push(p),
            Err(e) => problems.push(e),
        }
    }
    let confirm_required: Vec<String> = planned
        .iter()
        .filter(|p| p.lifeline)
        .map(|p| p.write.address.label())
        .collect();
    if problems.is_empty() {
        let before = rows_of(&stored);
        let writes: Vec<SettingWrite> = planned.iter().map(|p| p.write.clone()).collect();
        let after = apply_writes(&before, &writes);
        let mut touched = BTreeSet::new();
        for w in &writes {
            for (service, _) in catalog
                .resolve_address(&w.address)
                .map_err(ApiError::BadRequest)?
            {
                touched.insert(service.kind.to_string());
            }
        }
        if let Err(e) = store::validate_change_on(catalog, &touched, &before, &after, &known) {
            problems.push(e);
        }
    }
    let restart = restarts(&planned, &known);
    Ok(Checked {
        planned,
        problems,
        confirm_required,
        restart,
    })
}

pub(crate) fn request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get(crate::shape::REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Save a checked change: refused unless it is valid and every lifeline is
/// typed back; audited by its keys; announced.
async fn save(
    state: &ApiState,
    identity: &AuthIdentity,
    headers: &HeaderMap,
    checked: Checked,
    reverts: Option<i64>,
) -> Result<Response, ApiError> {
    let (change, restart) = commit_checked(state, identity, headers, checked, reverts).await?;
    let detail = change_detail(&change, &restart, reverts);
    let mut response = Json(SettingsSavedView {
        change: change.into(),
        restart,
    })
    .into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(detail));
    Ok(response)
}

/// What an audit row says of a change: its number and keys, never a value.
pub(crate) fn change_detail(
    change: &SettingsChange,
    restart: &[RestartNoticeView],
    reverts: Option<i64>,
) -> Value {
    let keys: Vec<String> = change.entries.iter().map(|e| e.address.label()).collect();
    let restart_nodes: Vec<String> = restart.iter().map(|r| r.node.clone()).collect();
    serde_json::json!({
        "change": change.id,
        "keys": keys,
        "reverts": reverts,
        "restart_nodes": restart_nodes,
    })
}

/// Save a checked change, refused unless it is valid and every lifeline is
/// typed back, and announce it.
pub(crate) async fn commit_checked(
    state: &ApiState,
    identity: &AuthIdentity,
    headers: &HeaderMap,
    checked: Checked,
    reverts: Option<i64>,
) -> Result<(SettingsChange, Vec<RestartNoticeView>), ApiError> {
    if !checked.problems.is_empty() {
        return Err(ApiError::BadRequest(checked.problems.join("; ")));
    }
    let unconfirmed: Vec<String> = checked
        .planned
        .iter()
        .filter(|p| p.lifeline && !p.confirmed)
        .map(|p| p.write.address.label())
        .collect();
    if !unconfirmed.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "{}: the admin's own listener and access; a mistake here can lock every \
             administrator out at the admin's next start, so type the value back in \
             `confirm` (for a removal, the key)",
            unconfirmed.join(", ")
        )));
    }
    let store = settings_store(state)?;
    let actor = identity.actor();
    let change = store
        .save_settings_change(&NewSettingsChange {
            writes: checked.planned.iter().map(|p| p.write.clone()).collect(),
            actor: actor.clone(),
            request_id: request_id(headers),
            reverts,
        })
        .await
        .map_err(internal)?;
    announce(state, &change, &checked.restart, reverts).await;
    Ok((change, checked.restart))
}

/// Log a saved change and publish `system.settings_changed`.
pub(crate) async fn announce(
    state: &ApiState,
    change: &SettingsChange,
    restart: &[RestartNoticeView],
    reverts: Option<i64>,
) {
    let keys: Vec<String> = change.entries.iter().map(|e| e.address.label()).collect();
    let restart_nodes: Vec<String> = restart.iter().map(|r| r.node.clone()).collect();
    tracing::info!(change = change.id, keys = ?keys, by = %change.actor, "Settings saved");
    state
        .publish_event(fcp_events::PlatformEvent::System(
            fcp_events::SystemEvent::SettingsChanged {
                change_id: change.id,
                keys,
                actor: change.actor.clone(),
                reverts,
                restart_nodes,
                timestamp: std::time::SystemTime::now(),
            },
        ))
        .await;
    // Every node's beacon reads the version and fetches (C3a).
    crate::v1::settings_delivery::tell_nodes(state).await;
}

/// The effective settings of `service`, for its kind or one node.
fn effective(
    service: &fcp_settings::Service,
    keys: &[StoreKey],
    stored: &[StoredSetting],
    node: Option<&str>,
) -> Vec<EffectiveSettingView> {
    let rows: Vec<Row> = stored
        .iter()
        .map(|s| Row {
            address: s.address.clone(),
            // Resolution only needs where each key comes from here.
            value: s.value.resolved().unwrap_or(Value::Null),
        })
        .collect();
    let resolved = store::resolve(service, keys, &rows, node);
    let by_address: BTreeMap<&SettingAddress, &StoredSetting> =
        stored.iter().map(|s| (&s.address, s)).collect();
    keys.iter()
        .map(|k| {
            let source = resolved.sources.get(&k.key);
            let row = source.and_then(|src| {
                let address = match src.layer {
                    Layer::Platform => {
                        SettingAddress::platform(store::platform_name(service.kind, &k.key))
                    }
                    Layer::Service => SettingAddress::service(service.kind, &k.key),
                    Layer::Node => SettingAddress::node(service.kind, &src.target, &k.key),
                };
                by_address.get(&address).copied()
            });
            let (value, reference) = match row.map(|r| &r.value) {
                Some(SettingValue::Value(v)) => (Some(v.clone()), None),
                Some(SettingValue::Reference(r)) => (None, Some(r.clone())),
                _ => (None, None),
            };
            let nodes = if node.is_none() && k.scope == Scope::Node {
                stored
                    .iter()
                    .filter(|s| {
                        s.address.layer == Layer::Node
                            && s.address.service == service.kind
                            && s.address.key == k.key
                    })
                    .map(|s| NodeValueView {
                        node: s.address.target.clone(),
                        value: match &s.value {
                            SettingValue::Value(v) => Some(v.clone()),
                            _ => None,
                        },
                        reference: match &s.value {
                            SettingValue::Reference(r) => Some(r.clone()),
                            _ => None,
                        },
                    })
                    .collect()
            } else {
                Vec::new()
            };
            EffectiveSettingView {
                key: k.key.clone(),
                secret: k.secret,
                value: if k.secret { None } else { value },
                set: source.is_some(),
                reference,
                source: source.map(|s| SourceView {
                    layer: s.layer,
                    target: s.target.clone(),
                }),
                nodes,
            }
        })
        .collect()
}

// ─── Handlers ────────────────────────────────────────────────────────────

/// GET /system/settings/schema — every service's keys: scope, layers,
/// apply, secret, description, JSON Schema.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/schema",
    tag = "settings",
    operation_id = "settings_schema",
    params(ServiceQuery),
    responses(
        (status = 200, description = "OK", body = SettingsSchemaView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn schema(
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<ServiceQuery>,
) -> Result<Json<SettingsSchemaView>, ApiError> {
    require_platform(&identity)?;
    let catalog = catalog()?;
    let services = catalog
        .services
        .iter()
        .filter(|(s, _)| q.service.as_deref().is_none_or(|k| k == s.kind))
        .map(|(s, keys)| ServiceSchemaView {
            kind: s.kind.into(),
            binary: s.binary.into(),
            reads_store: s.reads_store,
            keys: keys.iter().map(|k| SettingKeyView::of(s, k)).collect(),
            not_stored: store::not_stored(s, keys)
                .into_iter()
                .map(|n| NotStoredKeyView {
                    key: n.key,
                    description: n.description,
                    mode: n.mode.into(),
                    why: n.why,
                })
                .collect(),
            defs: Value::Object(s.defs()),
        })
        .collect::<Vec<_>>();
    if services.is_empty() {
        return Err(ApiError::NotFound("No such service".into()));
    }
    Ok(Json(SettingsSchemaView { services }))
}

/// GET /system/settings — the effective settings by service: each key's
/// value (a secret as set or not), where it comes from, and the nodes with
/// values of their own.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings",
    tag = "settings",
    operation_id = "settings_effective",
    params(ServiceQuery),
    responses(
        (status = 200, description = "OK", body = EffectiveSettingsView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn effective_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<ServiceQuery>,
) -> Result<Json<EffectiveSettingsView>, ApiError> {
    require_platform(&identity)?;
    let catalog = catalog()?;
    let store = settings_store(&state)?;
    let stored = store.list_settings(false).await.map_err(internal)?;
    let version = store.settings_version().await.map_err(internal)?;
    let services: Vec<ServiceSettingsView> = catalog
        .services
        .iter()
        .filter(|(s, _)| q.service.as_deref().is_none_or(|k| k == s.kind))
        .map(|(s, keys)| ServiceSettingsView {
            kind: s.kind.into(),
            reads_store: s.reads_store,
            settings: effective(s, keys, &stored, None),
        })
        .collect();
    if services.is_empty() {
        return Err(ApiError::NotFound("No such service".into()));
    }
    Ok(Json(EffectiveSettingsView { version, services }))
}

/// GET /system/settings/nodes/{id} — one node's resolved settings. Its
/// kind is the one the admin has seen it run, else `?service=`, else the
/// one its values name.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/nodes/{id}",
    tag = "settings",
    operation_id = "settings_node",
    params(("id" = String, Path, description = "The node's id"), ServiceQuery),
    responses(
        (status = 200, description = "OK", body = NodeSettingsView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn node_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Query(q): Query<ServiceQuery>,
) -> Result<Json<NodeSettingsView>, ApiError> {
    require_platform(&identity)?;
    let catalog = catalog()?;
    let store = settings_store(&state)?;
    let stored = store.list_settings(false).await.map_err(internal)?;
    let known = store.known_nodes().await.map_err(internal)?;
    let seen = known
        .iter()
        .find(|(n, _)| n == &id)
        .map(|(_, k)| store::kind_of_beacon(k));
    let kind = seen
        .clone()
        .or_else(|| node_kind(q.service.as_deref(), &id, &[], &stored))
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "Node {id} is not one the admin has seen and has no values: name its kind \
                 with ?service="
            ))
        })?;
    let (service, keys) = catalog
        .service(&kind)
        .ok_or_else(|| ApiError::NotFound(format!("{kind} is not a service")))?;
    let version = store.settings_version().await.map_err(internal)?;
    let instance = store.known_node(&id).await.map_err(internal)?;
    let record = instance
        .as_ref()
        .and_then(|i| serde_json::from_value::<ServiceRecord>(i.last.clone()).ok());
    let applied = record.as_ref().and_then(|r| {
        r.settings.as_ref().map(|s| NodeAppliedView {
            version: s.version,
            source: s.source.clone(),
            behind: s.version < version,
            pending_restart: s.pending_restart.clone(),
            drift: s.drift.clone(),
            pins: s.pins.clone(),
            imported: s.imported,
            error: s.error.clone(),
            seen_at: crate::time::format_system_time(
                instance
                    .as_ref()
                    .map(|i| i.last_seen)
                    .unwrap_or(std::time::UNIX_EPOCH),
            ),
        })
    });
    Ok(Json(NodeSettingsView {
        node: id.clone(),
        kind,
        known: seen.is_some(),
        version,
        up: instance.as_ref().is_some_and(|i| i.up),
        state: record.as_ref().map(|r| state_name(r.state)),
        restarting: record.as_ref().is_some_and(|r| r.restarting),
        applied,
        settings: effective(service, keys, &stored, Some(&id)),
    }))
}

fn state_name(state: ServiceState) -> String {
    serde_json::to_value(state)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// POST /system/settings/nodes/{id}/restart — drain and restart one node
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, Q7): its beacon takes the
/// request within seconds, it drains with its own drain and exits 0, and
/// its supervisor starts it again on the new settings. One node of a kind
/// at a time; 404 for a node the admin has not seen, 409 for one that is
/// not up or while another of its kind restarts.
#[utoipa::path(
    post,
    path = "/api/v1/system/settings/nodes/{id}/restart",
    tag = "settings",
    operation_id = "settings_node_restart",
    params(("id" = String, Path, description = "The node's id")),
    responses(
        (status = 202, description = "Asked", body = NodeRestartView),
        (status = "default", description = "An error: 404 for a node never seen, 409 for one not up or while another of its kind restarts, 503 without Redis", body = crate::error::ErrorResponse),
    ),
)]
pub async fn restart_node(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let store = settings_store(&state)?;
    let instance = store
        .known_node(&id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Node {id} is not one the admin has seen")))?;
    let record: Option<ServiceRecord> = serde_json::from_value(instance.last.clone()).ok();
    let leaving = record.as_ref().is_some_and(|r| {
        r.restarting || matches!(r.state, ServiceState::Stopping | ServiceState::Restarting)
    });
    if !instance.up || leaving {
        return Err(ApiError::Conflict(format!(
            "{id} is not up: only a running node can be asked to restart"
        )));
    }
    // The admin the operator is using goes last (§2.8): while another admin
    // still has a restart pending, restarting this one would cut the
    // operator off before the other has proved the change.
    if state.settings_self_node.as_deref() == Some(id.as_str()) {
        for (other, kind) in store.known_nodes().await.map_err(internal)? {
            if other == id || kind != instance.kind {
                continue;
            }
            let Some(peer) = store.known_node(&other).await.map_err(internal)? else {
                continue;
            };
            let pending = serde_json::from_value::<ServiceRecord>(peer.last.clone())
                .ok()
                .and_then(|r| r.settings)
                .is_some_and(|s| !s.pending_restart.is_empty());
            if peer.up && pending {
                return Err(ApiError::Conflict(format!(
                    "{id} is the admin you are using: restart {other} first, sign in there, \
                     and restart this one from it"
                )));
            }
        }
    }
    let hub = state.settings_hub.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "Nodes are asked through Redis: add [cluster] redis_url to the admin's configuration"
                .into(),
        )
    })?;
    let ask = crate::v1::settings_delivery::RestartAsk {
        node: id.clone(),
        kind: instance.kind.clone(),
        started_at: record.as_ref().map(|r| r.started_at).unwrap_or_default(),
        by: identity.actor(),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    match hub.request_restart(&ask).await {
        Ok(Ok(())) => {}
        Ok(Err(other)) => {
            return Err(ApiError::Conflict(format!(
                "{other} ({}) is restarting: one node of a kind at a time, each back before the \
                 next",
                instance.kind
            )))
        }
        Err(e) => {
            return Err(ApiError::ServiceUnavailable(format!(
                "The restart could not be asked for: {e}"
            )))
        }
    }
    let pending = record
        .as_ref()
        .and_then(|r| r.settings.as_ref())
        .map(|s| s.pending_restart.clone())
        .unwrap_or_default();
    tracing::info!(node = %id, kind = %instance.kind, by = %ask.by, pending = ?pending, "A node was asked to restart");
    let mut response = (
        axum::http::StatusCode::ACCEPTED,
        Json(NodeRestartView {
            node: id.clone(),
            kind: instance.kind.clone(),
            pending_restart: pending.clone(),
            status: "requested".into(),
        }),
    )
        .into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(serde_json::json!({
            "node": id,
            "kind": instance.kind,
            "pending_restart": pending,
        })));
    Ok(response)
}

/// PUT /system/settings — save a change set: every key checked against
/// its schema and the layers its scope allows, the services it touches
/// resolved and put through their own checks, all saved as one change.
#[utoipa::path(
    put,
    path = "/api/v1/system/settings",
    tag = "settings",
    operation_id = "settings_save",
    request_body = SettingsChangeInput,
    responses(
        (status = 200, description = "Saved", body = SettingsSavedView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn save_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Json(input): Json<SettingsChangeInput>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let checked = check_change(&state, &input.changes).await?;
    save(&state, &identity, &headers, checked, None).await
}

/// POST /system/settings/validate — what a change set would come to,
/// saving nothing.
#[utoipa::path(
    post,
    path = "/api/v1/system/settings/validate",
    tag = "settings",
    operation_id = "settings_validate",
    request_body = SettingsChangeInput,
    responses(
        (status = 200, description = "OK", body = SettingsValidationView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn validate_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(input): Json<SettingsChangeInput>,
) -> Result<Json<SettingsValidationView>, ApiError> {
    require_platform(&identity)?;
    let checked = check_change(&state, &input.changes).await?;
    Ok(Json(SettingsValidationView {
        valid: checked.problems.is_empty(),
        problems: checked.problems,
        confirm_required: checked.confirm_required,
        restart: checked.restart,
    }))
}

async fn remove(
    state: &ApiState,
    identity: &AuthIdentity,
    headers: &HeaderMap,
    input: SettingChangeInput,
) -> Result<Response, ApiError> {
    require_platform(identity)?;
    let checked = check_change(state, std::slice::from_ref(&input)).await?;
    let Some(p) = checked.planned.first() else {
        return Err(ApiError::BadRequest(checked.problems.join("; ")));
    };
    let stored = settings_store(state)?
        .list_settings(false)
        .await
        .map_err(internal)?;
    if !stored.iter().any(|s| s.address == p.write.address) {
        return Err(ApiError::NotFound(format!(
            "{} is not set",
            p.write.address.label()
        )));
    }
    save(state, identity, headers, checked, None).await
}

fn removal(
    layer: Layer,
    target: Option<String>,
    service: Option<String>,
    key: String,
    confirm: Option<String>,
) -> SettingChangeInput {
    SettingChangeInput {
        layer,
        target,
        service,
        key,
        value: None,
        reference: None,
        remove: true,
        confirm: confirm.map(Value::String),
    }
}

/// DELETE /system/settings/platform/{key} — remove a platform value: back
/// to the code's default.
#[utoipa::path(
    delete,
    path = "/api/v1/system/settings/platform/{key}",
    tag = "settings",
    operation_id = "settings_delete_platform",
    params(("key" = String, Path, description = "The key"), ConfirmQuery),
    responses(
        (status = 200, description = "Removed", body = SettingsSavedView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(q): Query<ConfirmQuery>,
) -> Result<Response, ApiError> {
    remove(
        &state,
        &identity,
        &headers,
        removal(Layer::Platform, None, None, key, q.confirm),
    )
    .await
}

/// DELETE /system/settings/service/{kind}/{key} — remove a kind's value:
/// back to the platform's, or the default.
#[utoipa::path(
    delete,
    path = "/api/v1/system/settings/service/{kind}/{key}",
    tag = "settings",
    operation_id = "settings_delete_service",
    params(
        ("kind" = String, Path, description = "The service kind"),
        ("key" = String, Path, description = "The key"),
        ConfirmQuery,
    ),
    responses(
        (status = 200, description = "Removed", body = SettingsSavedView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_service(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Query(q): Query<ConfirmQuery>,
) -> Result<Response, ApiError> {
    remove(
        &state,
        &identity,
        &headers,
        removal(Layer::Service, None, Some(kind), key, q.confirm),
    )
    .await
}

/// DELETE /system/settings/node/{node}/{key} — remove a node's own value:
/// back to its kind's. A node runs one kind, so its id names the row.
#[utoipa::path(
    delete,
    path = "/api/v1/system/settings/node/{node}/{key}",
    tag = "settings",
    operation_id = "settings_delete_node",
    params(
        ("node" = String, Path, description = "The node's id"),
        ("key" = String, Path, description = "The key"),
        ConfirmQuery,
    ),
    responses(
        (status = 200, description = "Removed", body = SettingsSavedView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_node(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Path((node, key)): Path<(String, String)>,
    Query(q): Query<ConfirmQuery>,
) -> Result<Response, ApiError> {
    remove(
        &state,
        &identity,
        &headers,
        removal(Layer::Node, Some(node), None, key, q.confirm),
    )
    .await
}

/// GET /system/settings/history — changes, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/history",
    tag = "settings",
    operation_id = "settings_history",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = Page<SettingsChangeView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn history(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<PageQuery>,
) -> Result<Json<Page<SettingsChangeView>>, ApiError> {
    require_platform(&identity)?;
    let store = settings_store(&state)?;
    let limit = q.limit()?;
    let before = match q.after()? {
        None => None,
        Some(k) => Some(
            k.parse::<i64>()
                .map_err(|_| ApiError::BadRequest("Invalid cursor".into()))?,
        ),
    };
    let mut changes = store
        .list_settings_changes(before, limit + 1)
        .await
        .map_err(internal)?;
    let more = changes.len() > limit;
    changes.truncate(limit);
    let next = more
        .then(|| changes.last().map(|c| c.id.to_string()))
        .flatten();
    let total = store.count_settings_changes().await.map_err(internal)?;
    Ok(Json(Page::new(
        changes.into_iter().map(SettingsChangeView::from).collect(),
        next,
        Some(total),
    )))
}

/// GET /system/settings/history/{change} — one change's keys.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/history/{change}",
    tag = "settings",
    operation_id = "settings_change",
    params(("change" = i64, Path, description = "The change's number")),
    responses(
        (status = 200, description = "OK", body = SettingsChangeView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn change(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<i64>,
) -> Result<Json<SettingsChangeView>, ApiError> {
    require_platform(&identity)?;
    settings_store(&state)?
        .get_settings_change(id)
        .await
        .map_err(internal)?
        .map(|c| Json(c.into()))
        .ok_or_else(|| ApiError::NotFound(format!("No change {id}")))
}

/// POST /system/settings/history/{change}/revert — a new change that puts
/// each key the change wrote back as it was, checked as any change is.
#[utoipa::path(
    post,
    path = "/api/v1/system/settings/history/{change}/revert",
    tag = "settings",
    operation_id = "settings_revert",
    params(("change" = i64, Path, description = "The change's number")),
    request_body = RevertInput,
    responses(
        (status = 200, description = "Reverted", body = SettingsSavedView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn revert(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    input: Option<Json<RevertInput>>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let input = input.map(|Json(i)| i).unwrap_or_default();
    let change = settings_store(&state)?
        .get_settings_change(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("No change {id}")))?;
    let secrets: Vec<String> = change
        .entries
        .iter()
        .filter(|e| e.secret)
        .map(|e| e.address.label())
        .collect();
    if !secrets.is_empty() && !input.skip_secrets {
        return Err(ApiError::Conflict(format!(
            "Change {id} wrote secrets, whose old values are never kept: {}. Set them \
             again, or revert the rest with skip_secrets",
            secrets.join(", ")
        )));
    }
    let inputs: Vec<SettingChangeInput> = change
        .entries
        .iter()
        .filter(|e| !e.secret)
        .map(|e| {
            let a = &e.address;
            let confirm = input.confirm.contains(&a.key);
            let value = if e.old_set { e.old_value.clone() } else { None };
            SettingChangeInput {
                layer: a.layer,
                target: (a.layer == Layer::Node).then(|| a.target.clone()),
                service: (a.layer != Layer::Platform).then(|| a.service.clone()),
                key: a.key.clone(),
                remove: !e.old_set,
                confirm: match (&value, confirm) {
                    (_, false) => None,
                    (Some(v), true) => Some(v.clone()),
                    (None, true) => Some(Value::String(a.key.clone())),
                },
                value,
                reference: None,
            }
        })
        .collect();
    if inputs.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "Change {id} wrote only secrets: nothing to revert"
        )));
    }
    let checked = check_change(&state, &inputs).await?;
    save(&state, &identity, &headers, checked, Some(id)).await
}
