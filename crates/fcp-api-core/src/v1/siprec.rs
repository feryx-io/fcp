//! The platform's SIPREC recording servers and selective recording rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d3): what `[core.siprec] servers`
//! and `rules` held. Every SBC records to the servers, by priority, the
//! calls its own `[core.siprec] policy` selects (`All`, or `Selective` by
//! these rules). A platform administrator's: each SBC reads them again on
//! the change's announcement and on a backstop.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::siprec::{RecordingServer, SelectiveRecordingRule, SiprecEntry, StoredSiprec};
use fcp_core::storage::TrunkStore;
use fcp_core::TenantId;
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// What an SBC's SIPREC refresh listens for (`fcp_sbc_core::SIPREC_ENTITY`).
const ENTITY: &str = "siprec";

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

fn storage(state: &ApiState) -> Result<&std::sync::Arc<fcp_core::DynStorage>, ApiError> {
    state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("SIPREC servers and rules are kept in the database".into())
    })
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(format!("siprec: {e}"))
}

/// Everything about `entry` an SBC would refuse, before it is kept: what
/// the types check, and a rule's patterns compiled as the SBC compiles
/// them.
pub fn check(entry: &SiprecEntry, context: &str) -> Result<(), String> {
    match entry {
        SiprecEntry::Server(server) => server.validate(context),
        SiprecEntry::Rule(rule) => {
            rule.validate(context)?;
            for (field, pattern) in [
                ("caller_pattern", &rule.caller_pattern),
                ("callee_pattern", &rule.callee_pattern),
            ] {
                if let Some(pattern) = pattern {
                    regex::Regex::new(pattern).map_err(|e| {
                        format!(
                            "{context} {:?} {field}: the pattern does not compile: {e}",
                            rule.name
                        )
                    })?;
                }
            }
            Ok(())
        }
    }
}

async fn announce(state: &ApiState, id: &str) {
    state
        .publish_event(PlatformEvent::System(SystemEvent::ConfigChanged {
            entity_type: ENTITY.to_string(),
            entity_id: id.to_string(),
            tenant_id: TenantId::nil(),
            timestamp: SystemTime::now(),
        }))
        .await;
}

/// The row `id`, if it is of `kind`.
async fn by_id(
    storage: &fcp_core::DynStorage,
    id: &str,
    kind: &str,
) -> Result<StoredSiprec, ApiError> {
    storage
        .get_siprec(id)
        .await
        .map_err(internal)?
        .filter(|s| s.entry.kind() == kind)
        .ok_or_else(|| ApiError::NotFound(format!("SIPREC {kind} {id} not found")))
}

/// Check `stored` and keep it, refusing a name another of its kind has
/// (409).
async fn save(storage: &fcp_core::DynStorage, stored: &StoredSiprec) -> Result<(), ApiError> {
    check(&stored.entry, &format!("SIPREC {}", stored.entry.kind()))
        .map_err(ApiError::BadRequest)?;
    let taken = storage
        .list_siprec()
        .await
        .map_err(internal)?
        .into_iter()
        .any(|r| {
            r.id != stored.id
                && r.entry.kind() == stored.entry.kind()
                && r.entry.name() == stored.entry.name()
        });
    if taken {
        return Err(ApiError::Conflict(format!(
            "A SIPREC {} named {:?} exists",
            stored.entry.kind(),
            stored.entry.name()
        )));
    }
    storage.put_siprec(stored).await.map_err(internal)
}

async fn list_of(
    storage: &fcp_core::DynStorage,
    kind: &str,
) -> Result<Vec<StoredSiprec>, ApiError> {
    Ok(storage
        .list_siprec()
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|s| s.entry.kind() == kind)
        .collect())
}

async fn remove(state: &ApiState, id: &str, kind: &str) -> Result<StatusCode, ApiError> {
    let storage = storage(state)?;
    by_id(storage, id, kind).await?;
    storage.delete_siprec(id).await.map_err(internal)?;
    announce(state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ── Servers ──────────────────────────────────────────────────────────────

/// A recording server as the API shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SiprecServerResponse {
    pub id: String,
    pub name: String,
    /// `sip:` or `sips:`.
    pub uri: String,
    pub enabled: bool,
    /// Lower is tried first.
    pub priority: u32,
    /// A call recorded to SIPREC ends when no server takes it.
    pub required: bool,
    /// `auto`: SRTP over TLS, plain RTP otherwise. `required`: never plain.
    pub srtp: fcp_core::siprec::SiprecSrtp,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl SiprecServerResponse {
    fn new(stored: StoredSiprec) -> Option<Self> {
        let SiprecEntry::Server(s) = stored.entry else {
            return None;
        };
        Some(Self {
            id: stored.id,
            name: s.name,
            uri: s.uri,
            enabled: s.enabled,
            priority: s.priority,
            required: s.required,
            srtp: s.srtp,
            created_at: secs(stored.created_at),
            updated_at: secs(stored.updated_at),
        })
    }
}

/// A recording server, whole: a `PUT` replaces it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SiprecServerRequest {
    pub name: String,
    /// `sip:` or `sips:`.
    pub uri: String,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Lower is tried first. Default 1.
    #[serde(default)]
    pub priority: Option<u32>,
    /// End a call recorded to SIPREC when no server takes it (fail
    /// closed). Default false: the call goes on unrecorded.
    #[serde(default)]
    pub required: Option<bool>,
    /// `auto` (the default): SRTP to a server reached over TLS (`sips:` or
    /// `;transport=tls`), plain RTP otherwise. `required`: never plain,
    /// and only for a server reached over TLS.
    #[serde(default)]
    pub srtp: Option<fcp_core::siprec::SiprecSrtp>,
}

impl SiprecServerRequest {
    fn into_entry(self) -> SiprecEntry {
        SiprecEntry::Server(RecordingServer {
            name: self.name.trim().to_string(),
            uri: self.uri.trim().to_string(),
            enabled: self.enabled.unwrap_or(true),
            priority: self.priority.unwrap_or(1),
            required: self.required.unwrap_or(false),
            srtp: self.srtp.unwrap_or_default(),
        })
    }
}

/// GET /api/v1/system/siprec/servers — by priority, then name.
#[utoipa::path(
    get,
    path = "/api/v1/system/siprec/servers",
    tag = "trunks",
    operation_id = "siprec_servers_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SiprecServerResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_servers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let servers: Vec<SiprecServerResponse> = list_of(storage(&state)?, "server")
        .await?
        .into_iter()
        .filter_map(SiprecServerResponse::new)
        .collect();
    Ok(Json(crate::page::paginate(
        servers,
        &page,
        crate::page::Order::Ascending,
        |s| format!("{:010}/{}/{}", s.priority, s.name, s.id),
    )?))
}

/// GET /api/v1/system/siprec/servers/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "siprec_servers_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_server(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let stored = by_id(storage(&state)?, &id, "server").await?;
    Ok(Json(SiprecServerResponse::new(stored)))
}

/// POST /api/v1/system/siprec/servers — 409 when the name is taken.
#[utoipa::path(
    post,
    path = "/api/v1/system/siprec/servers",
    tag = "trunks",
    operation_id = "siprec_servers_create",
    request_body = SiprecServerRequest,
    responses(
        (status = 201, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_server(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<SiprecServerRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let stored = StoredSiprec::new(req.into_entry());
    save(storage(&state)?, &stored).await?;
    announce(&state, &stored.id).await;
    Ok((StatusCode::CREATED, Json(SiprecServerResponse::new(stored))))
}

/// PUT /api/v1/system/siprec/servers/{id} — replaces it whole.
#[utoipa::path(
    put,
    path = "/api/v1/system/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "siprec_servers_update",
    params(("id" = String, Path)),
    request_body = SiprecServerRequest,
    responses(
        (status = 200, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_server(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<SiprecServerRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut stored = by_id(storage, &id, "server").await?;
    stored.entry = req.into_entry();
    stored.updated_at = SystemTime::now();
    save(storage, &stored).await?;
    announce(&state, &stored.id).await;
    Ok(Json(SiprecServerResponse::new(stored)))
}

/// DELETE /api/v1/system/siprec/servers/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "siprec_servers_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_server(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    remove(&state, &id, "server").await
}

// ── Rules ────────────────────────────────────────────────────────────────

/// Which calls a rule matches by direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SiprecDirection {
    Inbound,
    Outbound,
}

impl SiprecDirection {
    fn as_str(self) -> &'static str {
        match self {
            SiprecDirection::Inbound => "inbound",
            SiprecDirection::Outbound => "outbound",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "inbound" => Some(SiprecDirection::Inbound),
            "outbound" => Some(SiprecDirection::Outbound),
            _ => None,
        }
    }
}

/// A selective recording rule as the API shows it. Under a `Selective`
/// policy a call is recorded when an enabled rule matches it: every filter
/// a rule sets must match, an unset one matches every call.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SiprecRuleResponse {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// A regular expression matched against the caller (From).
    pub caller_pattern: Option<String>,
    /// A regular expression matched against the callee (To).
    pub callee_pattern: Option<String>,
    /// The trunks whose calls it matches; unset is any call, with a trunk
    /// or not.
    pub trunk_names: Option<Vec<String>>,
    pub direction: Option<SiprecDirection>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl SiprecRuleResponse {
    fn new(stored: StoredSiprec) -> Option<Self> {
        let SiprecEntry::Rule(r) = stored.entry else {
            return None;
        };
        Some(Self {
            id: stored.id,
            name: r.name,
            enabled: r.enabled,
            caller_pattern: r.caller_pattern,
            callee_pattern: r.callee_pattern,
            trunk_names: r.trunk_names,
            direction: r.direction.as_deref().and_then(SiprecDirection::parse),
            created_at: secs(stored.created_at),
            updated_at: secs(stored.updated_at),
        })
    }
}

/// A selective recording rule, whole: a `PUT` replaces it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SiprecRuleRequest {
    pub name: String,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub caller_pattern: Option<String>,
    #[serde(default)]
    pub callee_pattern: Option<String>,
    #[serde(default)]
    pub trunk_names: Option<Vec<String>>,
    #[serde(default)]
    pub direction: Option<SiprecDirection>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl SiprecRuleRequest {
    fn into_entry(self) -> SiprecEntry {
        SiprecEntry::Rule(SelectiveRecordingRule {
            name: self.name.trim().to_string(),
            enabled: self.enabled.unwrap_or(true),
            caller_pattern: non_empty(self.caller_pattern),
            callee_pattern: non_empty(self.callee_pattern),
            trunk_names: self.trunk_names.map(|names| {
                names
                    .into_iter()
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .collect()
            }),
            direction: self.direction.map(|d| d.as_str().to_string()),
        })
    }
}

/// GET /api/v1/system/siprec/rules — by name.
#[utoipa::path(
    get,
    path = "/api/v1/system/siprec/rules",
    tag = "trunks",
    operation_id = "siprec_rules_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SiprecRuleResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_rules(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let rules: Vec<SiprecRuleResponse> = list_of(storage(&state)?, "rule")
        .await?
        .into_iter()
        .filter_map(SiprecRuleResponse::new)
        .collect();
    Ok(Json(crate::page::paginate(
        rules,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name, r.id),
    )?))
}

/// GET /api/v1/system/siprec/rules/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/siprec/rules/{id}",
    tag = "trunks",
    operation_id = "siprec_rules_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = SiprecRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let stored = by_id(storage(&state)?, &id, "rule").await?;
    Ok(Json(SiprecRuleResponse::new(stored)))
}

/// POST /api/v1/system/siprec/rules — 409 when the name is taken.
#[utoipa::path(
    post,
    path = "/api/v1/system/siprec/rules",
    tag = "trunks",
    operation_id = "siprec_rules_create",
    request_body = SiprecRuleRequest,
    responses(
        (status = 201, description = "OK", body = SiprecRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<SiprecRuleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let stored = StoredSiprec::new(req.into_entry());
    save(storage(&state)?, &stored).await?;
    announce(&state, &stored.id).await;
    Ok((StatusCode::CREATED, Json(SiprecRuleResponse::new(stored))))
}

/// PUT /api/v1/system/siprec/rules/{id} — replaces it whole.
#[utoipa::path(
    put,
    path = "/api/v1/system/siprec/rules/{id}",
    tag = "trunks",
    operation_id = "siprec_rules_update",
    params(("id" = String, Path)),
    request_body = SiprecRuleRequest,
    responses(
        (status = 200, description = "OK", body = SiprecRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<SiprecRuleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut stored = by_id(storage, &id, "rule").await?;
    stored.entry = req.into_entry();
    stored.updated_at = SystemTime::now();
    save(storage, &stored).await?;
    announce(&state, &stored.id).await;
    Ok(Json(SiprecRuleResponse::new(stored)))
}

/// DELETE /api/v1/system/siprec/rules/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/siprec/rules/{id}",
    tag = "trunks",
    operation_id = "siprec_rules_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    remove(&state, &id, "rule").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_checked_as_the_sbc_would_compile_it() {
        let rule = serde_json::from_value::<SiprecRuleRequest>(serde_json::json!({
            "name": " inbound ", "direction": "inbound", "caller_pattern": " ",
            "callee_pattern": "^sip:1"
        }))
        .unwrap()
        .into_entry();
        let SiprecEntry::Rule(r) = &rule else {
            panic!("a rule")
        };
        assert_eq!(r.name, "inbound");
        assert_eq!(r.caller_pattern, None);
        assert_eq!(r.direction.as_deref(), Some("inbound"));
        assert!(check(&rule, "r").is_ok());
        let mut bad = r.clone();
        bad.callee_pattern = Some("(".into());
        assert!(check(&SiprecEntry::Rule(bad), "r")
            .unwrap_err()
            .contains("does not compile"));
        let server = serde_json::from_value::<SiprecServerRequest>(serde_json::json!({
            "name": "rec", "uri": "http://x"
        }))
        .unwrap()
        .into_entry();
        assert!(check(&server, "s").is_err());
    }
}
