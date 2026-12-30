//! The platform's SIPREC recording servers and selective recording rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d3): what `[core.siprec] servers`
//! and `rules` held. Every SBC records to the servers, by priority, the
//! calls its own `[core.siprec] policy` selects (`All`, or `Selective` by
//! these rules). A platform administrator's: each SBC reads them again on
//! the change's announcement and on a backstop.
//!
//! A tenant's own recording servers (`docs/SIPREC.md` §2.3) at
//! `/api/v1/siprec/servers`: its calls are recorded to them first, then to
//! the platform's servers `offered` to tenants. A server's digest password
//! is written, never read back.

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

/// The row `id`, if it is of `kind` and `owner`'s (`None`, the
/// platform's).
async fn by_id_of(
    storage: &fcp_core::DynStorage,
    id: &str,
    kind: &str,
    owner: Option<&TenantId>,
) -> Result<StoredSiprec, ApiError> {
    storage
        .get_siprec(id)
        .await
        .map_err(internal)?
        .filter(|s| s.entry.kind() == kind && s.tenant_id.as_ref() == owner)
        .ok_or_else(|| ApiError::NotFound(format!("SIPREC {kind} {id} not found")))
}

/// The platform's row `id`, if it is of `kind`.
async fn by_id(
    storage: &fcp_core::DynStorage,
    id: &str,
    kind: &str,
) -> Result<StoredSiprec, ApiError> {
    by_id_of(storage, id, kind, None).await
}

/// The rows of an owner: the platform's, or a tenant's.
async fn rows_of(
    storage: &fcp_core::DynStorage,
    owner: Option<&TenantId>,
) -> Result<Vec<StoredSiprec>, ApiError> {
    match owner {
        None => storage.list_siprec().await,
        Some(tenant) => storage.list_tenant_siprec(Some(tenant)).await,
    }
    .map_err(internal)
}

/// Check `stored` and keep it, refusing a name another of its kind and
/// owner has (409).
async fn save(storage: &fcp_core::DynStorage, stored: &StoredSiprec) -> Result<(), ApiError> {
    check(&stored.entry, &format!("SIPREC {}", stored.entry.kind()))
        .map_err(ApiError::BadRequest)?;
    let taken = rows_of(storage, stored.tenant_id.as_ref())
        .await?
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
    remove_of(state, id, kind, None).await
}

async fn remove_of(
    state: &ApiState,
    id: &str,
    kind: &str,
    owner: Option<&TenantId>,
) -> Result<StatusCode, ApiError> {
    let storage = storage(state)?;
    by_id_of(storage, id, kind, owner).await?;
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
    /// A platform server tenants' calls may be recorded to, after their own
    /// servers. Always false on a tenant's server.
    pub offered: bool,
    /// The digest account's username, when the server challenges.
    pub username: Option<String>,
    /// A password is kept (it is never returned).
    pub has_password: bool,
    /// What each node's OPTIONS to it last found (`docs/SIPREC.md` §4.5),
    /// on a list.
    pub probes: Vec<SiprecProbeResponse>,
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
            offered: s.offered,
            has_password: s
                .auth
                .as_ref()
                .is_some_and(|a| a.password.as_deref().is_some_and(|p| !p.is_empty())),
            username: s.auth.map(|a| a.username),
            probes: Vec::new(),
            created_at: secs(stored.created_at),
            updated_at: secs(stored.updated_at),
        })
    }
}

/// One node's last OPTIONS to a recording server.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SiprecProbeResponse {
    pub node_id: String,
    /// It answered, with any status.
    pub up: bool,
    pub status: Option<u16>,
    pub latency_ms: Option<u64>,
    /// Why it is down.
    pub error: Option<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub checked_at: u64,
    /// When it last went up or down, as the node saw it.
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub since: u64,
    /// Not checked for three minutes: the node may be gone, or no longer
    /// record to SIPREC.
    pub stale: bool,
}

/// How long a probe is believed: three of the nodes' minutes.
const PROBE_FRESH_SECS: u64 = 180;

impl From<fcp_core::siprec::SiprecServerProbe> for SiprecProbeResponse {
    fn from(p: fcp_core::siprec::SiprecServerProbe) -> Self {
        let checked_at = secs(p.checked_at);
        Self {
            node_id: p.node_id,
            up: p.up,
            status: p.status,
            latency_ms: p.latency_ms,
            error: p.error,
            checked_at,
            since: secs(p.since),
            stale: secs(SystemTime::now()).saturating_sub(checked_at) > PROBE_FRESH_SECS,
        }
    }
}

/// Each server's probes, by its URI. A store without them leaves none.
async fn with_probes(state: &ApiState, servers: &mut [SiprecServerResponse]) {
    let Some(store) = state
        .storage
        .as_ref()
        .and_then(|s| s.call_recording_store())
    else {
        return;
    };
    let probes = match store.list_siprec_probes().await {
        Ok(probes) => probes,
        Err(e) => {
            tracing::warn!(error = %e, "Could not read the recording servers' probes");
            return;
        }
    };
    for server in servers.iter_mut() {
        server.probes = probes
            .iter()
            .filter(|p| p.server_uri == server.uri)
            .cloned()
            .map(SiprecProbeResponse::from)
            .collect();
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
    /// A platform server's: offer it to tenants, whose calls are recorded
    /// to it after their own servers. Default false. Refused on a tenant's
    /// server.
    #[serde(default)]
    pub offered: Option<bool>,
    /// The digest account the server challenges for; absent or empty, none.
    #[serde(default)]
    pub username: Option<String>,
    /// Absent or null: keep the password there is; empty: no password.
    /// Never returned.
    #[serde(default)]
    pub password: Option<String>,
}

impl SiprecServerRequest {
    /// The server this request makes, the kept server's password used where
    /// none is given.
    fn into_entry(self, kept: Option<&SiprecEntry>) -> Result<SiprecEntry, ApiError> {
        let kept_password = match kept {
            Some(SiprecEntry::Server(RecordingServer {
                auth: Some(auth), ..
            })) => auth.password.clone(),
            _ => None,
        };
        let auth = match self.username.map(|u| u.trim().to_string()) {
            Some(username) if !username.is_empty() => {
                let password = match self.password {
                    Some(p) if p.is_empty() => None,
                    Some(p) => Some(p),
                    None => kept_password,
                };
                if password.is_none() {
                    return Err(ApiError::BadRequest(
                        "A recording server's account needs a password".into(),
                    ));
                }
                Some(fcp_core::siprec::SiprecAuth { username, password })
            }
            _ => None,
        };
        Ok(SiprecEntry::Server(RecordingServer {
            name: self.name.trim().to_string(),
            uri: self.uri.trim().to_string(),
            enabled: self.enabled.unwrap_or(true),
            priority: self.priority.unwrap_or(1),
            required: self.required.unwrap_or(false),
            srtp: self.srtp.unwrap_or_default(),
            offered: self.offered.unwrap_or(false),
            auth,
        }))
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
    let mut servers: Vec<SiprecServerResponse> = list_of(storage(&state)?, "server")
        .await?
        .into_iter()
        .filter_map(SiprecServerResponse::new)
        .collect();
    with_probes(&state, &mut servers).await;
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
    let stored = StoredSiprec::new(req.into_entry(None)?);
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
    stored.entry = req.into_entry(Some(&stored.entry))?;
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

// ── A tenant's own servers ──────────────────────────────────────────────

/// A tenant's request, refused if it would offer the server to others.
fn tenant_entry(
    req: SiprecServerRequest,
    kept: Option<&SiprecEntry>,
) -> Result<SiprecEntry, ApiError> {
    if req.offered == Some(true) {
        return Err(ApiError::BadRequest(
            "Only a platform server is offered to tenants".into(),
        ));
    }
    req.into_entry(kept)
}

/// GET /api/v1/siprec/servers — the tenant's own, by priority, then name.
#[utoipa::path(
    get,
    path = "/api/v1/siprec/servers",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SiprecServerResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_tenant_servers(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let mut servers: Vec<SiprecServerResponse> = rows_of(storage(&state)?, Some(&tenant.0))
        .await?
        .into_iter()
        .filter_map(SiprecServerResponse::new)
        .collect();
    with_probes(&state, &mut servers).await;
    Ok(Json(crate::page::paginate(
        servers,
        &page,
        crate::page::Order::Ascending,
        |s| format!("{:010}/{}/{}", s.priority, s.name, s.id),
    )?))
}

/// GET /api/v1/siprec/servers/{id}
#[utoipa::path(
    get,
    path = "/api/v1/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_tenant_server(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let stored = by_id_of(storage(&state)?, &id, "server", Some(&tenant.0)).await?;
    Ok(Json(SiprecServerResponse::new(stored)))
}

/// POST /api/v1/siprec/servers — 409 when the tenant has the name.
#[utoipa::path(
    post,
    path = "/api/v1/siprec/servers",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_create",
    request_body = SiprecServerRequest,
    responses(
        (status = 201, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_tenant_server(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<SiprecServerRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let mut stored = StoredSiprec::new(tenant_entry(req, None)?);
    stored.tenant_id = Some(tenant.0);
    save(storage(&state)?, &stored).await?;
    announce(&state, &stored.id).await;
    Ok((StatusCode::CREATED, Json(SiprecServerResponse::new(stored))))
}

/// PUT /api/v1/siprec/servers/{id} — replaces it whole.
#[utoipa::path(
    put,
    path = "/api/v1/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_update",
    params(("id" = String, Path)),
    request_body = SiprecServerRequest,
    responses(
        (status = 200, description = "OK", body = SiprecServerResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_tenant_server(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<SiprecServerRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = storage(&state)?;
    let mut stored = by_id_of(storage, &id, "server", Some(&tenant.0)).await?;
    stored.entry = tenant_entry(req, Some(&stored.entry))?;
    stored.updated_at = SystemTime::now();
    save(storage, &stored).await?;
    announce(&state, &stored.id).await;
    Ok(Json(SiprecServerResponse::new(stored)))
}

/// DELETE /api/v1/siprec/servers/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/siprec/servers/{id}",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_tenant_server(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    remove_of(&state, &id, "server", Some(&tenant.0)).await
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
        .into_entry(None)
        .unwrap();
        assert!(check(&server, "s").is_err());
    }
}

// ─── Sessions (docs/SIPREC.md §4.5) ──────────────────────────────────────

/// One SIPREC session of a call's recording, or one server's refusal.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SiprecSessionResponse {
    pub id: String,
    pub tenant_id: String,
    pub call_id: String,
    /// The file recorded beside it, when there is one.
    pub recording_id: Option<String>,
    pub node_id: Option<String>,
    pub server_name: String,
    pub server_uri: String,
    /// The recording dialog's Call-ID.
    pub sip_call_id: Option<String>,
    /// The RFC 7865 session id the metadata gave the server.
    pub session_id: Option<String>,
    /// `recording`, `ended` (by the node), `server_ended` (its BYE) or
    /// `failed` (the server did not take the call).
    pub outcome: String,
    pub reason: Option<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub started_at: u64,
    #[serde(default, with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub ended_at: Option<u64>,
    /// Packets forked to the server, both streams, counted at the end.
    pub packets: u64,
    /// The site the call was recorded at, for a session its link shipped.
    pub site_id: Option<String>,
}

impl From<fcp_core::siprec::SiprecSessionRecord> for SiprecSessionResponse {
    fn from(r: fcp_core::siprec::SiprecSessionRecord) -> Self {
        Self {
            id: r.id,
            tenant_id: r.tenant_id.to_string(),
            call_id: r.call_id,
            recording_id: r.recording_id.map(|id| id.to_string()),
            node_id: r.node_id,
            server_name: r.server_name,
            server_uri: r.server_uri,
            sip_call_id: r.sip_call_id,
            session_id: r.session_id,
            outcome: r.outcome.as_str().to_string(),
            reason: r.reason,
            started_at: secs(r.started_at),
            ended_at: r.ended_at.map(secs),
            packets: r.packets,
            site_id: r.site_id.map(|s| s.to_string()),
        }
    }
}

/// `?call_id=&server_uri=&outcome=` and, for a platform administrator,
/// `tenant_id=`.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[schema(as = siprec::SessionQuery)]
pub struct SessionQuery {
    pub call_id: Option<String>,
    pub server_uri: Option<String>,
    /// `recording`, `ended`, `server_ended` or `failed`.
    pub outcome: Option<String>,
    /// Platform route only: one tenant's sessions.
    pub tenant_id: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

async fn sessions_page(
    state: &ApiState,
    tenant: Option<TenantId>,
    query: SessionQuery,
) -> Result<crate::page::Page<SiprecSessionResponse>, ApiError> {
    let store = storage(state)?
        .call_recording_store()
        .ok_or_else(|| ApiError::ServiceUnavailable("Recordings are not kept here".into()))?;
    let outcome = query
        .outcome
        .as_deref()
        .map(|o| {
            fcp_core::siprec::SiprecSessionOutcome::parse(o)
                .ok_or_else(|| ApiError::BadRequest(format!("Invalid outcome {o}")))
        })
        .transpose()?;
    let page = crate::page::PageQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let limit = page.limit()?;
    let offset = page.offset()?;
    let mut rows = store
        .list_siprec_sessions(&fcp_core::siprec::SiprecSessionFilter {
            tenant_id: tenant,
            call_id: query.call_id.filter(|c| !c.is_empty()),
            server_uri: query.server_uri.filter(|s| !s.is_empty()),
            outcome,
            // One more than the page, to know whether there is another.
            limit: limit + 1,
            offset,
        })
        .await
        .map_err(internal)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok(crate::page::offset_page(
        rows.into_iter().map(SiprecSessionResponse::from).collect(),
        offset,
        more,
        None,
    ))
}

/// GET /api/v1/siprec/sessions — the tenant's calls' SIPREC sessions, and
/// each server that refused one, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/siprec/sessions",
    tag = "trunks",
    operation_id = "tenant_siprec_sessions_list",
    params(SessionQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SiprecSessionResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_tenant_sessions(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(query): axum::extract::Query<SessionQuery>,
) -> Result<impl IntoResponse, ApiError> {
    if query.tenant_id.is_some() {
        return Err(ApiError::BadRequest(
            "tenant_id is the platform route's: this lists the tenant's own".into(),
        ));
    }
    Ok(Json(sessions_page(&state, Some(tenant.0), query).await?))
}

/// GET /api/v1/system/siprec/sessions — every tenant's, or one's.
#[utoipa::path(
    get,
    path = "/api/v1/system/siprec/sessions",
    tag = "trunks",
    operation_id = "siprec_sessions_list",
    params(SessionQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SiprecSessionResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_sessions(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(query): axum::extract::Query<SessionQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let tenant = query
        .tenant_id
        .as_deref()
        .map(|t| {
            t.parse::<TenantId>()
                .map_err(|_| ApiError::BadRequest(format!("Invalid tenant_id {t}")))
        })
        .transpose()?;
    Ok(Json(sessions_page(&state, tenant, query).await?))
}

// ─── A test (docs/SIPREC.md §4.5) ────────────────────────────────────────

/// Ask a call manager to send server `id` OPTIONS now.
async fn test_of(state: &ApiState, id: &str) -> Result<SiprecProbeResponse, ApiError> {
    let supervisor = state.call_supervisor.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("no call manager can be reached".to_string())
    })?;
    let (status, body) = supervisor
        .test_siprec_server(id)
        .await
        .map_err(ApiError::ServiceUnavailable)?;
    match status {
        200..=299 => {
            let probe: fcp_core::siprec::SiprecServerProbe = serde_json::from_value(body)
                .map_err(|e| ApiError::Internal(format!("the node's answer: {e}")))?;
            tracing::info!(server = %probe.server_uri, node = %probe.node_id, up = probe.up,
                "Tested a recording server");
            Ok(probe.into())
        }
        404 => Err(ApiError::NotFound(format!("SIPREC server {id} not found"))),
        _ => Err(ApiError::ServiceUnavailable(
            body["error"]
                .as_str()
                .unwrap_or("the call manager could not test the server")
                .to_string(),
        )),
    }
}

/// POST /api/v1/system/siprec/servers/{id}/test — OPTIONS from a call
/// manager now: whether the server answers, with what, how fast.
#[utoipa::path(
    post,
    path = "/api/v1/system/siprec/servers/{id}/test",
    tag = "trunks",
    operation_id = "siprec_servers_test",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = SiprecProbeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_server(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    by_id(storage(&state)?, &id, "server").await?;
    Ok(Json(test_of(&state, &id).await?))
}

/// POST /api/v1/siprec/servers/{id}/test — the tenant's own server.
#[utoipa::path(
    post,
    path = "/api/v1/siprec/servers/{id}/test",
    tag = "trunks",
    operation_id = "tenant_siprec_servers_test",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = SiprecProbeResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_tenant_server(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    by_id_of(storage(&state)?, &id, "server", Some(&tenant.0)).await?;
    Ok(Json(test_of(&state, &id).await?))
}
