//! SNMP (`docs/SNMP.md` §3): the destinations traps go to, a test trap
//! sent from this admin, the trap catalog and the MIB. For platform
//! administrators. Secrets (the community, the v3 passwords) are written,
//! never read back.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use fcp_core::snmp::{
    SnmpAuth, SnmpDestination, SnmpFilter, SnmpNotify, SnmpPrivacy, SnmpStore, SnmpUser,
    SnmpVersion, StoredDestination,
};
use fcp_snmp::catalog::{self, EventTrap, Sender, TrapKind};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

fn store(state: &ApiState) -> Result<&Arc<dyn SnmpStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.snmp_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("SNMP destinations are not stored here".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

/// A v3 user as the API shows it: no passwords.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpUserView {
    pub name: String,
    pub auth: SnmpAuth,
    pub privacy: SnmpPrivacy,
}

/// A destination as the API shows it: everything but its secrets.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpDestinationView {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub version: SnmpVersion,
    /// A community is kept (v2c); it is never returned.
    pub has_community: bool,
    pub user: Option<SnmpUserView>,
    pub notify: SnmpNotify,
    pub timeout_ms: u32,
    pub retries: u32,
    pub filter: SnmpFilter,
    pub rate_per_sec: u32,
    pub burst: u32,
    pub enabled: bool,
    pub created_at: String,
    pub updated_by: Option<String>,
    pub updated_at: String,
}

impl From<StoredDestination> for SnmpDestinationView {
    fn from(s: StoredDestination) -> Self {
        let d = s.destination;
        Self {
            id: d.id,
            name: d.name,
            host: d.host,
            port: d.port,
            version: d.version,
            has_community: d.community.is_some_and(|c| !c.is_empty()),
            user: d.user.map(|u| SnmpUserView {
                name: u.name,
                auth: u.auth,
                privacy: u.privacy,
            }),
            notify: d.notify,
            timeout_ms: d.timeout_ms,
            retries: d.retries,
            filter: d.filter,
            rate_per_sec: d.rate_per_sec,
            burst: d.burst,
            enabled: d.enabled,
            created_at: crate::time::format_system_time(s.created_at),
            updated_by: s.updated_by,
            updated_at: crate::time::format_system_time(s.updated_at),
        }
    }
}

/// A v3 user to keep. A password absent or null keeps the one there is.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct SnmpUserInput {
    pub name: String,
    #[serde(default)]
    pub auth: SnmpAuth,
    #[serde(default)]
    pub auth_password: Option<String>,
    #[serde(default)]
    pub privacy: SnmpPrivacy,
    #[serde(default)]
    pub privacy_password: Option<String>,
}

/// A destination to keep. Secrets absent or null keep the ones there are.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct SnmpDestinationInput {
    pub name: String,
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub version: SnmpVersion,
    #[serde(default)]
    pub community: Option<String>,
    #[serde(default)]
    pub user: Option<SnmpUserInput>,
    #[serde(default)]
    pub notify: SnmpNotify,
    #[serde(default)]
    pub timeout_ms: Option<u32>,
    #[serde(default)]
    pub retries: Option<u32>,
    #[serde(default)]
    pub filter: SnmpFilter,
    #[serde(default)]
    pub rate_per_sec: Option<u32>,
    #[serde(default)]
    pub burst: Option<u32>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

impl SnmpDestinationInput {
    /// The destination this input makes under `id`, `kept`'s secrets used
    /// where none are given; checked.
    fn destination(
        self,
        id: String,
        kept: Option<&SnmpDestination>,
    ) -> Result<SnmpDestination, ApiError> {
        let kept_user = kept.and_then(|k| k.user.as_ref());
        let user = self.user.map(|u| {
            let same = kept_user.filter(|k| k.name == u.name.trim());
            SnmpUser {
                auth_password: u
                    .auth_password
                    .or_else(|| same.map(|k| k.auth_password.clone()))
                    .unwrap_or_default(),
                privacy_password: u
                    .privacy_password
                    .or_else(|| same.map(|k| k.privacy_password.clone()))
                    .unwrap_or_default(),
                name: u.name,
                auth: u.auth,
                privacy: u.privacy,
            }
        });
        let community = match self.version {
            SnmpVersion::V2c => self
                .community
                .or_else(|| kept.and_then(|k| k.community.clone())),
            SnmpVersion::V3 => None,
        };
        let destination = SnmpDestination {
            id,
            name: self.name,
            host: self.host,
            port: self.port.unwrap_or(162),
            version: self.version,
            community,
            user: if self.version == SnmpVersion::V3 {
                user
            } else {
                None
            },
            notify: self.notify,
            timeout_ms: self
                .timeout_ms
                .unwrap_or(fcp_core::snmp::DEFAULT_TIMEOUT_MS),
            retries: self.retries.unwrap_or(fcp_core::snmp::DEFAULT_RETRIES),
            filter: self.filter,
            rate_per_sec: self
                .rate_per_sec
                .unwrap_or(fcp_core::snmp::DEFAULT_RATE_PER_SEC),
            burst: self.burst.unwrap_or(fcp_core::snmp::DEFAULT_BURST),
            enabled: self.enabled.unwrap_or(true),
        }
        .normalized();
        destination.validate().map_err(ApiError::BadRequest)?;
        for pattern in destination
            .filter
            .include
            .iter()
            .chain(&destination.filter.exclude)
        {
            if !pattern_names_something(pattern) {
                return Err(ApiError::BadRequest(format!(
                    "{pattern} names no event type, family or trap"
                )));
            }
        }
        Ok(destination)
    }
}

/// Whether a filter's pattern names an event type, a family (`call.*`) or
/// a trap.
fn pattern_names_something(pattern: &str) -> bool {
    if let Some(family) = pattern.strip_suffix(".*") {
        return catalog::EVENTS
            .iter()
            .any(|(t, _)| t.split('.').next() == Some(family));
    }
    catalog::for_event(pattern).is_some()
        || catalog::trap(pattern).is_some()
        || pattern == "fcpEventNotification"
}

async fn kept(state: &ApiState, id: &str) -> Result<StoredDestination, ApiError> {
    store(state)?
        .get_snmp_destination(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("No SNMP destination {id}")))
}

async fn name_taken(state: &ApiState, name: &str, not: &str) -> Result<bool, ApiError> {
    Ok(store(state)?
        .list_snmp_destinations()
        .await
        .map_err(internal)?
        .iter()
        .any(|s| s.destination.id != not && s.destination.name.eq_ignore_ascii_case(name.trim())))
}

/// GET /system/snmp/destinations — every destination.
#[utoipa::path(
    get,
    path = "/api/v1/system/snmp/destinations",
    tag = "snmp",
    operation_id = "snmp_list_destinations",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<SnmpDestinationView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_destinations(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let all: Vec<SnmpDestinationView> = store(&state)?
        .list_snmp_destinations()
        .await
        .map_err(internal)?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(crate::page::paginate(
        all,
        &page,
        crate::page::Order::Ascending,
        |d| format!("{}\u{0}{}", d.name.to_lowercase(), d.id),
    )?))
}

/// POST /system/snmp/destinations — a new destination.
#[utoipa::path(
    post,
    path = "/api/v1/system/snmp/destinations",
    tag = "snmp",
    operation_id = "snmp_create_destination",
    request_body = SnmpDestinationInput,
    responses(
        (status = 201, description = "Created", body = SnmpDestinationView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_destination(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(input): Json<SnmpDestinationInput>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let id = format!("snmp-{}", uuid::Uuid::new_v4());
    let destination = input.destination(id.clone(), None)?;
    if name_taken(&state, &destination.name, &id).await? {
        return Err(ApiError::Conflict(format!(
            "A destination is already called {}",
            destination.name
        )));
    }
    store(&state)?
        .put_snmp_destination(&destination, Some(&identity.actor()))
        .await
        .map_err(internal)?;
    tracing::info!(id = %id, host = %destination.host, by = %identity.actor(), "SNMP destination made");
    let view: SnmpDestinationView = kept(&state, &id).await?.into();
    Ok((StatusCode::CREATED, Json(view)))
}

/// GET /system/snmp/destinations/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/snmp/destinations/{id}",
    tag = "snmp",
    operation_id = "snmp_get_destination",
    params(("id" = String, Path, description = "The destination's id")),
    responses(
        (status = 200, description = "OK", body = SnmpDestinationView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_destination(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<SnmpDestinationView>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(kept(&state, &id).await?.into()))
}

/// PUT /system/snmp/destinations/{id} — change a destination; secrets not
/// given are kept.
#[utoipa::path(
    put,
    path = "/api/v1/system/snmp/destinations/{id}",
    tag = "snmp",
    operation_id = "snmp_put_destination",
    params(("id" = String, Path, description = "The destination's id")),
    request_body = SnmpDestinationInput,
    responses(
        (status = 200, description = "OK", body = SnmpDestinationView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_destination(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(input): Json<SnmpDestinationInput>,
) -> Result<Json<SnmpDestinationView>, ApiError> {
    require_platform(&identity)?;
    let before = kept(&state, &id).await?;
    let destination = input.destination(id.clone(), Some(&before.destination))?;
    if name_taken(&state, &destination.name, &id).await? {
        return Err(ApiError::Conflict(format!(
            "A destination is already called {}",
            destination.name
        )));
    }
    store(&state)?
        .put_snmp_destination(&destination, Some(&identity.actor()))
        .await
        .map_err(internal)?;
    tracing::info!(id = %id, by = %identity.actor(), "SNMP destination changed");
    Ok(Json(kept(&state, &id).await?.into()))
}

/// DELETE /system/snmp/destinations/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/snmp/destinations/{id}",
    tag = "snmp",
    operation_id = "snmp_delete_destination",
    params(("id" = String, Path, description = "The destination's id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_destination(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    if !store(&state)?
        .delete_snmp_destination(&id)
        .await
        .map_err(internal)?
    {
        return Err(ApiError::NotFound(format!("No SNMP destination {id}")));
    }
    tracing::info!(id = %id, by = %identity.actor(), "SNMP destination deleted");
    Ok(StatusCode::NO_CONTENT)
}

/// What a test trap came to.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpTestResult {
    /// The trap left this admin (a trap), or the manager answered (an
    /// inform).
    pub sent: bool,
    /// An inform's answer came; always false for a trap, which is never
    /// answered.
    pub acknowledged: bool,
    /// How many times an inform was sent.
    pub attempts: u32,
    /// Why it was not sent or answered.
    pub error: Option<String>,
    /// The engine ID the trap came from, in hex: a v3 manager configures
    /// the user for it.
    pub engine_id: String,
    /// The address the destination's host resolved to.
    pub address: Option<String>,
}

/// Test traps from this admin are numbered on their own.
static TEST_SEQ: AtomicU32 = AtomicU32::new(1);

/// POST /system/snmp/destinations/{id}/test — send `fcpTestTrap` to the
/// destination from this admin, as a trap or an inform as it is set.
#[utoipa::path(
    post,
    path = "/api/v1/system/snmp/destinations/{id}/test",
    tag = "snmp",
    operation_id = "snmp_test_destination",
    params(("id" = String, Path, description = "The destination's id")),
    responses(
        (status = 200, description = "OK", body = SnmpTestResult),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_destination(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<Json<SnmpTestResult>, ApiError> {
    require_platform(&identity)?;
    let destination = kept(&state, &id).await?.destination;
    let engine = state
        .snmp_engine
        .clone()
        .ok_or_else(|| ApiError::ServiceUnavailable("This admin sends no SNMP".into()))?;
    let engine_id = hex::encode(engine.id());
    let fail = |error: String, address: Option<String>| SnmpTestResult {
        sent: false,
        acknowledged: false,
        attempts: 0,
        error: Some(error),
        engine_id: engine_id.clone(),
        address,
    };
    let wire = match fcp_snmp::destination::to_wire(&destination).await {
        Ok(w) => w,
        Err(e) => return Ok(Json(fail(e.to_string(), None))),
    };
    let address = wire.address.to_string();
    let bind = if wire.address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let sender = match fcp_snmp::TrapSender::new(engine, bind.parse().expect("an address")).await {
        Ok(s) => s,
        Err(e) => return Ok(Json(fail(e.to_string(), Some(address)))),
    };
    let origin = fcp_snmp::notify::Origin {
        node_id: state.events_node_id.clone().unwrap_or_default(),
        service_kind: "admin".into(),
        host: hostname(),
        region: String::new(),
        site_id: String::new(),
    };
    let trap = catalog::trap("fcpTestTrap").expect("in the catalog");
    let notification = fcp_snmp::notify::typed(
        trap,
        fcp_snmp::notify::Content {
            origin: &origin,
            seq: TEST_SEQ.fetch_add(1, Ordering::Relaxed),
            at: std::time::SystemTime::now(),
            tenant_id: None,
            text: format!(
                "Test trap to {} at {}'s request",
                destination.name,
                identity.actor()
            ),
            alarm: None,
            own: Vec::new(),
        },
    );
    let result = sender.send(&wire, &notification).await;
    tracing::info!(id = %id, address = %address, ok = result.is_ok(), by = %identity.actor(), "SNMP test trap");
    Ok(Json(match result {
        Ok(fcp_snmp::Outcome::Sent) => SnmpTestResult {
            sent: true,
            acknowledged: false,
            attempts: 1,
            error: None,
            engine_id,
            address: Some(address),
        },
        Ok(fcp_snmp::Outcome::Acknowledged { attempts }) => SnmpTestResult {
            sent: true,
            acknowledged: true,
            attempts,
            error: None,
            engine_id,
            address: Some(address),
        },
        Err(e) => SnmpTestResult {
            attempts: if wire.inform { wire.retries + 1 } else { 0 },
            ..fail(e.to_string(), Some(address))
        },
    }))
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_default()
}

/// A trap in the catalog.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpTrapView {
    pub name: String,
    /// Dotted, without a leading dot.
    pub oid: String,
    /// `system`, `telephony` or `service`.
    pub family: String,
    /// `notification`, `raise` or `clear`.
    pub kind: String,
    /// What a clear clears.
    pub clears: Vec<String>,
    pub severity: String,
    pub probable_cause: String,
    /// `emitter`, `node` or `watchdog`.
    pub sender: String,
    pub objects: Vec<String>,
    /// The event types it comes from.
    pub events: Vec<String>,
    pub description: String,
}

/// What an event type becomes.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpEventView {
    pub event_type: String,
    /// `trap`, `raise_or_clear`, `generic` or `not_a_trap`.
    pub becomes: String,
    pub traps: Vec<String>,
    /// Fields left out of a generic notification's details.
    pub omit: Vec<String>,
    /// Why it is never a trap.
    pub reason: Option<String>,
    /// The default filter sends it.
    pub sent_by_default: bool,
}

/// The catalog.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SnmpCatalog {
    /// The enterprise number every OID sits under.
    pub enterprise_number: u32,
    /// The enterprise number is RFC 5612's documentation number, until
    /// Feryx's own is assigned.
    pub enterprise_number_is_placeholder: bool,
    pub generic_oid: String,
    pub traps: Vec<SnmpTrapView>,
    pub events: Vec<SnmpEventView>,
}

fn dotted(oid: &[u32]) -> String {
    oid.iter()
        .map(|a| a.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// GET /system/snmp/catalog — every trap, its OID, kind and source, and
/// what every event type becomes.
#[utoipa::path(
    get,
    path = "/api/v1/system/snmp/catalog",
    tag = "snmp",
    operation_id = "snmp_catalog",
    responses(
        (status = 200, description = "OK", body = SnmpCatalog),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_catalog(
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<SnmpCatalog>, ApiError> {
    require_platform(&identity)?;
    let traps = catalog::TRAPS
        .iter()
        .map(|t| SnmpTrapView {
            name: t.name.into(),
            oid: dotted(&t.oid()),
            family: match t.family {
                catalog::Family::System => "system",
                catalog::Family::Telephony => "telephony",
                catalog::Family::Service => "service",
            }
            .into(),
            kind: match t.kind {
                TrapKind::Notification => "notification",
                TrapKind::Raise => "raise",
                TrapKind::Clear { .. } => "clear",
            }
            .into(),
            clears: match t.kind {
                TrapKind::Clear { clears } => clears.iter().map(|c| c.to_string()).collect(),
                _ => Vec::new(),
            },
            severity: t.severity.name().into(),
            probable_cause: t.cause.into(),
            sender: match t.sender {
                Sender::Emitter => "emitter",
                Sender::Node => "node",
                Sender::Watchdog => "watchdog",
            }
            .into(),
            objects: t.all_objects().iter().map(|o| o.to_string()).collect(),
            events: catalog::EVENTS
                .iter()
                .filter(|(_, e)| match e {
                    EventTrap::Trap(n) => *n == t.name,
                    EventTrap::RaiseOrClear { raise, clear } => {
                        *raise == t.name || *clear == t.name
                    }
                    _ => false,
                })
                .map(|(e, _)| e.to_string())
                .collect(),
            description: t.description.into(),
        })
        .collect();
    let events = catalog::EVENTS
        .iter()
        .map(|(event, what)| {
            let (becomes, traps, omit, reason) = match what {
                EventTrap::Trap(n) => ("trap", vec![n.to_string()], Vec::new(), None),
                EventTrap::RaiseOrClear { raise, clear } => (
                    "raise_or_clear",
                    vec![raise.to_string(), clear.to_string()],
                    Vec::new(),
                    None,
                ),
                EventTrap::Generic { omit } => (
                    "generic",
                    vec!["fcpEventNotification".to_string()],
                    omit.iter().map(|o| o.to_string()).collect(),
                    None,
                ),
                EventTrap::NotATrap(why) => {
                    ("not_a_trap", Vec::new(), Vec::new(), Some(why.to_string()))
                }
            };
            SnmpEventView {
                event_type: event.to_string(),
                becomes: becomes.into(),
                traps,
                omit,
                reason,
                sent_by_default: match what {
                    EventTrap::Generic { .. } => catalog::sent_by_default(event),
                    EventTrap::NotATrap(_) => false,
                    _ => true,
                },
            }
        })
        .collect();
    Ok(Json(SnmpCatalog {
        enterprise_number: fcp_snmp::PEN,
        enterprise_number_is_placeholder: fcp_snmp::PEN_IS_PLACEHOLDER,
        generic_oid: dotted(&catalog::generic_oid()),
        traps,
        events,
    }))
}

/// GET /system/snmp/mib — `FCP-MIB` as a file.
#[utoipa::path(
    get,
    path = "/api/v1/system/snmp/mib",
    tag = "snmp",
    operation_id = "snmp_mib",
    responses(
        (status = 200, description = "FCP-MIB", content_type = "text/plain", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_mib(
    Extension(identity): Extension<AuthIdentity>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"FCP-MIB.txt\"",
            ),
        ],
        fcp_snmp::mib::render(),
    ))
}
