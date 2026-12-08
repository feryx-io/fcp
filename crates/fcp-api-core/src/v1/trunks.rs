//! SIP Trunk management API endpoints.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::permissions::Permission;
use fcp_core::storage::TrunkStore;
use fcp_core::SiteStore;
use fcp_core::{TenantId, Trunk, TrunkDirection, TrunkId};
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::time::SystemTime;
use tracing::info;

/// Helper macro to get storage or return error.
macro_rules! require_storage {
    ($state:expr) => {
        $state.storage.as_ref().ok_or_else(|| {
            ApiError::NotFound("Storage is required but not configured".to_string())
        })?
    };
}

/// Trunk response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TrunkResponse {
    pub id: String,
    pub tenant_id: String,
    pub name: String,
    pub enabled: bool,
    pub direction: String,
    pub priority: i32,
    pub weight: i32,
    pub hosts: Vec<String>,
    pub inbound_sources: Vec<String>,
    /// The site this trunk runs at, in a hybrid deployment
    /// (`docs/HYBRID_CONTROL_PLANE.md` §3.6); absent for the cloud's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
    /// `cloud` or `site`: which end of a site's link this trunk is, when
    /// it is one. Made at enrollment, never set through this API.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub transport_protocol: String,
    pub transport_port: i32,
    pub verify_tls: bool,
    pub has_credentials: bool,
    pub auth_username: Option<String>,
    pub auth_realm: Option<String>,
    pub register: bool,
    pub register_expiry: i32,
    pub max_concurrent_calls: i32,
    pub max_failures: i32,
    pub recovery_interval_secs: i32,
    pub health_check_enabled: bool,
    pub emergency_capable: bool,
    pub health_check_interval_secs: i32,
    pub codec_prefs: Vec<String>,
    pub caller_id_override: Option<String>,
    pub from_domain: Option<String>,
    pub strip_digits: i32,
    pub prepend_digits: Option<String>,
    /// Numbers go to this trunk in E.164, before its digit plan.
    pub send_e164: bool,
    /// The provider account whose connection made this trunk
    /// (`docs/CLOUD_PSTN_PROVIDERS.md` §3.2): read-only here, changed by
    /// repairing the connection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pstn_account_id: Option<String>,
    /// The kinds of node that route by this platform trunk (`call-manager`,
    /// `sbc`, `conference`, `ivr`, `voicemail`); empty is every one. A
    /// tenant's trunk has none (`docs/CONFIGURATION_IN_DATABASE.md` C9a).
    pub used_by: Vec<String>,
    pub cps_limit: i32,
    pub description: Option<String>,
    pub srtp_mode: String,
    pub dtmf_mode: String,
    pub session_timer_secs: i32,
    pub t38_enabled: bool,
    pub outbound_proxy: Option<String>,
    pub trunk_group: Option<String>,
    pub header_rules: Option<String>,
    pub health_status: String,
    pub consecutive_failures: u32,
    pub uptime_secs: Option<u64>,
    /// What each node that routes by this trunk sees of it
    /// (`docs/TENANT_TRUNKS.md` §9): a carrier one node cannot reach may
    /// be reachable from another, and that disagreement is worth showing.
    /// Empty where no node publishes a view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<fcp_core::trunk_report::TrunkNodeView>,
    /// Calls on this trunk across every node that reported one.
    #[serde(default)]
    pub calls_in_flight: u64,
    /// Whether any node would route a call to it now.
    #[serde(default)]
    pub routable_somewhere: bool,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: SystemTime,
    #[serde(with = "crate::time::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: SystemTime,
}

impl From<Trunk> for TrunkResponse {
    fn from(t: Trunk) -> Self {
        Self {
            id: t.id.to_string(),
            tenant_id: t.tenant_id.map(|t| t.to_string()).unwrap_or_default(),
            name: t.name,
            enabled: t.enabled,
            direction: t.direction.to_string(),
            priority: t.priority as i32,
            weight: t.weight as i32,
            hosts: t.hosts,
            inbound_sources: t.inbound_sources,
            site_id: t.site_id.map(|id| id.to_string()),
            link: t.link.map(|end| match end {
                fcp_core::LinkEnd::Cloud => "cloud".to_string(),
                fcp_core::LinkEnd::Site => "site".to_string(),
            }),
            // The JSON this API has always answered with, from the one
            // trunk model (`docs/TENANT_TRUNKS.md` §4).
            transport_protocol: t.transport.protocol.to_string().to_lowercase(),
            transport_port: t.transport.effective_port() as i32,
            verify_tls: t.transport.verify_tls,
            has_credentials: t.credentials.is_some(),
            auth_username: t.credentials.as_ref().map(|c| c.username.clone()),
            auth_realm: t.credentials.as_ref().and_then(|c| c.realm.clone()),
            register: t.register,
            register_expiry: t.register_expiry.unwrap_or(3600) as i32,
            max_concurrent_calls: t.max_concurrent_calls as i32,
            max_failures: t.failover.max_failures as i32,
            recovery_interval_secs: t.failover.recovery_interval_secs as i32,
            health_check_enabled: t.failover.health_check_enabled,
            emergency_capable: t.emergency_capable,
            health_check_interval_secs: t.failover.health_check_interval_secs as i32,
            codec_prefs: t.codec.allowed_codecs,
            caller_id_override: t.caller_id_override,
            from_domain: t.from_domain,
            strip_digits: t
                .egress_number_transform
                .as_ref()
                .map(|x| x.strip_leading as i32)
                .unwrap_or(0),
            prepend_digits: t
                .egress_number_transform
                .as_ref()
                .map(|x| x.prepend.clone())
                .filter(|p| !p.is_empty()),
            send_e164: t.send_e164,
            pstn_account_id: t.pstn_account_id.clone(),
            used_by: t.used_by,
            cps_limit: t.cps_limit as i32,
            description: t.description,
            srtp_mode: t.srtp.mode.as_str().to_string(),
            dtmf_mode: t.dtmf.mode.as_str().to_string(),
            session_timer_secs: t.session_timer_secs as i32,
            t38_enabled: t.t38_enabled,
            outbound_proxy: t.outbound_proxy,
            trunk_group: t.trunk_group,
            header_rules: (!t.header_rules.is_empty()).then(|| t.header_rules.join(", ")),
            nodes: Vec::new(),
            calls_in_flight: 0,
            routable_somewhere: false,
            health_status: "unknown".to_string(),
            consecutive_failures: 0,
            uptime_secs: None,
            created_at: t.created_at,
            updated_at: t.updated_at,
        }
    }
}

impl TrunkResponse {
    /// Enrich with health data from the health map.
    fn with_health(mut self, health_map: &Option<crate::trunk_health::TrunkHealthMap>) -> Self {
        if !self.enabled {
            self.health_status = "disabled".to_string();
            self.uptime_secs = None;
            return self;
        }
        if let Some(map) = health_map {
            if let Some(entry) = map.get(&self.id) {
                self.health_status = entry.status.to_string();
                self.consecutive_failures = entry.consecutive_failures;
                self.uptime_secs = entry.uptime_secs();
            }
        }
        self
    }

    /// Add what each node said about this trunk.
    fn with_nodes(mut self, reports: &[fcp_core::trunk_report::TrunkNodeReport]) -> Self {
        self.nodes = reports
            .iter()
            .filter_map(|report| {
                report
                    .trunks
                    .iter()
                    .find(|v| v.trunk_id == self.id)
                    .map(|view| fcp_core::trunk_report::TrunkNodeView {
                        // Which node said it: the view alone does not.
                        node_id: Some(report.node_id.clone()),
                        ..view.clone()
                    })
            })
            .collect();
        self.calls_in_flight = self.nodes.iter().map(|v| v.calls_in_flight).sum();
        self.routable_somewhere = self.nodes.iter().any(|v| v.routable);
        self
    }
}

/// Create trunk request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateTrunkRequest {
    pub name: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub weight: Option<i32>,
    #[serde(default)]
    pub hosts: Option<Vec<String>>,
    #[serde(default)]
    pub inbound_sources: Option<Vec<String>>,
    /// The site this trunk runs at; empty to make it the cloud's own.
    #[serde(default)]
    pub site_id: Option<String>,
    #[serde(default)]
    pub transport_protocol: Option<String>,
    #[serde(default)]
    pub transport_port: Option<i32>,
    #[serde(default)]
    pub verify_tls: Option<bool>,
    pub auth_username: Option<String>,
    pub auth_password: Option<String>,
    pub auth_realm: Option<String>,
    #[serde(default)]
    pub register: Option<bool>,
    #[serde(default)]
    pub register_expiry: Option<i32>,
    #[serde(default)]
    pub max_concurrent_calls: Option<i32>,
    #[serde(default)]
    pub max_failures: Option<i32>,
    #[serde(default)]
    pub recovery_interval_secs: Option<i32>,
    #[serde(default)]
    pub health_check_enabled: Option<bool>,
    #[serde(default)]
    pub emergency_capable: Option<bool>,
    #[serde(default)]
    pub health_check_interval_secs: Option<i32>,
    #[serde(default)]
    pub codec_prefs: Option<Vec<String>>,
    pub caller_id_override: Option<String>,
    pub from_domain: Option<String>,
    #[serde(default)]
    pub strip_digits: Option<i32>,
    pub prepend_digits: Option<String>,
    /// Send numbers in E.164 (`+15183217034`), as the tenant's country
    /// reads what was dialled, before the digit plan: what Twilio needs.
    #[serde(default)]
    pub send_e164: Option<bool>,
    #[serde(default)]
    pub cps_limit: Option<i32>,
    pub description: Option<String>,
    pub srtp_mode: Option<String>,
    pub dtmf_mode: Option<String>,
    #[serde(default)]
    pub session_timer_secs: Option<i32>,
    #[serde(default)]
    pub t38_enabled: Option<bool>,
    pub outbound_proxy: Option<String>,
    pub trunk_group: Option<String>,
    pub header_rules: Option<String>,
    /// A platform trunk's users, the kinds of node that route by it
    /// (`call-manager`, `sbc`, `conference`, `ivr`, `voicemail`; empty is
    /// every one). Refused on a tenant's trunk.
    #[serde(default)]
    pub used_by: Option<Vec<String>>,
}

/// Update trunk request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateTrunkRequest {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub direction: Option<String>,
    pub priority: Option<i32>,
    pub weight: Option<i32>,
    pub hosts: Option<Vec<String>>,
    pub inbound_sources: Option<Vec<String>>,
    pub site_id: Option<String>,
    pub transport_protocol: Option<String>,
    pub transport_port: Option<i32>,
    pub verify_tls: Option<bool>,
    pub auth_username: Option<String>,
    pub auth_password: Option<String>,
    pub auth_realm: Option<String>,
    pub register: Option<bool>,
    pub register_expiry: Option<i32>,
    pub max_concurrent_calls: Option<i32>,
    pub max_failures: Option<i32>,
    pub recovery_interval_secs: Option<i32>,
    pub health_check_enabled: Option<bool>,
    #[serde(default)]
    pub emergency_capable: Option<bool>,
    pub health_check_interval_secs: Option<i32>,
    pub codec_prefs: Option<Vec<String>>,
    pub caller_id_override: Option<String>,
    pub from_domain: Option<String>,
    pub strip_digits: Option<i32>,
    pub prepend_digits: Option<String>,
    /// Send numbers in E.164, before the digit plan.
    pub send_e164: Option<bool>,
    pub cps_limit: Option<i32>,
    pub description: Option<String>,
    pub srtp_mode: Option<String>,
    pub dtmf_mode: Option<String>,
    pub session_timer_secs: Option<i32>,
    pub t38_enabled: Option<bool>,
    pub outbound_proxy: Option<String>,
    pub trunk_group: Option<String>,
    pub header_rules: Option<String>,
    /// A platform trunk's users, the kinds of node that route by it
    /// (`call-manager`, `sbc`, `conference`, `ivr`, `voicemail`; empty is
    /// every one). Refused on a tenant's trunk.
    #[serde(default)]
    pub used_by: Option<Vec<String>>,
}

/// List trunks.
#[utoipa::path(
    get,
    path = "/api/v1/trunks",
    tag = "trunks",
    operation_id = "trunks_list_trunks",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<TrunkResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_trunks(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkRead, state.deployment_mode)?;
    let storage = require_storage!(state);
    let tenant_id = tenant.0;

    let trunks = storage
        .list_trunks(&tenant_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list trunks: {}", e)))?;

    let health_map = &state.trunk_health;
    let reports = node_reports(&state).await;
    let response: Vec<TrunkResponse> = trunks
        .into_iter()
        .map(|t| {
            TrunkResponse::from(t)
                .with_health(health_map)
                .with_nodes(&reports)
        })
        .collect();
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name, r.id),
    )?))
}

/// Get a single trunk.
#[utoipa::path(
    get,
    path = "/api/v1/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_get_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkRead, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    let trunk = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if trunk.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    let reports = node_reports(&state).await;
    Ok(Json(
        TrunkResponse::from(trunk)
            .with_health(&state.trunk_health)
            .with_nodes(&reports),
    ))
}

/// What every node currently says about its trunks; empty where nothing
/// publishes a view.
async fn node_reports(state: &ApiState) -> Vec<fcp_core::trunk_report::TrunkNodeReport> {
    match &state.trunk_reports {
        Some(source) => source.reports().await,
        None => Vec::new(),
    }
}

/// The fields `/v1/trunks` accepts, applied to the one trunk model
/// (`docs/TENANT_TRUNKS.md` §4). The API's JSON is flat — `transport_port`,
/// `srtp_mode`, `strip_digits` — while the model groups them; this is where
/// the two meet, for both create and update.
#[allow(clippy::too_many_arguments)]
struct TrunkFields {
    enabled: Option<bool>,
    direction: Option<String>,
    priority: Option<i32>,
    weight: Option<i32>,
    hosts: Option<Vec<String>>,
    inbound_sources: Option<Vec<String>>,
    site_id: Option<String>,
    transport_protocol: Option<String>,
    transport_port: Option<i32>,
    verify_tls: Option<bool>,
    auth_username: Option<String>,
    auth_password: Option<String>,
    auth_realm: Option<String>,
    register: Option<bool>,
    register_expiry: Option<i32>,
    max_concurrent_calls: Option<i32>,
    max_failures: Option<i32>,
    recovery_interval_secs: Option<i32>,
    health_check_enabled: Option<bool>,
    emergency_capable: Option<bool>,
    health_check_interval_secs: Option<i32>,
    codec_prefs: Option<Vec<String>>,
    caller_id_override: Option<String>,
    from_domain: Option<String>,
    strip_digits: Option<i32>,
    prepend_digits: Option<String>,
    send_e164: Option<bool>,
    cps_limit: Option<i32>,
    description: Option<String>,
    srtp_mode: Option<String>,
    dtmf_mode: Option<String>,
    session_timer_secs: Option<i32>,
    t38_enabled: Option<bool>,
    outbound_proxy: Option<String>,
    trunk_group: Option<String>,
    header_rules: Option<String>,
    used_by: Option<Vec<String>>,
}

fn apply_trunk_fields(trunk: &mut Trunk, fields: TrunkFields) -> Result<(), ApiError> {
    use fcp_core::trunk::{SrtpMode, TrunkCredentials, TrunkDtmfMode};

    if let Some(enabled) = fields.enabled {
        trunk.enabled = enabled;
    }
    if let Some(dir) = &fields.direction {
        trunk.direction = dir
            .parse::<TrunkDirection>()
            .map_err(ApiError::BadRequest)?;
    }
    if let Some(priority) = fields.priority {
        trunk.priority = priority.max(0) as u32;
    }
    if let Some(weight) = fields.weight {
        trunk.weight = weight.max(0) as u32;
    }
    if let Some(hosts) = fields.hosts {
        // Each entry read the one way every trunk host is — `host`,
        // `host:port`, `[v6]:port` — and refused otherwise, so a typo is a
        // 400 here rather than a call that goes nowhere.
        let hosts: Vec<String> = hosts
            .into_iter()
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .collect();
        for host in &hosts {
            fcp_core::trunk::TrunkHost::parse(host)
                .map_err(|e| ApiError::BadRequest(format!("hosts: {e}")))?;
        }
        trunk.hosts = hosts;
    }
    if let Some(sources) = fields.inbound_sources {
        // Where the carrier's calls come from (`docs/TENANT_TRUNKS.md`
        // §7); stored as written, refused if any is not an address or a
        // range.
        let sources: Vec<String> = sources
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for source in &sources {
            fcp_core::trunk::parse_inbound_source(source).map_err(ApiError::BadRequest)?;
        }
        trunk.inbound_sources = sources;
    }
    if let Some(site) = fields.site_id {
        // Where the trunk runs (`docs/HYBRID_CONTROL_PLANE.md` §3.6); that
        // the site is the tenant's is checked where the storage is.
        let site = site.trim();
        trunk.site_id = if site.is_empty() {
            None
        } else {
            Some(
                fcp_core::SiteId::from_str(site)
                    .map_err(|e| ApiError::BadRequest(format!("Invalid site_id: {e}")))?,
            )
        };
    }
    if let Some(proto) = &fields.transport_protocol {
        trunk.transport.protocol = match proto.to_ascii_lowercase().as_str() {
            "tcp" => fcp_core::transport::TransportType::Tcp,
            "tls" => fcp_core::transport::TransportType::Tls,
            "ws" => fcp_core::transport::TransportType::Ws,
            "wss" => fcp_core::transport::TransportType::Wss,
            "udp" => fcp_core::transport::TransportType::Udp,
            other => {
                return Err(ApiError::BadRequest(format!(
                    "transport_protocol '{other}' must be udp, tcp, tls, ws or wss"
                )))
            }
        };
    }
    if let Some(port) = fields.transport_port {
        trunk.transport.port = u16::try_from(port).ok().filter(|p| *p > 0);
    }
    if let Some(verify) = fields.verify_tls {
        trunk.transport.verify_tls = verify;
    }
    // Credentials are one thing; a username with no password is a trunk
    // that would fail its first challenge.
    if fields.auth_username.is_some()
        || fields.auth_password.is_some()
        || fields.auth_realm.is_some()
    {
        let mut credentials = trunk.credentials.clone().unwrap_or(TrunkCredentials {
            username: String::new(),
            password: String::new(),
            realm: None,
        });
        if let Some(username) = fields.auth_username {
            credentials.username = username;
        }
        if let Some(password) = fields.auth_password {
            credentials.password = password;
        }
        if let Some(realm) = fields.auth_realm {
            credentials.realm = Some(realm);
        }
        trunk.credentials = (!credentials.username.is_empty()).then_some(credentials);
    }
    if let Some(register) = fields.register {
        trunk.register = register;
    }
    if let Some(expiry) = fields.register_expiry {
        trunk.register_expiry = u32::try_from(expiry).ok().filter(|e| *e > 0);
    }
    if let Some(max) = fields.max_concurrent_calls {
        trunk.max_concurrent_calls = max.max(0) as u32;
    }
    if let Some(max) = fields.max_failures {
        trunk.failover.max_failures = max.max(1) as u32;
    }
    if let Some(secs) = fields.recovery_interval_secs {
        trunk.failover.recovery_interval_secs = secs.max(1) as u64;
    }
    if let Some(enabled) = fields.health_check_enabled {
        trunk.failover.health_check_enabled = enabled;
    }
    if let Some(capable) = fields.emergency_capable {
        trunk.emergency_capable = capable;
    }
    if let Some(secs) = fields.health_check_interval_secs {
        trunk.failover.health_check_interval_secs = secs.max(1) as u64;
    }
    if let Some(codecs) = fields.codec_prefs {
        trunk.codec.allowed_codecs = codecs;
    }
    if fields.caller_id_override.is_some() {
        trunk.caller_id_override = fields.caller_id_override;
    }
    if fields.from_domain.is_some() {
        trunk.from_domain = fields.from_domain;
    }
    if fields.strip_digits.is_some() || fields.prepend_digits.is_some() {
        let mut transform = trunk.egress_number_transform.clone().unwrap_or_default();
        if let Some(n) = fields.strip_digits {
            transform.strip_leading = n.max(0) as usize;
        }
        if let Some(prepend) = fields.prepend_digits {
            transform.prepend = prepend;
        }
        trunk.egress_number_transform = (!transform.is_noop()).then_some(transform);
    }
    if let Some(e164) = fields.send_e164 {
        trunk.send_e164 = e164;
    }
    if let Some(cps) = fields.cps_limit {
        trunk.cps_limit = cps.max(0) as u32;
    }
    if fields.description.is_some() {
        trunk.description = fields.description;
    }
    if let Some(mode) = &fields.srtp_mode {
        trunk.srtp.mode = SrtpMode::parse(mode);
    }
    if let Some(mode) = &fields.dtmf_mode {
        trunk.dtmf.mode = TrunkDtmfMode::parse(mode);
    }
    if let Some(secs) = fields.session_timer_secs {
        trunk.session_timer_secs = secs.max(0) as u32;
    }
    if let Some(t38) = fields.t38_enabled {
        trunk.t38_enabled = t38;
    }
    if fields.outbound_proxy.is_some() {
        trunk.outbound_proxy = fields.outbound_proxy;
    }
    if fields.trunk_group.is_some() {
        trunk.trunk_group = fields.trunk_group;
    }
    if let Some(used_by) = fields.used_by {
        let mut kinds: Vec<String> = used_by
            .into_iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .collect();
        kinds.sort();
        kinds.dedup();
        if let Some(kind) = kinds
            .iter()
            .find(|k| !fcp_core::trunk::TRUNK_NODE_KINDS.contains(&k.as_str()))
        {
            return Err(ApiError::BadRequest(format!(
                "used_by: {kind:?} routes by no trunk (one of {})",
                fcp_core::trunk::TRUNK_NODE_KINDS.join(", ")
            )));
        }
        trunk.used_by = kinds;
    }
    if let Some(rules) = fields.header_rules {
        trunk.header_rules = rules
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
    }
    Ok(())
}

impl From<CreateTrunkRequest> for TrunkFields {
    fn from(r: CreateTrunkRequest) -> Self {
        Self {
            enabled: r.enabled,
            direction: r.direction,
            priority: r.priority,
            weight: r.weight,
            hosts: r.hosts,
            inbound_sources: r.inbound_sources,
            site_id: r.site_id,
            transport_protocol: r.transport_protocol,
            transport_port: r.transport_port,
            verify_tls: r.verify_tls,
            auth_username: r.auth_username,
            auth_password: r.auth_password,
            auth_realm: r.auth_realm,
            register: r.register,
            register_expiry: r.register_expiry,
            max_concurrent_calls: r.max_concurrent_calls,
            max_failures: r.max_failures,
            recovery_interval_secs: r.recovery_interval_secs,
            health_check_enabled: r.health_check_enabled,
            emergency_capable: r.emergency_capable,
            health_check_interval_secs: r.health_check_interval_secs,
            codec_prefs: r.codec_prefs,
            caller_id_override: r.caller_id_override,
            from_domain: r.from_domain,
            strip_digits: r.strip_digits,
            prepend_digits: r.prepend_digits,
            send_e164: r.send_e164,
            cps_limit: r.cps_limit,
            description: r.description,
            srtp_mode: r.srtp_mode,
            dtmf_mode: r.dtmf_mode,
            session_timer_secs: r.session_timer_secs,
            t38_enabled: r.t38_enabled,
            outbound_proxy: r.outbound_proxy,
            trunk_group: r.trunk_group,
            header_rules: r.header_rules,
            used_by: r.used_by,
        }
    }
}

impl From<UpdateTrunkRequest> for TrunkFields {
    fn from(r: UpdateTrunkRequest) -> Self {
        Self {
            enabled: r.enabled,
            direction: r.direction,
            priority: r.priority,
            weight: r.weight,
            hosts: r.hosts,
            inbound_sources: r.inbound_sources,
            site_id: r.site_id,
            transport_protocol: r.transport_protocol,
            transport_port: r.transport_port,
            verify_tls: r.verify_tls,
            auth_username: r.auth_username,
            auth_password: r.auth_password,
            auth_realm: r.auth_realm,
            register: r.register,
            register_expiry: r.register_expiry,
            max_concurrent_calls: r.max_concurrent_calls,
            max_failures: r.max_failures,
            recovery_interval_secs: r.recovery_interval_secs,
            health_check_enabled: r.health_check_enabled,
            emergency_capable: r.emergency_capable,
            health_check_interval_secs: r.health_check_interval_secs,
            codec_prefs: r.codec_prefs,
            caller_id_override: r.caller_id_override,
            from_domain: r.from_domain,
            strip_digits: r.strip_digits,
            prepend_digits: r.prepend_digits,
            send_e164: r.send_e164,
            cps_limit: r.cps_limit,
            description: r.description,
            srtp_mode: r.srtp_mode,
            dtmf_mode: r.dtmf_mode,
            session_timer_secs: r.session_timer_secs,
            t38_enabled: r.t38_enabled,
            outbound_proxy: r.outbound_proxy,
            trunk_group: r.trunk_group,
            header_rules: r.header_rules,
            used_by: r.used_by,
        }
    }
}

/// Tell every node that a trunk changed, so the ones routing calls re-read
/// the tenants' trunks now rather than at the next backstop tick
/// (`docs/TENANT_TRUNKS.md` §4).
pub(crate) async fn announce_trunk_change(state: &ApiState, entity_id: &str, tenant_id: TenantId) {
    let _ = state
        .event_bus
        .publish(PlatformEvent::System(SystemEvent::ConfigChanged {
            entity_type: "trunk".to_string(),
            entity_id: entity_id.to_string(),
            tenant_id,
            timestamp: SystemTime::now(),
        }))
        .await;
}

/// Only a platform trunk names the nodes that use it.
fn a_tenants_trunk(trunk: &Trunk) -> Result<(), ApiError> {
    if trunk.used_by.is_empty() {
        Ok(())
    } else {
        Err(ApiError::BadRequest(
            "used_by: only a platform trunk names the nodes that use it".into(),
        ))
    }
}

/// A trunk a provider connection made is changed and removed through its
/// account (`docs/CLOUD_PSTN_PROVIDERS.md` §3.2).
fn provider_managed(trunk: &Trunk) -> Result<(), ApiError> {
    match &trunk.pstn_account_id {
        Some(account) => Err(ApiError::Conflict(format!(
            "This trunk belongs to provider account {account}'s connection: repair or remove the connection instead"
        ))),
        None => Ok(()),
    }
}

/// A trunk that names a site runs at one of the tenant's own
/// (`docs/HYBRID_CONTROL_PLANE.md` §3.6).
async fn site_is_the_tenants(
    storage: &fcp_core::DynStorage,
    tenant_id: TenantId,
    site_id: Option<fcp_core::SiteId>,
) -> Result<(), ApiError> {
    let Some(site_id) = site_id else {
        return Ok(());
    };
    let site = storage
        .get_site(&site_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get site: {e}")))?
        .ok_or_else(|| ApiError::BadRequest(format!("Site {site_id} not found")))?;
    if site.tenant_id != tenant_id {
        return Err(ApiError::BadRequest(format!(
            "Site {site_id} is not in the authenticated tenant"
        )));
    }
    Ok(())
}

/// Create a new trunk.
#[utoipa::path(
    post,
    path = "/api/v1/trunks",
    tag = "trunks",
    operation_id = "trunks_create_trunk",
    request_body = CreateTrunkRequest,
    responses(
        (status = 201, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<CreateTrunkRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkCreate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let tenant_id = tenant.0;

    if req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("Trunk name is required".to_string()));
    }

    let name = req.name.clone();
    let mut trunk = Trunk::new(name, tenant_id);
    apply_trunk_fields(&mut trunk, TrunkFields::from(req))?;
    a_tenants_trunk(&trunk)?;
    site_is_the_tenants(storage, tenant_id, trunk.site_id).await?;

    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Creating SIP trunk");

    storage
        .put_trunk(trunk.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create trunk: {}", e)))?;

    announce_trunk_change(&state, &trunk.id.to_string(), tenant_id).await;
    if trunk.enabled {
        crate::v1::sign_in_security::lift_for_trunk(&state, &trunk.hosts, &identity.actor()).await;
    }

    Ok((StatusCode::CREATED, Json(TrunkResponse::from(trunk))))
}

/// Update an existing trunk.
#[utoipa::path(
    patch,
    path = "/api/v1/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_update_trunk",
    params(("id" = String, Path)),
    request_body = UpdateTrunkRequest,
    responses(
        (status = 200, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
    Json(req): Json<UpdateTrunkRequest>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkUpdate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    let mut trunk = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if trunk.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    provider_managed(&trunk)?;
    if let Some(name) = req.name.clone() {
        trunk.name = name;
    }
    apply_trunk_fields(&mut trunk, TrunkFields::from(req))?;
    a_tenants_trunk(&trunk)?;
    site_is_the_tenants(storage, trunk.tenant_id.unwrap_or(tenant.0), trunk.site_id).await?;

    trunk.updated_at = SystemTime::now();

    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Updating SIP trunk");

    storage
        .put_trunk(trunk.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update trunk: {}", e)))?;

    announce_trunk_change(&state, &trunk.id.to_string(), tenant.0).await;
    if trunk.enabled {
        crate::v1::sign_in_security::lift_for_trunk(&state, &trunk.hosts, &identity.actor()).await;
    }

    Ok(Json(TrunkResponse::from(trunk)))
}

/// Delete a trunk.
#[utoipa::path(
    delete,
    path = "/api/v1/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_delete_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkDelete, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    // Verify it exists
    let trunk = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if trunk.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    provider_managed(&trunk)?;
    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Deleting SIP trunk");

    storage
        .delete_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to delete trunk: {}", e)))?;

    announce_trunk_change(&state, &trunk_id.to_string(), tenant.0).await;

    Ok(StatusCode::NO_CONTENT)
}

/// Test trunk connectivity by sending an OPTIONS probe.
#[utoipa::path(
    post,
    path = "/api/v1/trunks/{id}/test",
    tag = "trunks",
    operation_id = "trunks_test_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = serde_json::Value),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkUpdate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    let trunk = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if trunk.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    if trunk.hosts.is_empty() {
        return Err(ApiError::BadRequest(
            "Trunk has no hosts configured".to_string(),
        ));
    }

    info!(trunk_name = %trunk.name, "Sending OPTIONS test probe");
    let success = crate::trunk_health::probe_trunk_hosts_public(&trunk).await;

    Ok(Json(serde_json::json!({
        "trunk_id": trunk.id.to_string(),
        "trunk_name": trunk.name,
        "success": success,
        "message": if success { "Trunk is reachable" } else { "Trunk did not respond" },
    })))
}

/// Clone a trunk (create a copy with a new name).
#[utoipa::path(
    post,
    path = "/api/v1/trunks/{id}/clone",
    tag = "trunks",
    operation_id = "trunks_clone_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 201, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn clone_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkCreate, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    let source = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if source.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    let mut clone = source.clone();
    clone.id = fcp_core::TrunkId::new();
    clone.name = format!("{} (copy)", clone.name);
    clone.tenant_id = Some(tenant.0);
    // A copy is the tenant's own, whatever made the original.
    clone.pstn_account_id = None;
    clone.enabled = false; // Disable clone by default
    let now = SystemTime::now();
    clone.created_at = now;
    clone.updated_at = now;

    info!(trunk_name = %clone.name, source = %source.name, "Cloning SIP trunk");

    storage
        .put_trunk(clone.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create trunk clone: {}", e)))?;

    announce_trunk_change(&state, &clone.id.to_string(), tenant.0).await;

    Ok((StatusCode::CREATED, Json(TrunkResponse::from(clone))))
}

/// Get trunk stats (ASR, ACD, PDD, hourly volume) from CDRs.
#[utoipa::path(
    get,
    path = "/api/v1/trunks/{id}/stats",
    tag = "trunks",
    operation_id = "trunks_get_trunk_stats",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = fcp_core::TrunkStats),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_trunk_stats(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    crate::auth::check_permission(&identity, Permission::TrunkRead, state.deployment_mode)?;
    let storage = require_storage!(state);
    let trunk_id = TrunkId::from_string(id);

    let trunk = storage
        .get_trunk(&trunk_id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {}", e)))?
        .ok_or_else(|| ApiError::NotFound("Trunk not found".to_string()))?;
    if trunk.tenant_id != Some(tenant.0) {
        return Err(ApiError::NotFound("Trunk not found".to_string()));
    }

    let stats = storage
        .get_trunk_stats(&tenant.0, &trunk.name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk stats: {}", e)))?;

    Ok(Json(stats))
}

// ── The platform's trunks (`docs/CONFIGURATION_IN_DATABASE.md` C9a) ──
//
// Trunks with no tenant: every tenant's calls may leave on them, and each
// names the kinds of node that route by it. A node's `[[trunks]]` are moved
// here at its first start; they are edited here from then. Platform
// administrators only.

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

/// The platform trunk `id`, or 404.
async fn platform_trunk(storage: &fcp_core::DynStorage, id: &str) -> Result<Trunk, ApiError> {
    storage
        .get_trunk(&TrunkId::from_string(id.to_string()))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {e}")))?
        .filter(|t| t.tenant_id.is_none() && t.site_id.is_none() && t.link.is_none())
        .ok_or_else(|| ApiError::NotFound("Platform trunk not found".to_string()))
}

/// A platform trunk as kept: checked whole, its name its own among the
/// platform's.
async fn put_platform_trunk(storage: &fcp_core::DynStorage, trunk: &Trunk) -> Result<(), ApiError> {
    trunk.validate().map_err(ApiError::BadRequest)?;
    if trunk.site_id.is_some() {
        return Err(ApiError::BadRequest(
            "site_id: a platform trunk runs at the cloud".into(),
        ));
    }
    let taken = storage
        .list_all_trunks()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list trunks: {e}")))?
        .into_iter()
        .any(|t| {
            t.tenant_id.is_none() && t.id != trunk.id && t.name.eq_ignore_ascii_case(&trunk.name)
        });
    if taken {
        return Err(ApiError::Conflict(format!(
            "A platform trunk named {:?} exists",
            trunk.name
        )));
    }
    storage
        .put_trunk(trunk.clone())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to save trunk: {e}")))
}

/// GET /system/trunks — the platform's trunks.
#[utoipa::path(
    get,
    path = "/api/v1/system/trunks",
    tag = "trunks",
    operation_id = "trunks_list_platform_trunks",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<TrunkResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform_trunks(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let trunks = storage
        .list_all_trunks()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list trunks: {e}")))?;
    let reports = node_reports(&state).await;
    let response: Vec<TrunkResponse> = trunks
        .into_iter()
        .filter(|t| t.tenant_id.is_none() && t.site_id.is_none() && t.link.is_none())
        .map(|t| {
            TrunkResponse::from(t)
                .with_health(&state.trunk_health)
                .with_nodes(&reports)
        })
        .collect();
    Ok(Json(crate::page::paginate(
        response,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{}/{}", r.name.to_lowercase(), r.id),
    )?))
}

/// GET /system/trunks/{id} — one platform trunk.
#[utoipa::path(
    get,
    path = "/api/v1/system/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_get_platform_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let trunk = platform_trunk(storage, &id).await?;
    let reports = node_reports(&state).await;
    Ok(Json(
        TrunkResponse::from(trunk)
            .with_health(&state.trunk_health)
            .with_nodes(&reports),
    ))
}

/// POST /system/trunks — a platform trunk.
#[utoipa::path(
    post,
    path = "/api/v1/system/trunks",
    tag = "trunks",
    operation_id = "trunks_create_platform_trunk",
    request_body = CreateTrunkRequest,
    responses(
        (status = 201, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<CreateTrunkRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("Trunk name is required".to_string()));
    }
    let mut trunk = Trunk {
        // A platform trunk is named by its name, as a node's own always
        // was, so what names it (health, records, leases) is the same on
        // every node and across a move.
        id: TrunkId::platform(&name),
        name,
        ..Trunk::default()
    };
    apply_trunk_fields(&mut trunk, TrunkFields::from(req))?;
    if storage
        .get_trunk(&trunk.id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to get trunk: {e}")))?
        .is_some()
    {
        return Err(ApiError::Conflict(format!(
            "A trunk with the id {} exists",
            trunk.id
        )));
    }
    put_platform_trunk(storage, &trunk).await?;
    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Creating platform trunk");
    announce_trunk_change(&state, &trunk.id.to_string(), TenantId::nil()).await;
    if trunk.enabled {
        crate::v1::sign_in_security::lift_for_trunk(&state, &trunk.hosts, &identity.actor()).await;
    }
    Ok((StatusCode::CREATED, Json(TrunkResponse::from(trunk))))
}

/// PATCH /system/trunks/{id} — change a platform trunk.
#[utoipa::path(
    patch,
    path = "/api/v1/system/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_update_platform_trunk",
    params(("id" = String, Path)),
    request_body = UpdateTrunkRequest,
    responses(
        (status = 200, description = "OK", body = TrunkResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_platform_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<UpdateTrunkRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let mut trunk = platform_trunk(storage, &id).await?;
    provider_managed(&trunk)?;
    if let Some(name) = req.name.clone() {
        trunk.name = name.trim().to_string();
    }
    apply_trunk_fields(&mut trunk, TrunkFields::from(req))?;
    trunk.updated_at = SystemTime::now();
    put_platform_trunk(storage, &trunk).await?;
    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Updating platform trunk");
    announce_trunk_change(&state, &trunk.id.to_string(), TenantId::nil()).await;
    if trunk.enabled {
        crate::v1::sign_in_security::lift_for_trunk(&state, &trunk.hosts, &identity.actor()).await;
    }
    Ok(Json(TrunkResponse::from(trunk)))
}

/// DELETE /system/trunks/{id} — remove a platform trunk.
#[utoipa::path(
    delete,
    path = "/api/v1/system/trunks/{id}",
    tag = "trunks",
    operation_id = "trunks_delete_platform_trunk",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform_trunk(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    let trunk = platform_trunk(storage, &id).await?;
    provider_managed(&trunk)?;
    info!(trunk_name = %trunk.name, trunk_id = %trunk.id, "Deleting platform trunk");
    storage
        .delete_trunk(&trunk.id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to delete trunk: {e}")))?;
    announce_trunk_change(&state, &trunk.id.to_string(), TenantId::nil()).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod node_view_tests {
    use super::*;
    use fcp_core::trunk_report::{TrunkNodeReport, TrunkNodeView};
    use std::time::SystemTime;

    fn view(trunk_id: &str, health: &str, routable: bool, calls: u64) -> TrunkNodeView {
        TrunkNodeView {
            hosts_down: Vec::new(),
            node_id: None,
            trunk_id: trunk_id.to_string(),
            name: "carrier-a".to_string(),
            tenant_id: None,
            enabled: true,
            health: health.to_string(),
            consecutive_failures: 0,
            calls_in_flight: calls,
            routable,
            registration: None,
            account: None,
        }
    }

    fn report(node_id: &str, trunks: Vec<TrunkNodeView>) -> TrunkNodeReport {
        TrunkNodeReport {
            node_id: node_id.to_string(),
            reported_at: SystemTime::now(),
            trunks,
        }
    }

    fn response(id: &str) -> TrunkResponse {
        let mut trunk = Trunk::new("carrier-a".to_string(), fcp_core::TenantId::new());
        trunk.id = TrunkId::from_string(id.to_string());
        TrunkResponse::from(trunk)
    }

    /// Two nodes that disagree are both shown: one cannot reach the
    /// carrier, the other can, and the trunk is routable somewhere.
    #[test]
    fn every_nodes_view_is_shown_disagreements_included() {
        let reports = vec![
            report("node-a", vec![view("trunk-1", "down", false, 0)]),
            report("node-b", vec![view("trunk-1", "healthy", true, 3)]),
        ];

        let enriched = response("trunk-1").with_nodes(&reports);
        assert_eq!(enriched.nodes.len(), 2);
        let said: Vec<Option<&str>> = enriched
            .nodes
            .iter()
            .map(|v| v.node_id.as_deref())
            .collect();
        assert_eq!(
            said,
            vec![Some("node-a"), Some("node-b")],
            "each view names its node"
        );
        assert_eq!(enriched.calls_in_flight, 3, "the calls across the nodes");
        assert!(enriched.routable_somewhere, "node-b can still place a call");
    }

    /// A node that does not route by this trunk says nothing about it.
    #[test]
    fn a_node_that_does_not_have_it_is_not_listed() {
        let reports = vec![
            report("node-a", vec![view("trunk-9", "healthy", true, 1)]),
            report("node-b", vec![view("trunk-1", "healthy", true, 2)]),
        ];

        let enriched = response("trunk-1").with_nodes(&reports);
        assert_eq!(enriched.nodes.len(), 1);
        assert_eq!(enriched.nodes[0].trunk_id, "trunk-1");
        assert_eq!(enriched.calls_in_flight, 2);
    }

    /// Nobody is publishing: the trunk answers as it always did, with no
    /// per-node section at all rather than an empty claim about nodes.
    #[test]
    fn with_no_reports_the_trunk_says_nothing_about_nodes() {
        let enriched = response("trunk-1").with_nodes(&[]);
        assert!(enriched.nodes.is_empty());
        assert_eq!(enriched.calls_in_flight, 0);
        assert!(!enriched.routable_somewhere);
    }

    /// Every node has it down: it is routable nowhere, which is what an
    /// operator needs to see at a glance.
    #[test]
    fn a_trunk_no_node_can_reach_is_routable_nowhere() {
        let reports = vec![
            report("node-a", vec![view("trunk-1", "down", false, 0)]),
            report("node-b", vec![view("trunk-1", "down", false, 0)]),
        ];

        let enriched = response("trunk-1").with_nodes(&reports);
        assert_eq!(enriched.nodes.len(), 2);
        assert!(!enriched.routable_somewhere);
    }
}
