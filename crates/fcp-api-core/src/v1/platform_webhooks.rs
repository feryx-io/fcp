//! The platform's webhooks (`docs/CONFIGURATION_IN_DATABASE.md` C9f1): what
//! a call manager's `[events] webhooks` held, kept as rows of
//! `webhook_endpoints` with no tenant. Every call manager posts its own
//! events to each enabled one, signed with its secret when it has one, and
//! reads them again on the change's announcement and on a backstop. A
//! platform administrator's; the secret is sealed at rest and never shown.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::platform_webhook::PlatformWebhook;
use fcp_core::storage::WebhookStore;
use fcp_core::TenantId;
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// What a call manager's platform webhooks listen for.
pub const ENTITY: &str = "platform_webhook";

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
        ApiError::ServiceUnavailable("platform webhooks are kept in the database".into())
    })
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(format!("platform webhooks: {e}"))
}

pub async fn announce(state: &ApiState, id: &str) {
    let _ = state
        .event_bus
        .publish(PlatformEvent::System(SystemEvent::ConfigChanged {
            entity_type: ENTITY.to_string(),
            entity_id: id.to_string(),
            tenant_id: TenantId::nil(),
            timestamp: SystemTime::now(),
        }))
        .await;
}

/// A platform webhook as the API shows it, without its secret.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PlatformWebhookResponse {
    pub id: String,
    pub url: String,
    /// Event categories posted (`call`, `queue`, `registration`, …); empty
    /// is every event.
    pub events: Vec<String>,
    pub enabled: bool,
    pub description: Option<String>,
    /// Whether deliveries are signed (`X-FCP-Signature`). The secret itself
    /// is never shown.
    pub signed: bool,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<&PlatformWebhook> for PlatformWebhookResponse {
    fn from(w: &PlatformWebhook) -> Self {
        Self {
            id: w.id.clone(),
            url: w.url.clone(),
            events: w.events.clone(),
            enabled: w.enabled,
            description: w.description.clone(),
            signed: w.secret.is_some(),
            created_at: secs(w.created_at),
            updated_at: secs(w.updated_at),
        }
    }
}

/// A platform webhook, whole: a `PUT` replaces it, but for its secret.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlatformWebhookRequest {
    /// `http` or `https`; one webhook per URL.
    pub url: String,
    /// Event categories; empty or absent is every event.
    #[serde(default)]
    pub events: Vec<String>,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    /// Signs deliveries. Absent keeps the one there is (none, when made);
    /// an empty string removes it.
    #[serde(default)]
    pub secret: Option<String>,
}

impl PlatformWebhookRequest {
    fn apply(self, webhook: &mut PlatformWebhook) -> Result<(), ApiError> {
        webhook.url = self.url.trim().to_string();
        webhook.events = PlatformWebhook::categories(&self.events).map_err(ApiError::BadRequest)?;
        webhook.enabled = self.enabled.unwrap_or(true);
        webhook.description = self
            .description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        if let Some(secret) = self.secret {
            webhook.secret = Some(secret).filter(|s| !s.is_empty());
        }
        Ok(())
    }
}

/// Check `webhook` and keep it, refusing a URL another has (409).
pub async fn save(storage: &dyn WebhookStore, webhook: &PlatformWebhook) -> Result<(), ApiError> {
    webhook.validate().map_err(ApiError::BadRequest)?;
    let taken = storage
        .list_platform_webhooks()
        .await
        .map_err(internal)?
        .into_iter()
        .any(|w| w.id != webhook.id && w.url == webhook.url);
    if taken {
        return Err(ApiError::Conflict(format!(
            "A platform webhook to {} exists",
            webhook.url
        )));
    }
    storage
        .put_platform_webhook(webhook)
        .await
        .map_err(internal)
}

async fn by_id(storage: &dyn WebhookStore, id: &str) -> Result<PlatformWebhook, ApiError> {
    storage
        .get_platform_webhook(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Platform webhook {id} not found")))
}

/// GET /api/v1/system/webhooks — by URL.
#[utoipa::path(
    get,
    path = "/api/v1/system/webhooks",
    tag = "webhooks",
    operation_id = "platform_webhooks_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PlatformWebhookResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform_webhooks(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let hooks: Vec<PlatformWebhookResponse> = storage(&state)?
        .list_platform_webhooks()
        .await
        .map_err(internal)?
        .iter()
        .map(PlatformWebhookResponse::from)
        .collect();
    Ok(Json(crate::page::paginate(
        hooks,
        &page,
        crate::page::Order::Ascending,
        |w| format!("{}/{}", w.url, w.id),
    )?))
}

/// GET /api/v1/system/webhooks/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/webhooks/{id}",
    tag = "webhooks",
    operation_id = "platform_webhooks_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PlatformWebhookResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let webhook = by_id(storage(&state)?.as_ref(), &id).await?;
    Ok(Json(PlatformWebhookResponse::from(&webhook)))
}

/// POST /api/v1/system/webhooks — 409 when the URL has one.
#[utoipa::path(
    post,
    path = "/api/v1/system/webhooks",
    tag = "webhooks",
    operation_id = "platform_webhooks_create",
    request_body = PlatformWebhookRequest,
    responses(
        (status = 201, description = "OK", body = PlatformWebhookResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<PlatformWebhookRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let mut webhook = PlatformWebhook::new("");
    req.apply(&mut webhook)?;
    save(storage(&state)?.as_ref(), &webhook).await?;
    announce(&state, &webhook.id).await;
    Ok((
        StatusCode::CREATED,
        Json(PlatformWebhookResponse::from(&webhook)),
    ))
}

/// PUT /api/v1/system/webhooks/{id} — replaces it whole, but for a secret
/// left out.
#[utoipa::path(
    put,
    path = "/api/v1/system/webhooks/{id}",
    tag = "webhooks",
    operation_id = "platform_webhooks_update",
    params(("id" = String, Path)),
    request_body = PlatformWebhookRequest,
    responses(
        (status = 200, description = "OK", body = PlatformWebhookResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_platform_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<PlatformWebhookRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut webhook = by_id(storage.as_ref(), &id).await?;
    req.apply(&mut webhook)?;
    webhook.updated_at = SystemTime::now();
    save(storage.as_ref(), &webhook).await?;
    announce(&state, &webhook.id).await;
    Ok(Json(PlatformWebhookResponse::from(&webhook)))
}

/// DELETE /api/v1/system/webhooks/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/webhooks/{id}",
    tag = "webhooks",
    operation_id = "platform_webhooks_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    if !storage
        .delete_platform_webhook(&id)
        .await
        .map_err(internal)?
    {
        return Err(ApiError::NotFound(format!(
            "Platform webhook {id} not found"
        )));
    }
    announce(&state, &id).await;
    Ok(StatusCode::NO_CONTENT)
}
