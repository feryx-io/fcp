//! Importing and exporting settings, and settling what an import found
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.7, §3, C2b). Platform
//! administrators only.
//!
//! The rules are `fcp_settings::import`'s; this saves what they come to.
//! The same functions serve the routes, the admin's import of
//! `config_settings` at its start, and `fcp-admin --export-settings`,
//! `--import-settings` and `--reset-setting`, which run while the admin is
//! down.

use super::settings::{
    announce, catalog, change_detail, check_change, commit_checked, internal, require_platform,
    restarts, rows_of, settings_store, Planned, RestartNoticeView, SettingChangeInput,
    SettingsChangeView,
};
use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::page::{Page, PageQuery};
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fcp_core::config_store::ConfigStore;
use fcp_core::settings::{
    ConflictSeen, Layer, NewSettingsChange, NewSettingsConflict, NewSettingsImport, SettingAddress,
    SettingValue, SettingWrite, SettingsChange, SettingsConflict, SettingsStore,
};
use fcp_settings::import::{self as rules, ImportPlan, Skipped};
use fcp_settings::Apply;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The name the upgrade's import of `config_settings` is saved under, so
/// it is made once.
pub const CONFIG_SETTINGS_ONCE: &str = "config_settings";

// ─── Views ───────────────────────────────────────────────────────────────

/// A key left out of an import, and why.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SkippedView {
    pub key: String,
    pub why: String,
}

impl From<Skipped> for SkippedView {
    fn from(s: Skipped) -> Self {
        Self {
            key: s.key,
            why: s.why,
        }
    }
}

/// A value an import writes (or, dry, would write).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ImportWriteView {
    pub layer: Layer,
    pub target: String,
    pub service: String,
    pub key: String,
    /// Sealed: its value is never shown.
    pub secret: bool,
    /// The value; none for a secret.
    pub value: Option<Value>,
    /// A secret given as a secret-manager reference.
    pub reference: Option<String>,
    /// Where it was read.
    pub source: String,
}

/// A value seen by an import that disagrees with the one in force.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ConflictSeenView {
    pub source: String,
    pub node: Option<String>,
    /// The value; never a secret's.
    pub value: Option<Value>,
}

/// A disagreement to settle (§2.7).
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsConflictView {
    /// Its number; none in a dry run's answer.
    pub id: Option<i64>,
    pub layer: Layer,
    pub target: String,
    pub service: String,
    pub key: String,
    /// A secret's values are never shown, only that they differ.
    pub secret: bool,
    /// The value in force when it was found, which stands until settled.
    pub kept: Option<Value>,
    pub seen: Vec<ConflictSeenView>,
    /// `open` or `settled`.
    pub status: String,
    pub import_id: Option<i64>,
    pub found_at: Option<String>,
    pub settled_at: Option<String>,
    pub settled_by: Option<String>,
    /// `keep` or `value`.
    pub resolution: Option<String>,
    /// The change that set the value it was settled with.
    pub change_id: Option<i64>,
}

impl From<SettingsConflict> for SettingsConflictView {
    fn from(c: SettingsConflict) -> Self {
        Self {
            id: Some(c.id),
            layer: c.address.layer,
            target: c.address.target,
            service: c.address.service,
            key: c.address.key,
            secret: c.secret,
            kept: c.kept,
            seen: c
                .seen
                .into_iter()
                .map(|s| ConflictSeenView {
                    source: s.source,
                    node: s.node,
                    value: s.value,
                })
                .collect(),
            status: if c.open { "open" } else { "settled" }.into(),
            import_id: c.import_id,
            found_at: Some(crate::time::format_system_time(c.found_at)),
            settled_at: c.settled_at.map(crate::time::format_system_time),
            settled_by: c.settled_by,
            resolution: c.resolution,
            change_id: c.change_id,
        }
    }
}

/// What an import did, or would do.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettingsImportView {
    pub dry_run: bool,
    /// `file`, `export` or `config_settings` (the admin's once-only import
    /// of the old store).
    pub source: String,
    /// The import's number; none for a dry run, or one made before.
    pub import_id: Option<i64>,
    /// The change it saved; none when it wrote nothing, or ran dry.
    pub change: Option<SettingsChangeView>,
    pub writes: Vec<ImportWriteView>,
    /// Keys already set to the value found.
    pub unchanged: Vec<String>,
    /// Disagreements left for an administrator to settle.
    pub conflicts: Vec<SettingsConflictView>,
    /// Keys left out, and why: bootstrap, never read, content, a node's
    /// own setting in a shared row, an environment variable, a lifeline
    /// not confirmed, or (from `config_settings`) a value its service
    /// would refuse.
    pub skipped: Vec<SkippedView>,
    /// The known nodes a restart-only key it writes concerns.
    pub restart: Vec<RestartNoticeView>,
    /// The import was made once before and was not made again.
    pub already_imported: bool,
}

// ─── The work ────────────────────────────────────────────────────────────

/// What to import.
#[derive(Debug, Clone)]
pub enum ImportSource<'a> {
    /// A TOML document: a service's file when `kind` is given (and maybe
    /// its node), else an export.
    Document {
        text: &'a str,
        kind: Option<&'a str>,
        node: Option<&'a str>,
    },
    /// The `config_settings` rows, imported once by the admin at its
    /// first start on an older database (`once`); nothing else reads them.
    ConfigSettings { once: bool },
    /// A node's own file at its first start (C3a): a service's file, of its
    /// kind and node, imported at most once per node.
    NodeFile {
        text: &'a str,
        kind: &'a str,
        node: &'a str,
    },
}

/// The `once` name a node's own file is imported under.
pub fn node_file_once(kind: &str, node: &str) -> String {
    format!("node-file:{kind}:{node}")
}

/// How an import is made.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    pub dry_run: bool,
    /// The admin's own lifelines (§2.8) are written; otherwise they are
    /// left out and named.
    pub confirm_lifelines: bool,
    /// Refused as a whole when a value or a service refuses it; otherwise
    /// what is refused is left out and named.
    pub strict: bool,
    pub actor: String,
    pub request_id: Option<String>,
}

/// An import's outcome, and the change it saved for announcing.
pub struct ImportOutcome {
    pub view: SettingsImportView,
    pub change: Option<SettingsChange>,
}

fn bad(e: String) -> ApiError {
    ApiError::BadRequest(e)
}

/// Run an import: plan it by §2.7's rules against the store, check it,
/// and (unless dry) save it with its conflicts as one change.
pub async fn run_import(
    store: &dyn SettingsStore,
    config: Option<&dyn ConfigStore>,
    source: ImportSource<'_>,
    options: &ImportOptions,
) -> Result<ImportOutcome, ApiError> {
    let catalog = catalog()?;
    let (source, node_once) = match source {
        ImportSource::NodeFile { text, kind, node } => {
            let once = node_file_once(kind, node);
            if store.settings_import_done(&once).await.map_err(internal)? {
                return Ok(ImportOutcome {
                    view: empty_view(options.dry_run, "file", true),
                    change: None,
                });
            }
            (
                ImportSource::Document {
                    text,
                    kind: Some(kind),
                    node: Some(node),
                },
                Some(once),
            )
        }
        other => (other, None),
    };
    let existing = store.list_settings(true).await.map_err(internal)?;
    let (plan, label, kind, node, once) = match source {
        ImportSource::Document { text, kind, node } => {
            let doc = rules::parse_document(text).map_err(bad)?;
            match kind.filter(|k| !k.is_empty()) {
                Some(kind) => {
                    if catalog.service(kind).is_none() {
                        return Err(bad(format!("{kind} is not a service")));
                    }
                    if rules::is_layered(&doc) {
                        return Err(bad(format!(
                            "this is an export, not {kind}'s file: import it without a kind"
                        )));
                    }
                    let node = node.filter(|n| !n.is_empty());
                    let label = match node {
                        Some(n) => format!("the file of {kind} node {n}"),
                        None => format!("the file of {kind}"),
                    };
                    let units = [rules::Unit {
                        kind,
                        node,
                        doc: &doc,
                        source: label,
                        shared_row: false,
                    }];
                    (
                        rules::plan(catalog, &units, &existing),
                        "file",
                        Some(kind.to_string()),
                        node.map(str::to_string),
                        node_once.clone(),
                    )
                }
                None => {
                    if !rules::is_layered(&doc) {
                        return Err(bad(
                            "a service's file is imported with its `kind` (and its `node`); \
                             without one, the document must be an export, with [platform], \
                             [service] and [node] tables"
                                .into(),
                        ));
                    }
                    (
                        rules::plan_layered(catalog, &doc, &existing),
                        "export",
                        None,
                        None,
                        None,
                    )
                }
            }
        }
        ImportSource::NodeFile { .. } => unreachable!("made a document above"),
        ImportSource::ConfigSettings { once } => {
            let config = config.ok_or_else(|| {
                ApiError::ServiceUnavailable("config_settings is not reachable here".into())
            })?;
            if once
                && store
                    .settings_import_done(CONFIG_SETTINGS_ONCE)
                    .await
                    .map_err(internal)?
            {
                return Ok(ImportOutcome {
                    view: empty_view(options.dry_run, "config_settings", true),
                    change: None,
                });
            }
            let rows: Vec<rules::ConfigRow> = config
                .config_settings_rows()
                .await
                .map_err(|e| ApiError::Internal(format!("config_settings: {e}")))?
                .into_iter()
                .map(|e| rules::ConfigRow {
                    service: e.service,
                    section: e.section,
                    tenant_id: e.tenant_id,
                    value: e.value,
                })
                .collect();
            (
                rules::plan_config_rows(catalog, &rows, &existing),
                "config_settings",
                None,
                None,
                once.then(|| CONFIG_SETTINGS_ONCE.to_string()),
            )
        }
    };
    let ImportPlan {
        writes,
        conflicts,
        unchanged,
        mut skipped,
        invalid,
    } = plan;
    if options.strict && !invalid.is_empty() {
        return Err(bad(invalid
            .iter()
            .map(|s| {
                if s.key.is_empty() {
                    s.why.clone()
                } else {
                    format!("{}: {}", s.key, s.why)
                }
            })
            .collect::<Vec<_>>()
            .join("; ")));
    }
    skipped.extend(invalid);
    let (writes, lifelines): (Vec<_>, Vec<_>) = writes
        .into_iter()
        .partition(|w| options.confirm_lifelines || !w.lifeline);
    skipped.extend(lifelines.into_iter().map(|w| {
        Skipped {
            key: w.address.label(),
            why: "the admin's own listener and access (§2.8): imported only when the import \
              confirms the lifelines"
                .into(),
        }
    }));
    let before = rows_of(&existing);
    let (writes, refused) = rules::validate_import(
        catalog,
        &before,
        writes,
        options.strict,
        node_once.is_some(),
    )
    .map_err(|e| bad(format!("the import would be refused: {e}")))?;
    skipped.extend(refused);

    let known = store.known_nodes().await.map_err(internal)?;
    let planned: Vec<Planned> = writes
        .iter()
        .map(|w| Planned {
            write: SettingWrite {
                address: w.address.clone(),
                value: Some(w.value.clone()),
            },
            restart_keys: catalog
                .resolve_address(&w.address)
                .unwrap_or_default()
                .iter()
                .filter(|(_, k)| matches!(k.apply, Apply::Restart(_)))
                .map(|(s, k)| (s.kind.to_string(), k.key.clone()))
                .collect(),
            lifeline: w.lifeline,
            confirmed: true,
        })
        .collect();
    let restart = restarts(&planned, &known);
    let mut view = SettingsImportView {
        dry_run: options.dry_run,
        source: label.into(),
        import_id: None,
        change: None,
        writes: writes
            .iter()
            .map(|w| ImportWriteView {
                layer: w.address.layer,
                target: w.address.target.clone(),
                service: w.address.service.clone(),
                key: w.address.key.clone(),
                secret: w.value.is_secret(),
                value: match &w.value {
                    SettingValue::Value(v) => Some(v.clone()),
                    _ => None,
                },
                reference: match &w.value {
                    SettingValue::Reference(r) => Some(r.clone()),
                    _ => None,
                },
                source: w.source.clone(),
            })
            .collect(),
        unchanged: unchanged.iter().map(SettingAddress::label).collect(),
        conflicts: conflicts
            .iter()
            .map(|c| SettingsConflictView {
                id: None,
                layer: c.address.layer,
                target: c.address.target.clone(),
                service: c.address.service.clone(),
                key: c.address.key.clone(),
                secret: c.secret,
                kept: c.kept.clone(),
                seen: vec![ConflictSeenView {
                    source: c.source.clone(),
                    node: c.node.clone(),
                    value: c.seen.clone(),
                }],
                status: "open".into(),
                import_id: None,
                found_at: None,
                settled_at: None,
                settled_by: None,
                resolution: None,
                change_id: None,
            })
            .collect(),
        skipped: skipped.into_iter().map(SkippedView::from).collect(),
        restart,
        already_imported: false,
    };
    if options.dry_run {
        return Ok(ImportOutcome { view, change: None });
    }
    let report = serde_json::json!({
        "writes": writes.iter().map(|w| w.address.label()).collect::<Vec<_>>(),
        "unchanged": view.unchanged,
        "skipped": view.skipped,
    });
    let saved = store
        .save_settings_import(&NewSettingsImport {
            source: label.into(),
            kind,
            node,
            once,
            change: (!writes.is_empty()).then(|| NewSettingsChange {
                writes: planned.iter().map(|p| p.write.clone()).collect(),
                actor: options.actor.clone(),
                request_id: options.request_id.clone(),
                reverts: None,
            }),
            conflicts: conflicts
                .iter()
                .map(|c| NewSettingsConflict {
                    address: c.address.clone(),
                    secret: c.secret,
                    kept: c.kept.clone(),
                    seen: ConflictSeen {
                        source: c.source.clone(),
                        node: c.node.clone(),
                        value: c.seen.clone(),
                    },
                })
                .collect(),
            report,
            actor: options.actor.clone(),
        })
        .await
        .map_err(internal)?;
    let Some(saved) = saved else {
        return Ok(ImportOutcome {
            view: empty_view(false, label, true),
            change: None,
        });
    };
    view.import_id = Some(saved.id);
    for (c, id) in view.conflicts.iter_mut().zip(&saved.conflicts) {
        c.id = Some(*id);
        c.import_id = Some(saved.id);
    }
    view.change = saved.change.clone().map(SettingsChangeView::from);
    Ok(ImportOutcome {
        view,
        change: saved.change,
    })
}

fn empty_view(dry_run: bool, source: &str, already: bool) -> SettingsImportView {
    SettingsImportView {
        dry_run,
        source: source.into(),
        import_id: None,
        change: None,
        writes: Vec::new(),
        unchanged: Vec::new(),
        conflicts: Vec::new(),
        skipped: Vec::new(),
        restart: Vec::new(),
        already_imported: already,
    }
}

/// The admin's import of `config_settings` after the upgrade
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.7): made once, the first time
/// the admin starts with `_system` rows there; until then each start
/// looks again. Values a service would refuse are left out and named in
/// the import's record, rather than holding the rest back. `None` when
/// there was nothing to do.
pub async fn import_config_settings_once(
    store: &dyn SettingsStore,
    config: &dyn ConfigStore,
    actor: &str,
) -> anyhow::Result<Option<SettingsImportView>> {
    if store.settings_import_done(CONFIG_SETTINGS_ONCE).await? {
        return Ok(None);
    }
    let any = config
        .config_settings_rows()
        .await
        .map_err(|e| anyhow::anyhow!("config_settings: {e}"))?;
    if !any.iter().any(|row| row.tenant_id == "_system") {
        return Ok(None);
    }
    let outcome = run_import(
        store,
        Some(config),
        ImportSource::ConfigSettings { once: true },
        &ImportOptions {
            dry_run: false,
            confirm_lifelines: false,
            strict: false,
            actor: actor.into(),
            request_id: None,
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("{}", e.message()))?;
    Ok((!outcome.view.already_imported).then_some(outcome.view))
}

/// Platform rows under a name a shared key is read by
/// (`fcp_settings::store::SHARED_KEYS`, §2.10, C8b) folded into the
/// shared name, at each admin start: before C8b the events server's
/// signing keys and the public URL were rows of their own. The first value
/// stands; one that disagrees with it is a conflict, settled at `GET
/// /system/settings/conflicts` as any import's. `None` when there was none.
pub async fn fold_shared_keys(
    store: &dyn SettingsStore,
    actor: &str,
) -> anyhow::Result<Option<SettingsImportView>> {
    use fcp_settings::store::SHARED_KEYS;
    let stored = store.list_settings(true).await?;
    let mut values: std::collections::BTreeMap<String, SettingValue> = stored
        .iter()
        .filter(|s| s.address.layer == Layer::Platform)
        .map(|s| (s.address.key.clone(), s.value.clone()))
        .collect();
    let mut writes: Vec<SettingWrite> = Vec::new();
    let mut conflicts: Vec<NewSettingsConflict> = Vec::new();
    let mut folded = Vec::new();
    for (shared, also) in SHARED_KEYS {
        let mut names: Vec<&str> = also.iter().map(|(_, n)| *n).collect();
        names.sort();
        names.dedup();
        for name in names.into_iter().filter(|n| n != shared) {
            let Some(old) = values.remove(name) else {
                continue;
            };
            folded.push(format!("platform {name} → {shared}"));
            writes.push(SettingWrite {
                address: SettingAddress::platform(name),
                value: None,
            });
            match values.get(*shared) {
                Some(have) if have.resolved() == old.resolved() && have.resolved().is_some() => {}
                Some(have) => {
                    let secret = have.is_secret() || old.is_secret();
                    conflicts.push(NewSettingsConflict {
                        address: SettingAddress::platform(shared),
                        secret,
                        kept: if secret { None } else { have.resolved() },
                        seen: ConflictSeen {
                            source: format!("the platform's `{name}`, before it was `{shared}`"),
                            node: None,
                            value: if secret { None } else { old.resolved() },
                        },
                    });
                }
                None => {
                    values.insert(shared.to_string(), old.clone());
                    writes.push(SettingWrite {
                        address: SettingAddress::platform(shared),
                        value: Some(old),
                    });
                }
            }
        }
    }
    if writes.is_empty() {
        return Ok(None);
    }
    let saved = store
        .save_settings_import(&NewSettingsImport {
            source: "shared_keys".into(),
            kind: None,
            node: None,
            once: None,
            change: Some(NewSettingsChange {
                writes,
                actor: actor.into(),
                request_id: None,
                reverts: None,
            }),
            conflicts: conflicts.clone(),
            report: serde_json::json!({ "folded": folded }),
            actor: actor.into(),
        })
        .await?;
    let mut view = empty_view(false, "shared_keys", false);
    view.import_id = saved.as_ref().map(|s| s.id);
    view.change = saved
        .as_ref()
        .and_then(|s| s.change.clone())
        .map(SettingsChangeView::from);
    view.conflicts = conflicts
        .iter()
        .map(|c| SettingsConflictView {
            id: None,
            layer: c.address.layer,
            target: c.address.target.clone(),
            service: c.address.service.clone(),
            key: c.address.key.clone(),
            secret: c.secret,
            kept: c.kept.clone(),
            seen: vec![ConflictSeenView {
                source: c.seen.source.clone(),
                node: None,
                value: c.seen.value.clone(),
            }],
            status: "open".into(),
            import_id: view.import_id,
            found_at: None,
            settled_at: None,
            settled_by: None,
            resolution: None,
            change_id: None,
        })
        .collect();
    view.skipped = folded
        .into_iter()
        .map(|f| SkippedView {
            key: f,
            why: "a shared key's other name, folded into the shared one".into(),
        })
        .collect();
    Ok(Some(view))
}

/// The whole configuration as TOML (`fcp_settings::import::export`).
pub async fn export_settings(
    store: &dyn SettingsStore,
    include_secrets: bool,
) -> Result<rules::Export, ApiError> {
    let stored = store
        .list_settings(include_secrets)
        .await
        .map_err(internal)?;
    let version = store.settings_version().await.map_err(internal)?;
    rules::export(&stored, version, include_secrets).map_err(ApiError::Internal)
}

/// Remove one row, as a change, whatever the catalog now says of its key:
/// the way back in while the admin is down (§2.8). The node's kind is
/// `service`, else the kind its values name.
pub async fn reset_setting(
    store: &dyn SettingsStore,
    key: &str,
    service: Option<&str>,
    node: Option<&str>,
    actor: &str,
) -> Result<SettingsChange, ApiError> {
    let stored = store.list_settings(false).await.map_err(internal)?;
    let address = match (
        service.filter(|s| !s.is_empty()),
        node.filter(|n| !n.is_empty()),
    ) {
        (_, Some(node)) => {
            let kind =
                super::settings::node_kind(service, node, &[], &stored).ok_or_else(|| {
                    ApiError::NotFound(format!("node {node} has no values: name its kind"))
                })?;
            SettingAddress::node(&kind, node, key)
        }
        (Some(kind), None) => SettingAddress::service(kind, key),
        (None, None) => SettingAddress::platform(key),
    };
    if !stored.iter().any(|s| s.address == address) {
        return Err(ApiError::NotFound(format!(
            "{} is not set",
            address.label()
        )));
    }
    store
        .save_settings_change(&NewSettingsChange {
            writes: vec![SettingWrite {
                address,
                value: None,
            }],
            actor: actor.into(),
            request_id: None,
            reverts: None,
        })
        .await
        .map_err(internal)
}

// ─── Requests ────────────────────────────────────────────────────────────

/// An import.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
pub struct SettingsImportInput {
    /// `document`, the only source (the default). `config_settings`, the
    /// store before this one, is no longer read again (v0.25.782): the
    /// admin imported it once at its first start on it.
    #[serde(default)]
    pub from: Option<String>,
    /// The TOML: a service's file (with `kind`, and its `node` when it is
    /// one node's), or an export.
    #[serde(default)]
    pub toml: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub node: Option<String>,
    /// Say what it would do, saving nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Write the admin's own listener and access (§2.8) too.
    #[serde(default)]
    pub confirm_lifelines: bool,
}

/// `?secrets=include`: secrets kept sealed are written in the export.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ExportQuery {
    /// `include` to write sealed secrets; left out (and named in the
    /// header) otherwise. A secret given as a reference is always
    /// written as its reference.
    pub secrets: Option<String>,
}

/// `?status=`: `open` (the default), `settled` or `all`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConflictQuery {
    pub status: Option<String>,
}

/// How to settle a conflict: keep the value in force, or set one (one of
/// the values seen, or any other), checked as any change is.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
pub struct SettleInput {
    /// The value in force stands.
    #[serde(default)]
    pub keep: bool,
    /// The value to set (`null` is a value).
    #[serde(default, deserialize_with = "present")]
    pub value: Option<Value>,
    /// A secret given as a secret-manager reference.
    #[serde(default)]
    pub reference: Option<String>,
    /// The value typed back, for the admin's own lifelines.
    #[serde(default, deserialize_with = "present")]
    pub confirm: Option<Value>,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// A settled conflict, and the change that set its value.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SettledView {
    pub conflict: SettingsConflictView,
    pub change: Option<SettingsChangeView>,
}

// ─── Handlers ────────────────────────────────────────────────────────────

/// GET /system/settings/export — the whole configuration as one TOML
/// document, a table per layer, that `POST /import` takes back.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/export",
    tag = "settings",
    operation_id = "settings_export",
    params(ExportQuery),
    responses(
        (status = 200, description = "The settings as TOML", content_type = "application/toml", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn export(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<ExportQuery>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let include = match q.secrets.as_deref() {
        None | Some("") | Some("omit") => false,
        Some("include") => true,
        Some(other) => {
            return Err(bad(format!(
                "secrets is `include` or `omit`, not `{other}`"
            )))
        }
    };
    let out = export_settings(settings_store(&state)?.as_ref(), include).await?;
    let mut response = (
        [
            (header::CONTENT_TYPE, "application/toml; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"fcp-settings.toml\"",
            ),
        ],
        out.toml,
    )
        .into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(serde_json::json!({
            "secrets": if include { "include" } else { "omit" },
            "omitted": out.omitted.len(),
        })));
    Ok(response)
}

/// POST /system/settings/import — a service's file or an export: what
/// differs from the defaults set by §2.7's rules, conflicts recorded, all
/// saved as one change.
#[utoipa::path(
    post,
    path = "/api/v1/system/settings/import",
    tag = "settings",
    operation_id = "settings_import",
    request_body = SettingsImportInput,
    responses(
        (status = 200, description = "Imported, or what would be", body = SettingsImportView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn import(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Json(input): Json<SettingsImportInput>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let store = settings_store(&state)?;
    let source = match input.from.as_deref().unwrap_or("document") {
        "document" => ImportSource::Document {
            text: input
                .toml
                .as_deref()
                .ok_or_else(|| bad("give the document in `toml`".into()))?,
            kind: input.kind.as_deref(),
            node: input.node.as_deref(),
        },
        "config_settings" => {
            return Err(bad(
                "`config_settings` is no longer read: the admin imported it once at its first \
                 start on it (v0.25.782)"
                    .into(),
            ))
        }
        other => return Err(bad(format!("`from` is `document`, not `{other}`"))),
    };
    let outcome = run_import(
        store.as_ref(),
        None,
        source,
        &ImportOptions {
            dry_run: input.dry_run,
            confirm_lifelines: input.confirm_lifelines,
            strict: true,
            actor: identity.actor(),
            request_id: super::settings::request_id(&headers),
        },
    )
    .await?;
    let detail = match &outcome.change {
        Some(change) => {
            announce(&state, change, &outcome.view.restart, None).await;
            let mut d = change_detail(change, &outcome.view.restart, None);
            d["import"] = serde_json::json!(outcome.view.import_id);
            d["conflicts"] = serde_json::json!(outcome.view.conflicts.len());
            d
        }
        None => serde_json::json!({
            "import": outcome.view.import_id,
            "dry_run": outcome.view.dry_run,
            "conflicts": outcome.view.conflicts.len(),
        }),
    };
    let mut response = Json(outcome.view).into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(detail));
    Ok(response)
}

/// GET /system/settings/conflicts — what imports found that disagrees
/// with the value in force, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/system/settings/conflicts",
    tag = "settings",
    operation_id = "settings_conflicts",
    params(ConflictQuery, PageQuery),
    responses(
        (status = 200, description = "OK", body = Page<SettingsConflictView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn conflicts(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<ConflictQuery>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<SettingsConflictView>>, ApiError> {
    require_platform(&identity)?;
    let store = settings_store(&state)?;
    let (open_only, settled_only) = match q.status.as_deref().unwrap_or("open") {
        "open" => (true, false),
        "settled" => (false, true),
        "all" => (false, false),
        other => {
            return Err(bad(format!(
                "status is `open`, `settled` or `all`, not `{other}`"
            )))
        }
    };
    let all = store
        .list_settings_conflicts(open_only)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|c| !settled_only || !c.open)
        .map(SettingsConflictView::from)
        .collect();
    Ok(Json(crate::page::paginate(
        all,
        &page,
        crate::page::Order::Descending,
        |c: &SettingsConflictView| format!("{:020}", c.id.unwrap_or_default()),
    )?))
}

/// POST /system/settings/conflicts/{id}/settle — keep the value in force,
/// or set another as a change (checked as any change is).
#[utoipa::path(
    post,
    path = "/api/v1/system/settings/conflicts/{id}/settle",
    tag = "settings",
    operation_id = "settings_settle_conflict",
    params(("id" = i64, Path, description = "The conflict's number")),
    request_body = SettleInput,
    responses(
        (status = 200, description = "Settled", body = SettledView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn settle(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<SettleInput>,
) -> Result<Response, ApiError> {
    require_platform(&identity)?;
    let store = settings_store(&state)?;
    let conflict = store
        .get_settings_conflict(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("No conflict {id}")))?;
    if !conflict.open {
        return Err(ApiError::Conflict(format!("Conflict {id} is settled")));
    }
    let setting = input.value.is_some() || input.reference.is_some();
    if input.keep == setting {
        return Err(bad(
            "settle with `keep`, or with a `value` (or `reference`), not both".into(),
        ));
    }
    let actor = identity.actor();
    let (change, detail) = if setting {
        let a = &conflict.address;
        let checked = check_change(
            &state,
            &[SettingChangeInput {
                layer: a.layer,
                target: (a.layer == Layer::Node).then(|| a.target.clone()),
                service: (a.layer != Layer::Platform).then(|| a.service.clone()),
                key: a.key.clone(),
                value: input.value.clone(),
                reference: input.reference.clone(),
                remove: false,
                confirm: input.confirm.clone(),
            }],
        )
        .await?;
        let (change, restart) = commit_checked(&state, &identity, &headers, checked, None).await?;
        let mut d = change_detail(&change, &restart, None);
        d["conflict"] = serde_json::json!(id);
        (Some(change), d)
    } else {
        (
            None,
            serde_json::json!({ "conflict": id, "resolution": "keep" }),
        )
    };
    let settled = store
        .settle_settings_conflict(
            id,
            &actor,
            if setting { "value" } else { "keep" },
            change.as_ref().map(|c| c.id),
        )
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::Conflict(format!("Conflict {id} was settled meanwhile")))?;
    let mut response = Json(SettledView {
        conflict: settled.into(),
        change: change.map(SettingsChangeView::from),
    })
    .into_response();
    response
        .extensions_mut()
        .insert(crate::audit::AuditDetail(detail));
    Ok(response)
}
