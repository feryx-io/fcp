//! Configuration management API endpoints.
//!
//! Provides REST endpoints for CRUD operations on database-backed config
//! entries, plus audit log access and validation.

use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use crate::auth::{can_access_all_tenants, AuthIdentity, TenantContext};
use crate::error::ApiError;
use crate::state::ApiState;

// ── Helpers ──────────────────────────────────────────────────────────────────

fn get_store(
    state: &ApiState,
) -> Result<&std::sync::Arc<dyn fcp_core::config_store::ConfigStore>, ApiError> {
    state
        .config_store
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("config store not available".into()))
}

fn scoped_config_tenant_id(
    tenant: &TenantContext,
    identity: Option<&AuthIdentity>,
    requested_tenant_id: Option<&str>,
) -> String {
    // The platform's administrators reach any tenant's config and the
    // services' own (`_system`); anyone else only their tenant's, whatever
    // tenant they name.
    if can_access_all_tenants(identity) {
        return requested_tenant_id.unwrap_or("_system").to_string();
    }
    tenant.0.to_string()
}

// ── Request/Response Types ───────────────────────────────────────────────────

#[derive(Debug, Deserialize, utoipa::ToSchema, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListConfigsQuery {
    pub service: Option<String>,
    pub tenant_id: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[schema(as = config::AuditLogQuery)]
pub struct AuditLogQuery {
    /// One service's changes; every service's without it.
    pub service: Option<String>,
    /// One section's changes.
    pub section: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConfigEntryResponse {
    pub service: String,
    pub section: String,
    pub tenant_id: String,
    /// A configuration section: a JSON object.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub value: serde_json::Value,
    pub version: i64,
    pub updated_at: String,
    pub updated_by: Option<String>,
}

impl From<fcp_core::config_store::ConfigEntry> for ConfigEntryResponse {
    fn from(e: fcp_core::config_store::ConfigEntry) -> Self {
        Self {
            service: e.service,
            section: e.section,
            tenant_id: e.tenant_id,
            value: e.value,
            version: e.version,
            updated_at: e.updated_at.to_rfc3339(),
            updated_by: e.updated_by,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AuditEntryResponse {
    pub id: i64,
    pub service: String,
    pub section: String,
    pub tenant_id: String,
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub old_value: Option<serde_json::Value>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub new_value: serde_json::Value,
    pub changed_by: Option<String>,
    pub changed_at: String,
    pub version: i64,
}

impl From<fcp_core::config_store::AuditEntry> for AuditEntryResponse {
    fn from(e: fcp_core::config_store::AuditEntry) -> Self {
        Self {
            id: e.id,
            service: e.service,
            section: e.section,
            tenant_id: e.tenant_id,
            old_value: e.old_value,
            new_value: e.new_value,
            changed_by: e.changed_by,
            changed_at: e.changed_at.to_rfc3339(),
            version: e.version,
        }
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateConfigRequest {
    /// A configuration section: a JSON object.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub value: serde_json::Value,
    #[serde(default = "default_tenant_id")]
    pub tenant_id: String,
    // Ignored: who made a change is the signed-in caller
    // (docs/CONFIGURATION_IN_DATABASE.md §1.2, item 8). Kept so a client
    // that still sends it is not refused.
    pub updated_by: Option<String>,
}

/// What is wrong with a section as it would be stored: not a table,
/// empty, or holding what every node keeps from its own file and never
/// reads from the store — a node's own settings and secrets
/// (`fcp_core::split_section`).
fn section_problems(value: &serde_json::Value) -> Vec<String> {
    let Some(obj) = value.as_object() else {
        return vec!["config value must be a JSON object".to_string()];
    };
    if obj.is_empty() {
        return vec!["config value must not be empty".to_string()];
    }
    let (_, own) = fcp_core::split_section(value);
    let mut keys = Vec::new();
    own_keys(&own, "", &mut keys);
    keys.into_iter()
        .map(|key| {
            format!(
                "{key} is a node's own setting or a secret: each node takes it from its own \
                 file or environment, never from here"
            )
        })
        .collect()
}

fn own_keys(value: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(obj) = value.as_object() {
        for (key, item) in obj {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match item.as_object() {
                Some(inner) if !inner.is_empty() => own_keys(item, &path, out),
                _ => out.push(path),
            }
        }
    }
}

fn default_tenant_id() -> String {
    "_system".to_string()
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct UpdateConfigResponse {
    pub version: i64,
    pub service: String,
    pub section: String,
    pub tenant_id: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeleteConfigResponse {
    pub deleted: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ValidateConfigResponse {
    pub valid: bool,
    pub errors: Vec<String>,
}

// ── Query params for section-level endpoints ─────────────────────────────────

#[derive(Debug, Deserialize, utoipa::ToSchema, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SectionQuery {
    #[serde(default = "default_tenant_id")]
    pub tenant_id: String,
}

// ── Through the settings store (docs/CONFIGURATION_IN_DATABASE.md C2b) ─────
//
// For one release these routes read and write through the settings store
// as well as `config_settings`. A `_system` section a service reads
// (`fcp_settings::import::CONFIG_SECTIONS`) is its key in the kind's file:
// - read: the row, with the values the settings resolve to for the kind
//   laid over it (a section with settings and no row is made from them);
// - written: each key that differs from the value in force saved as one
//   settings change, at its scope's layer (a platform key at the
//   platform's), checked as any change is; a key the section leaves out
//   that the kind's layer holds removed; then the row, as before, since
//   the nodes read `config_settings` until they move to the store (C3,
//   C5–C8);
// - deleted: the kind's values under the section removed as a change,
//   and the row.
// A tenant's rows, and sections no service reads, stay on
// `config_settings` alone: settings have no tenant layer.

use fcp_core::settings::{Layer, SettingsStore, StoredSetting};
use fcp_settings::import::{config_section, config_sections_of, value_at};
use fcp_settings::Scope;

fn mapped(service: &str, section: &str, tenant_id: &str) -> Option<(&'static str, &'static str)> {
    (tenant_id == "_system")
        .then(|| config_section(service, section))
        .flatten()
}

/// `over` laid on `base`, tables merged key by key.
fn lay_over(base: &mut serde_json::Value, over: &serde_json::Value) {
    match (base, over) {
        (serde_json::Value::Object(b), serde_json::Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => lay_over(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, o) => *b = o.clone(),
    }
}

/// What the settings resolve a section to for its kind: the values (no
/// secret) and the rows they come from.
struct Overlay {
    value: serde_json::Value,
    rows: Vec<StoredSetting>,
}

fn overlay_of(kind: &str, prefix: &str, stored: &[StoredSetting]) -> Option<Overlay> {
    let catalog = super::settings::catalog().ok()?;
    let (service, keys) = catalog.service(kind)?;
    let rows = super::settings::rows_of(stored);
    let resolved = fcp_settings::store::resolve(service, keys, &rows, None);
    let value = value_at(&resolved.config, prefix)?.clone();
    if value.as_object().is_none_or(|m| m.is_empty()) {
        return None;
    }
    let under = format!("{prefix}.");
    let rows = resolved
        .sources
        .iter()
        .filter(|(k, _)| k.starts_with(&under))
        .filter_map(|(k, src)| {
            let named = match src.layer {
                Layer::Platform => fcp_settings::store::platform_name(kind, k),
                _ => k.as_str(),
            };
            stored.iter().find(|s| {
                s.address.key == named
                    && s.address.layer == src.layer
                    && s.address.target == src.target
                    && (src.layer == Layer::Platform || s.address.service == kind)
            })
        })
        .cloned()
        .collect();
    Some(Overlay { value, rows })
}

fn settings_of(state: &ApiState) -> Option<&std::sync::Arc<dyn SettingsStore>> {
    state.storage.as_ref().and_then(|s| s.settings_store())
}

async fn stored_settings(state: &ApiState) -> Result<Vec<StoredSetting>, ApiError> {
    match settings_of(state) {
        Some(store) => store
            .list_settings(false)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to read settings: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// A row with the settings laid over it.
fn with_settings(
    mut entry: fcp_core::config_store::ConfigEntry,
    stored: &[StoredSetting],
) -> fcp_core::config_store::ConfigEntry {
    if let Some((kind, prefix)) = mapped(&entry.service, &entry.section, &entry.tenant_id) {
        if let Some(o) = overlay_of(kind, prefix, stored) {
            lay_over(&mut entry.value, &o.value);
        }
    }
    entry
}

/// A section the settings hold and `config_settings` does not.
fn from_settings(
    service: &str,
    section: &str,
    stored: &[StoredSetting],
) -> Option<fcp_core::config_store::ConfigEntry> {
    let (kind, prefix) = mapped(service, section, "_system")?;
    let o = overlay_of(kind, prefix, stored)?;
    let newest = o.rows.iter().max_by_key(|r| r.version)?;
    Some(fcp_core::config_store::ConfigEntry {
        service: service.to_string(),
        section: section.to_string(),
        tenant_id: "_system".into(),
        value: o.value,
        version: newest.version,
        updated_at: chrono::DateTime::<chrono::Utc>::from(newest.updated_at),
        updated_by: Some(newest.updated_by.clone()),
    })
}

/// The rows of `service` (every service's, without one), with the
/// settings laid over them, and the sections the settings alone hold.
fn merged_entries(
    entries: Vec<fcp_core::config_store::ConfigEntry>,
    service: Option<&str>,
    tenant_id: &str,
    stored: &[StoredSetting],
) -> Vec<fcp_core::config_store::ConfigEntry> {
    let mut out: Vec<_> = entries
        .into_iter()
        .map(|e| with_settings(e, stored))
        .collect();
    if tenant_id != "_system" {
        return out;
    }
    let sections: Vec<(String, &'static str)> = match service {
        Some(svc) => config_sections_of(svc)
            .into_iter()
            .map(|(sec, _, _)| (svc.to_string(), sec))
            .collect(),
        None => fcp_settings::import::CONFIG_SECTIONS
            .iter()
            .map(|(svc, sec, _, _)| (svc.to_string(), *sec))
            .collect(),
    };
    for (svc, sec) in sections {
        if out.iter().any(|e| e.service == svc && e.section == sec) {
            continue;
        }
        if let Some(e) = from_settings(&svc, sec, stored) {
            out.push(e);
        }
    }
    out
}

/// The settings change a section written whole makes: each key that
/// differs from the value in force, and the kind's own values the section
/// leaves out removed. Secrets the section leaves out are kept.
fn section_changes(
    kind: &str,
    prefix: &str,
    value: &serde_json::Value,
    stored: &[StoredSetting],
) -> Result<Vec<super::settings::SettingChangeInput>, ApiError> {
    let catalog = super::settings::catalog()?;
    let Some((service, keys)) = catalog.service(kind) else {
        return Ok(Vec::new());
    };
    let rows = super::settings::rows_of(stored);
    let resolved = fcp_settings::store::resolve(service, keys, &rows, None);
    let defaults = service.defaults();
    let under = format!("{prefix}.");
    let mut inputs = Vec::new();
    for k in keys.iter().filter(|k| k.key.starts_with(&under)) {
        let within = &k.key[under.len()..];
        let platform = k.scope == Scope::Platform;
        let input = |value, remove| super::settings::SettingChangeInput {
            layer: if platform {
                Layer::Platform
            } else {
                Layer::Service
            },
            target: None,
            service: (!platform).then(|| kind.to_string()),
            key: if platform {
                fcp_settings::store::platform_name(kind, &k.key).to_string()
            } else {
                k.key.clone()
            },
            value,
            reference: None,
            remove,
            confirm: None,
        };
        match value_at(value, within) {
            Some(v) => {
                let in_force = value_at(&resolved.config, &k.key)
                    .cloned()
                    .or_else(|| match &defaults {
                        Some(d) => value_at(d, &k.key).cloned(),
                        None => k.schema.get("default").cloned(),
                    })
                    .unwrap_or(serde_json::Value::Null);
                if *v != in_force {
                    inputs.push(input(Some(v.clone()), false));
                }
            }
            None if !platform && !k.secret => {
                let own = stored.iter().any(|s| {
                    s.address.layer == Layer::Service
                        && s.address.service == kind
                        && s.address.key == k.key
                });
                if own {
                    inputs.push(input(None, true));
                }
            }
            None => {}
        }
    }
    Ok(inputs)
}

/// Save a section's settings change, when it makes one.
async fn save_section(
    state: &ApiState,
    headers: &axum::http::HeaderMap,
    identity: Option<&AuthIdentity>,
    inputs: Vec<super::settings::SettingChangeInput>,
) -> Result<(), ApiError> {
    if inputs.is_empty() || settings_of(state).is_none() {
        return Ok(());
    }
    let checked = super::settings::check_change(state, &inputs).await?;
    let identity = identity.cloned().unwrap_or(AuthIdentity::StaticToken);
    super::settings::commit_checked(state, &identity, headers, checked, None).await?;
    Ok(())
}

// ── Handlers ─────────────────────────────────────────────────────────────────

/// GET /api/v1/config -- list all config entries
#[utoipa::path(
    get,
    path = "/api/v1/config",
    tag = "config",
    operation_id = "config_list_configs",
    params(ListConfigsQuery, crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<ConfigEntryResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_configs(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Query(params): Query<ListConfigsQuery>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<Json<crate::page::Page<ConfigEntryResponse>>, ApiError> {
    let store = get_store(&state)?;
    let tid = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        params.tenant_id.as_deref(),
    );
    let entries = store
        .list_configs(params.service.as_deref(), Some(&tid))
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list configs: {e}")))?;
    let stored = stored_settings(&state).await?;
    let entries = merged_entries(entries, params.service.as_deref(), &tid, &stored);

    Ok(Json(crate::page::paginate(
        entries.into_iter().map(Into::into).collect(),
        &page,
        crate::page::Order::Ascending,
        |r: &ConfigEntryResponse| format!("{}/{}", r.service, r.section),
    )?))
}

/// GET /api/v1/config/:service -- list sections for a service
#[utoipa::path(
    get,
    path = "/api/v1/config/{service}",
    tag = "config",
    operation_id = "config_list_service_config",
    params(("service" = String, Path), SectionQuery, crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<ConfigEntryResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_service_config(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Path(service): Path<String>,
    Query(params): Query<SectionQuery>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<Json<crate::page::Page<ConfigEntryResponse>>, ApiError> {
    let store = get_store(&state)?;
    let scoped_tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&params.tenant_id),
    );
    let entries = store
        .get_service_config(&service, &scoped_tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get service config: {e}")))?;
    let stored = stored_settings(&state).await?;
    let entries = merged_entries(entries, Some(&service), &scoped_tenant_id, &stored);

    Ok(Json(crate::page::paginate(
        entries.into_iter().map(Into::into).collect(),
        &page,
        crate::page::Order::Ascending,
        |r: &ConfigEntryResponse| format!("{}/{}", r.service, r.section),
    )?))
}

/// GET /api/v1/config/:service/:section -- get specific section
#[utoipa::path(
    get,
    path = "/api/v1/config/{service}/{section}",
    tag = "config",
    operation_id = "config_get_config",
    params(("service" = String, Path), ("section" = String, Path), SectionQuery),
    responses(
        (status = 200, description = "OK", body = ConfigEntryResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_config(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Path((service, section)): Path<(String, String)>,
    Query(params): Query<SectionQuery>,
) -> Result<Json<ConfigEntryResponse>, ApiError> {
    let store = get_store(&state)?;
    let scoped_tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&params.tenant_id),
    );
    let stored = stored_settings(&state).await?;
    let entry = store
        .get_config(&service, &section, &scoped_tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get config: {e}")))?
        .map(|e| with_settings(e, &stored))
        .or_else(|| {
            (scoped_tenant_id == "_system")
                .then(|| from_settings(&service, &section, &stored))
                .flatten()
        })
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "config not found: {service}/{section} (tenant: {})",
                scoped_tenant_id
            ))
        })?;

    Ok(Json(entry.into()))
}

/// PUT /api/v1/config/:service/:section -- update/create section
#[utoipa::path(
    put,
    path = "/api/v1/config/{service}/{section}",
    tag = "config",
    operation_id = "config_update_config",
    params(("service" = String, Path), ("section" = String, Path)),
    request_body = UpdateConfigRequest,
    responses(
        (status = 200, description = "OK", body = UpdateConfigResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_config(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Path((service, section)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
    Json(req): Json<UpdateConfigRequest>,
) -> Result<Json<UpdateConfigResponse>, ApiError> {
    let store = get_store(&state)?;
    let tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&req.tenant_id),
    );

    let problems = section_problems(&req.value);
    if !problems.is_empty() {
        return Err(ApiError::BadRequest(problems.join("; ")));
    }
    if let Some((kind, prefix)) = mapped(&service, &section, &tenant_id) {
        let stored = stored_settings(&state).await?;
        let inputs = section_changes(kind, prefix, &req.value, &stored)?;
        save_section(
            &state,
            &headers,
            identity.as_ref().map(|ext| &ext.0),
            inputs,
        )
        .await?;
    }
    let actor = identity.as_ref().map(|ext| ext.0.actor());

    let version = store
        .set_config(&service, &section, &tenant_id, req.value, actor.as_deref())
        .await
        .map_err(|e| ApiError::Internal(format!("failed to set config: {e}")))?;

    Ok(Json(UpdateConfigResponse {
        version,
        service,
        section,
        tenant_id,
    }))
}

/// DELETE /api/v1/config/:service/:section -- delete config entry
#[utoipa::path(
    delete,
    path = "/api/v1/config/{service}/{section}",
    tag = "config",
    operation_id = "config_delete_config",
    params(("service" = String, Path), ("section" = String, Path), SectionQuery),
    responses(
        (status = 200, description = "OK", body = DeleteConfigResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_config(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Path((service, section)): Path<(String, String)>,
    Query(params): Query<SectionQuery>,
    headers: axum::http::HeaderMap,
) -> Result<Json<DeleteConfigResponse>, ApiError> {
    let store = get_store(&state)?;
    let scoped_tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&params.tenant_id),
    );
    let mut removed = false;
    if let Some((kind, prefix)) = mapped(&service, &section, &scoped_tenant_id) {
        let under = format!("{prefix}.");
        let inputs: Vec<_> = stored_settings(&state)
            .await?
            .into_iter()
            .filter(|s| {
                s.address.layer == Layer::Service
                    && s.address.service == kind
                    && s.address.key.starts_with(&under)
                    && !s.value.is_secret()
            })
            .map(|s| super::settings::SettingChangeInput {
                layer: Layer::Service,
                target: None,
                service: Some(kind.to_string()),
                key: s.address.key,
                value: None,
                reference: None,
                remove: true,
                confirm: None,
            })
            .collect();
        removed = !inputs.is_empty();
        save_section(
            &state,
            &headers,
            identity.as_ref().map(|ext| &ext.0),
            inputs,
        )
        .await?;
    }
    let deleted = store
        .delete_config(&service, &section, &scoped_tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to delete config: {e}")))?;

    Ok(Json(DeleteConfigResponse {
        deleted: deleted || removed,
    }))
}

/// GET /api/v1/config/audit -- the configuration's changes, newest first:
/// one service's, or every service's without `service` (#342).
#[utoipa::path(
    get,
    path = "/api/v1/config/audit",
    tag = "config",
    operation_id = "config_get_audit_log",
    params(AuditLogQuery, crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<AuditEntryResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_audit_log(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Query(params): Query<AuditLogQuery>,
    Query(page): Query<crate::page::PageQuery>,
) -> Result<Json<crate::page::Page<AuditEntryResponse>>, ApiError> {
    let store = get_store(&state)?;

    let service = params.service.as_deref().filter(|s| !s.is_empty());
    let tenant_id = scoped_config_tenant_id(&tenant, identity.as_ref().map(|ext| &ext.0), None);

    // A section's history: the newest 500 changes are the whole of it for
    // a long time.
    let entries = store
        .get_audit_log(service, &tenant_id, params.section.as_deref(), 500)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get audit log: {e}")))?;

    Ok(Json(crate::page::paginate(
        entries.into_iter().map(Into::into).collect(),
        &page,
        crate::page::Order::Descending,
        |r: &AuditEntryResponse| format!("{:020}", r.id),
    )?))
}

/// POST /api/v1/config/:service/:section/validate -- validate without saving
#[utoipa::path(
    post,
    path = "/api/v1/config/{service}/{section}/validate",
    tag = "config",
    operation_id = "config_validate_config",
    params(("service" = String, Path), ("section" = String, Path)),
    request_body = UpdateConfigRequest,
    responses(
        (status = 200, description = "OK", body = ValidateConfigResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn validate_config(
    State(state): State<ApiState>,
    tenant: TenantContext,
    identity: Option<Extension<AuthIdentity>>,
    Path((service, section)): Path<(String, String)>,
    Json(req): Json<UpdateConfigRequest>,
) -> Result<Json<ValidateConfigResponse>, ApiError> {
    let mut errors = section_problems(&req.value);
    let tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&req.tenant_id),
    );
    if let (true, Some((kind, prefix))) = (
        errors.is_empty() && settings_of(&state).is_some(),
        mapped(&service, &section, &tenant_id),
    ) {
        let stored = stored_settings(&state).await?;
        let inputs = section_changes(kind, prefix, &req.value, &stored)?;
        if !inputs.is_empty() {
            errors.extend(
                super::settings::check_change(&state, &inputs)
                    .await?
                    .problems,
            );
        }
    }

    Ok(Json(ValidateConfigResponse {
        valid: errors.is_empty(),
        errors,
    }))
}

#[cfg(test)]
mod tests {
    use super::section_problems;
    use serde_json::json;

    #[test]
    fn a_section_holding_a_node_setting_or_a_secret_is_refused() {
        assert!(section_problems(&json!({"jitter_ms": 40, "max_tokens": 100})).is_empty());
        let problems = section_problems(&json!({
            "jitter_ms": 40,
            "rtp_port_start": 20000,
            "archive": {"secret_key": "x", "bucket": "b"},
        }));
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[0].starts_with("archive.secret_key "),
            "{problems:?}"
        );
        assert!(problems[1].starts_with("rtp_port_start "), "{problems:?}");
        assert_eq!(section_problems(&json!([])).len(), 1);
        assert_eq!(section_problems(&json!({})).len(), 1);
    }
}
