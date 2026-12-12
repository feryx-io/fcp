//! HTTP REST API for the standalone presence server.

// `fcp_presence::webhook` is deprecated in favour of `fcp-webhooks`; this server
// has not been migrated yet, so it still uses the older in-crate dispatcher.
#![allow(deprecated)]

use axum::{
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::IntoResponse,
    routing::{delete, get, put},
    Json, Router,
};
use fcp_core::storage::TenantStore;
use fcp_core::TenantId;
use fcp_presence::PresenceManager;
use fcp_sip::presence::SipPresenceHandler;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use tracing::warn;

/// Shared application state for HTTP handlers.
#[derive(Clone)]
pub struct AppState {
    pub manager: PresenceManager,
    /// Leaving service (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    pub drain: Arc<fcp_sip::drain::Drain>,
    /// The read replica as of its last probe (`docs/DEPLOYMENT_GAPS.md` §1.7).
    pub replica: fcp_storage_postgres::ReplicaHealth,
    pub sip_handler: Option<Arc<SipPresenceHandler>>,
    pub start_time: Instant,
    /// `[http] api_token`, read per request: live
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C6).
    pub api_token: fcp_settings::client::Settings<Option<String>>,
    pub resource_list_store: Arc<dyn fcp_core::storage::ResourceListStore>,
    pub tenant_store: Arc<dyn TenantStore>,
    pub default_tenant_id: fcp_core::TenantId,
    pub history_store: Option<Arc<dyn fcp_core::storage::PresenceHistoryStore>>,
    #[cfg(feature = "webhook")]
    pub webhook_dispatcher: Option<Arc<fcp_presence::webhook::WebhookDispatcher>>,
}

/// Build the HTTP router.
///
/// If `xcap_root` is provided, the XCAP server routes are nested under that path.
pub fn router(state: Arc<AppState>, xcap_root: Option<&str>) -> Router {
    let public = Router::new()
        .route("/health", get(health))
        .route("/v1/health", get(health))
        .route("/ready", get(ready));

    let mut protected = Router::new()
        // Leaving service: start a drain, or call one off (§6).
        .route(
            "/drain",
            axum::routing::post(start_drain).delete(stop_drain),
        )
        .route("/v1/metrics", get(metrics))
        .route("/v1/presence/{aor}", get(get_presence))
        .route("/v1/presence/{aor}", put(update_presence))
        .route("/v1/presence/{aor}", delete(remove_presence))
        .route("/v1/presence/{aor}/watchers", get(get_watchers))
        .route(
            "/v1/presence/{aor}/watchers/{subscription_id}",
            delete(remove_watcher),
        )
        .route(
            "/v1/analytics/presence/{aor}/history",
            get(get_presence_history),
        )
        .route("/v1/analytics/presence/summary", get(get_presence_summary));

    #[cfg(feature = "webhook")]
    {
        protected = protected
            .route("/v1/webhooks", axum::routing::post(create_webhook))
            .route("/v1/webhooks", get(list_webhooks))
            .route("/v1/webhooks/{id}", delete(delete_webhook));
    }

    let _ = &protected; // suppress unused warning when webhook feature is off

    if let Some(root) = xcap_root {
        protected = protected.nest(root, crate::xcap_server::xcap_router());
    }

    protected = protected.route_layer(middleware::from_fn_with_state(
        Arc::clone(&state),
        require_api_token,
    ));

    public.merge(protected).with_state(state)
}

async fn require_api_token(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> impl IntoResponse {
    let expected = state.api_token.get();
    let Some(expected_token) = expected.as_deref() else {
        return next.run(request).await;
    };

    let auth_header = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let token = auth_header.strip_prefix("Bearer ").unwrap_or(auth_header);

    // Compared in time that does not depend on how much of the token the
    // caller guessed right (`docs/EDGE_SECURITY.md` §2.6).
    if !token.is_empty() && fcp_core::secret::constant_time_eq(token, expected_token) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid or missing authentication token"})),
        )
            .into_response()
    }
}

pub(crate) const PLATFORM_TENANT_HEADER: &str = "x-fcp-tenant-id";

// The error type is an axum `Response`, which is large by nature; boxing it
// here would only add indirection at every call site.
#[allow(clippy::result_large_err)]
pub(crate) async fn resolve_request_tenant_id(
    headers: &HeaderMap,
    state: &AppState,
) -> Result<TenantId, axum::response::Response> {
    let tenant_id = match headers
        .get(PLATFORM_TENANT_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw_tenant_id) => match raw_tenant_id.parse::<TenantId>() {
            Ok(tenant_id) => tenant_id,
            Err(e) => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "error": format!("Invalid {} header: {}", PLATFORM_TENANT_HEADER, e)
                    })),
                )
                    .into_response())
            }
        },
        None => state.default_tenant_id,
    };

    if tenant_id == state.default_tenant_id {
        return Ok(tenant_id);
    }

    // Validate the requested tenant exists in the store.
    match state.tenant_store.get_tenant(&tenant_id).await {
        Ok(Some(_)) => Ok(tenant_id),
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": format!("Tenant '{}' not found", tenant_id)
            })),
        )
            .into_response()),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "error": format!("Failed to resolve tenant: {}", e)
            })),
        )
            .into_response()),
    }
}

// ============================================================================
// Health & Metrics
// ============================================================================

async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let uptime = state.start_time.elapsed().as_secs();
    Json(serde_json::json!({
        "status": "ok",
        "uptime_secs": uptime,
        "draining": state.drain.is_draining(),
    }))
}

/// Whether this node should be sent watchers: `503` while it is draining,
/// so a load balancer stops choosing it before it stops taking
/// subscriptions (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). `/health`
/// keeps answering `200`, so a liveness probe does not kill the process
/// mid-drain.
async fn ready(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (code, mut body) = fcp_sip::drain::ready_body(&state.drain).await;
    // Said, never acted on: reads fall back to the primary by themselves.
    body["replica"] = state.replica.json();
    answer((code, body))
}

/// Start a drain: this node grants short subscriptions so its watchers
/// come back somewhere that is serving, waits for them to go, and tells
/// whoever is left at `drain_wait_secs` that the subscription is over.
async fn start_drain(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    answer(fcp_sip::drain::start_body(&state.drain).await)
}

/// Call a drain off: the node subscribes watchers normally again.
async fn stop_drain(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    answer(fcp_sip::drain::stop_body(&state.drain).await)
}

/// What the shared drain answered, as this router's response.
fn answer((code, body): (u16, serde_json::Value)) -> (StatusCode, Json<serde_json::Value>) {
    let code = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (code, Json(body))
}

async fn metrics(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };
    let presences = state.manager.get_presences_by_tenant(&tenant_id);
    let watchers = state
        .manager
        .get_all_watchers()
        .into_iter()
        .filter(|watcher| watcher.tenant_id == tenant_id)
        .count();
    let rls_subs = state.manager.rls_subscription_count_for_tenant(&tenant_id);

    Json(serde_json::json!({
        "tenant_id": tenant_id,
        "presentities": presences.len(),
        "watchers": watchers,
        "rls_subscriptions": rls_subs,
        "uptime_secs": state.start_time.elapsed().as_secs(),
        // The node's, not the tenant's: sources blocked for failing
        // authentication (`docs/EDGE_SECURITY.md` §2.8).
        "auth_block": fcp_sip::auth_block::json(),
    }))
    .into_response()
}

// ============================================================================
// Presence CRUD
// ============================================================================

#[derive(Serialize)]
struct PresenceResponse {
    aor: String,
    state: String,
    note: Option<String>,
}

async fn get_presence(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(aor): Path<String>,
) -> impl IntoResponse {
    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };
    match state.manager.get_presence_for_tenant(&aor, &tenant_id) {
        Some(info) => (
            StatusCode::OK,
            Json(serde_json::json!(PresenceResponse {
                aor: info.aor,
                state: info.state.to_string(),
                note: info.note,
            })),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct UpdatePresenceRequest {
    state: String,
    note: Option<String>,
}

async fn update_presence(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(aor): Path<String>,
    Json(body): Json<UpdatePresenceRequest>,
) -> impl IntoResponse {
    let presence_state = match body.state.as_str() {
        "open" => fcp_presence::PresenceState::Open,
        "away" => fcp_presence::PresenceState::Away,
        "busy" | "dnd" => fcp_presence::PresenceState::Busy,
        "on-the-phone" => fcp_presence::PresenceState::OnThePhone,
        "closed" | "offline" => fcp_presence::PresenceState::Closed,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "Invalid state"})),
            )
                .into_response()
        }
    };

    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };
    let update = fcp_presence::PresenceUpdate {
        aor: aor.clone(),
        state: presence_state,
        note: body.note,
    };

    match state.manager.update_presence(update, &tenant_id).await {
        Ok(info) => (
            StatusCode::OK,
            Json(serde_json::json!(PresenceResponse {
                aor: info.aor,
                state: info.state.to_string(),
                note: info.note,
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

/// DELETE /v1/presence/{aor}
///
/// If a SIP handler is available, sends `terminated;reason=noresource` NOTIFYs
/// to all watchers before removing the presentity. Otherwise falls back to a
/// simple remove without NOTIFY.
async fn remove_presence(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(aor): Path<String>,
) -> impl IntoResponse {
    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };

    if let Some(ref sip) = state.sip_handler {
        if let Err(e) = sip.terminate_watchers_noresource(&aor, &tenant_id).await {
            warn!(aor = %aor, error = %e, "Failed to send noresource NOTIFYs");
            // Fall back to plain remove
            state.manager.remove_presence(&aor, &tenant_id).await;
        }
    } else {
        state.manager.remove_presence(&aor, &tenant_id).await;
    }

    StatusCode::NO_CONTENT.into_response()
}

// ============================================================================
// Watchers
// ============================================================================

async fn get_watchers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(aor): Path<String>,
) -> impl IntoResponse {
    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };
    let watchers = state.manager.get_watchers_for_tenant(&aor, &tenant_id);
    let watcher_list: Vec<serde_json::Value> = watchers
        .iter()
        .map(|w| {
            serde_json::json!({
                "watcher_aor": w.watcher_aor,
                "subscription_id": w.subscription_id,
                "contact_uri": w.contact_uri,
            })
        })
        .collect();

    Json(serde_json::json!({
        "aor": aor,
        "watchers": watcher_list,
    }))
    .into_response()
}

/// DELETE /v1/presence/{aor}/watchers/{subscription_id}
///
/// Force-terminates a specific watcher subscription. Sends a NOTIFY with
/// `Subscription-State: terminated;reason=forced` if a SIP handler is available.
/// Returns 503 if no SIP handler is configured.
async fn remove_watcher(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((aor, subscription_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let Some(ref sip) = state.sip_handler else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "SIP handler not configured"})),
        )
            .into_response();
    };

    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };

    match sip
        .terminate_watcher_forced(&aor, &subscription_id, &tenant_id)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

// ============================================================================
// Analytics
// ============================================================================

#[derive(Deserialize)]
struct HistoryQuery {
    from: Option<u64>,
    to: Option<u64>,
    #[serde(default = "default_history_limit")]
    limit: usize,
}

fn default_history_limit() -> usize {
    100
}

#[derive(Deserialize)]
struct SummaryQuery {
    from: Option<u64>,
    to: Option<u64>,
}

async fn get_presence_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(aor): Path<String>,
    axum::extract::Query(query): axum::extract::Query<HistoryQuery>,
) -> impl IntoResponse {
    let Some(ref store) = state.history_store else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Analytics not enabled"})),
        )
            .into_response();
    };

    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };

    match store
        .query_history(&tenant_id, &aor, query.from, query.to, query.limit)
        .await
    {
        Ok(history) => {
            let items: Vec<serde_json::Value> = history
                .iter()
                .map(|h| {
                    serde_json::json!({
                        "id": h.id,
                        "aor": h.aor,
                        "old_state": h.old_state,
                        "new_state": h.new_state,
                        "timestamp": h.timestamp_epoch,
                    })
                })
                .collect();

            Json(serde_json::json!({
                "tenant_id": tenant_id,
                "aor": aor,
                "count": items.len(),
                "history": items,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn get_presence_summary(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<SummaryQuery>,
) -> impl IntoResponse {
    let Some(ref store) = state.history_store else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Analytics not enabled"})),
        )
            .into_response();
    };

    let tenant_id = match resolve_request_tenant_id(&headers, state.as_ref()).await {
        Ok(tenant_id) => tenant_id,
        Err(resp) => return resp,
    };

    match store.query_summary(&tenant_id, query.from, query.to).await {
        Ok(summaries) => {
            let items: Vec<serde_json::Value> = summaries
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "aor": s.aor,
                        "total_changes": s.total_changes,
                        "time_in_open_secs": s.time_in_open_secs,
                        "time_in_busy_secs": s.time_in_busy_secs,
                        "time_in_away_secs": s.time_in_away_secs,
                        "time_in_closed_secs": s.time_in_closed_secs,
                    })
                })
                .collect();

            Json(serde_json::json!({
                "tenant_id": tenant_id,
                "count": items.len(),
                "summaries": items,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

// ============================================================================
// Webhooks (feature-gated)
// ============================================================================

#[cfg(feature = "webhook")]
async fn create_webhook(
    State(state): State<Arc<AppState>>,
    Json(body): Json<fcp_presence::webhook::WebhookEndpoint>,
) -> impl IntoResponse {
    let Some(dispatcher) = state.webhook_dispatcher.as_ref().filter(|d| d.is_enabled()) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Webhooks not enabled"})),
        )
            .into_response();
    };

    let id = body.id.clone();
    dispatcher.add_endpoint(body).await;

    (
        StatusCode::CREATED,
        Json(serde_json::json!({"id": id, "status": "created"})),
    )
        .into_response()
}

#[cfg(feature = "webhook")]
async fn list_webhooks(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let Some(dispatcher) = state.webhook_dispatcher.as_ref().filter(|d| d.is_enabled()) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Webhooks not enabled"})),
        )
            .into_response();
    };

    let endpoints = dispatcher.list_endpoints().await;
    let items: Vec<serde_json::Value> = endpoints
        .iter()
        .map(|e| {
            serde_json::json!({
                "id": e.id,
                "url": e.url,
                "events": e.events,
                "enabled": e.enabled,
            })
        })
        .collect();

    Json(serde_json::json!({
        "count": items.len(),
        "webhooks": items,
    }))
    .into_response()
}

#[cfg(feature = "webhook")]
async fn delete_webhook(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let Some(dispatcher) = state.webhook_dispatcher.as_ref().filter(|d| d.is_enabled()) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Webhooks not enabled"})),
        )
            .into_response();
    };

    if dispatcher.remove_endpoint(&id).await {
        StatusCode::NO_CONTENT.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}
