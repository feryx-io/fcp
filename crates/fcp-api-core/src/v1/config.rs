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
    let entry = store
        .get_config(&service, &section, &scoped_tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get config: {e}")))?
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
) -> Result<Json<DeleteConfigResponse>, ApiError> {
    let store = get_store(&state)?;
    let scoped_tenant_id = scoped_config_tenant_id(
        &tenant,
        identity.as_ref().map(|ext| &ext.0),
        Some(&params.tenant_id),
    );
    let deleted = store
        .delete_config(&service, &section, &scoped_tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to delete config: {e}")))?;

    Ok(Json(DeleteConfigResponse { deleted }))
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
    Path((_service, _section)): Path<(String, String)>,
    Json(req): Json<UpdateConfigRequest>,
) -> Result<Json<ValidateConfigResponse>, ApiError> {
    let errors = section_problems(&req.value);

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
