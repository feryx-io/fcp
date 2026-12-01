//! Email relays (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5, §3): the platform's
//! SMTP relay, a tenant's own, and a test email through either. The
//! password is written, never read back.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::extract::State;
use axum::{Extension, Json};
use fcp_core::email_relay::{EmailRelay, EmailRelayStore, RelaySecurity, StoredRelay};
use fcp_core::TenantId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// How long a test email may take.
const TEST_TIMEOUT: Duration = Duration::from_secs(20);

fn store(state: &ApiState) -> Result<&Arc<dyn EmailRelayStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.email_relay_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Email relays are not stored here".into()))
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

/// A relay as the API shows it: everything but the password.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RelayView {
    pub host: String,
    pub port: u16,
    pub security: RelaySecurity,
    pub username: Option<String>,
    /// A password is kept (it is never returned).
    pub has_password: bool,
    pub from_address: String,
    pub from_name: Option<String>,
    pub reply_to: Option<String>,
    pub updated_by: Option<String>,
    pub updated_at: String,
}

impl From<StoredRelay> for RelayView {
    fn from(s: StoredRelay) -> Self {
        Self {
            host: s.relay.host,
            port: s.relay.port,
            security: s.relay.security,
            username: s.relay.username,
            has_password: s.relay.password.is_some_and(|p| !p.is_empty()),
            from_address: s.relay.from_address,
            from_name: s.relay.from_name,
            reply_to: s.relay.reply_to,
            updated_by: s.updated_by,
            updated_at: crate::time::format_system_time(s.updated_at),
        }
    }
}

/// A relay to keep or try.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct RelayInput {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub security: RelaySecurity,
    #[serde(default)]
    pub username: Option<String>,
    /// Absent or null: keep the password there is; empty: no password.
    #[serde(default)]
    pub password: Option<String>,
    pub from_address: String,
    #[serde(default)]
    pub from_name: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
}

fn default_port() -> u16 {
    587
}

impl RelayInput {
    /// The relay this input makes, the kept password used where none is
    /// given; checked.
    fn relay(self, kept: Option<&EmailRelay>) -> Result<EmailRelay, ApiError> {
        let password = match self.password {
            Some(p) => Some(p),
            None => kept.and_then(|k| k.password.clone()),
        };
        let relay = EmailRelay {
            host: self.host,
            port: self.port,
            security: self.security,
            username: self.username,
            password,
            from_address: self.from_address,
            from_name: self.from_name,
            reply_to: self.reply_to,
        }
        .normalized();
        relay.validate().map_err(ApiError::BadRequest)?;
        Ok(relay)
    }
}

/// The platform's relay, if it has one.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformRelay {
    pub relay: Option<RelayView>,
}

/// A tenant's own relay, and whether the platform's is there to fall back
/// on.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TenantRelay {
    /// The tenant's own relay; none sends through the platform's.
    pub relay: Option<RelayView>,
    /// The platform has a relay of its own in the database.
    pub platform_relay: bool,
}

/// Send a test email to `to`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct RelayTestRequest {
    pub to: String,
    /// A relay to try instead of the one kept (the form before it is
    /// saved); its password, when absent, is the kept one's.
    #[serde(default)]
    pub relay: Option<RelayInput>,
}

/// What the test came to.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RelayTestResult {
    pub sent: bool,
    /// The relay's or the connection's error, when it was not sent.
    pub error: Option<String>,
}

async fn kept(
    state: &ApiState,
    tenant: Option<&TenantId>,
) -> Result<Option<StoredRelay>, ApiError> {
    store(state)?
        .get_email_relay(tenant)
        .await
        .map_err(internal)
}

async fn put(
    state: &ApiState,
    tenant: Option<&TenantId>,
    input: RelayInput,
    by: &str,
) -> Result<RelayView, ApiError> {
    let before = kept(state, tenant).await?;
    let relay = input.relay(before.as_ref().map(|s| &s.relay))?;
    store(state)?
        .put_email_relay(tenant, &relay, Some(by))
        .await
        .map_err(internal)?;
    tracing::info!(tenant = ?tenant.map(|t| t.to_string()), host = %relay.host, by, "Email relay saved");
    kept(state, tenant)
        .await?
        .map(RelayView::from)
        .ok_or_else(|| ApiError::Internal("The relay was not kept".into()))
}

/// Send the test: through the relay given, else `tenant`'s kept one (for a
/// tenant, its own else the platform's).
async fn test(
    state: &ApiState,
    tenant: Option<&TenantId>,
    req: RelayTestRequest,
    by: &str,
) -> Result<RelayTestResult, ApiError> {
    let to = req.to.trim().to_string();
    if !fcp_core::email_relay::looks_like_address(&to) {
        return Err(ApiError::BadRequest(format!(
            "{to} is not an email address"
        )));
    }
    let relay = match req.relay {
        Some(input) => {
            let before = kept(state, tenant).await?;
            input.relay(before.as_ref().map(|s| &s.relay))?
        }
        None => {
            let found = match tenant {
                Some(t) => store(state)?
                    .email_relay_for(t)
                    .await
                    .map_err(internal)?
                    .map(|(r, _)| r),
                None => kept(state, None).await?.map(|s| s.relay),
            };
            found.ok_or_else(|| ApiError::BadRequest("No email relay is set".into()))?
        }
    };
    let outgoing = fcp_notify::relay::Outgoing {
        to: to.clone(),
        subject: "Test email from your phone system".into(),
        text: format!(
            "This is a test email sent through {}:{} at {by}'s request.\n\n\
             If you are reading it, the relay works.\n",
            relay.host, relay.port
        ),
        html: None,
        attachments: Vec::new(),
    };
    let result = fcp_notify::relay::send(&relay, &outgoing, TEST_TIMEOUT).await;
    tracing::info!(host = %relay.host, to = %to, sent = result.is_ok(), by, "Test email");
    // Kept with the other deliveries, so the list shows what was tried.
    if let Some(deliveries) = state
        .storage
        .as_ref()
        .and_then(|s| s.email_delivery_store())
    {
        let new = fcp_core::email_delivery::NewDelivery {
            tenant_id: tenant.copied(),
            kind: fcp_core::email_delivery::DeliveryKind::Test,
            reference: None,
            to_address: to.clone(),
            subject: outgoing.subject.clone(),
            due_at: std::time::SystemTime::now(),
            awaiting_transcription: false,
        };
        let (status, error) = match &result {
            Ok(()) => (fcp_core::email_delivery::DeliveryStatus::Sent, None),
            Err(e) => (
                fcp_core::email_delivery::DeliveryStatus::Failed,
                Some(format!("{e:#}")),
            ),
        };
        if let Err(e) = deliveries
            .record_email(&new, status, error.as_deref())
            .await
        {
            tracing::warn!(error = %e, "Test email not recorded");
        }
    }
    Ok(match result {
        Ok(()) => RelayTestResult {
            sent: true,
            error: None,
        },
        Err(e) => RelayTestResult {
            sent: false,
            error: Some(format!("{e:#}")),
        },
    })
}

/// GET /system/email/relay — the platform's relay.
#[utoipa::path(
    get,
    path = "/api/v1/system/email/relay",
    tag = "email",
    operation_id = "email_get_platform_relay",
    responses(
        (status = 200, description = "OK", body = PlatformRelay),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<PlatformRelay>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(PlatformRelay {
        relay: kept(&state, None).await?.map(RelayView::from),
    }))
}

/// PUT /system/email/relay — keep the platform's relay.
#[utoipa::path(
    put,
    path = "/api/v1/system/email/relay",
    tag = "email",
    operation_id = "email_put_platform_relay",
    request_body = RelayInput,
    responses(
        (status = 200, description = "OK", body = RelayView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_platform_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(input): Json<RelayInput>,
) -> Result<Json<RelayView>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(put(&state, None, input, &identity.actor()).await?))
}

/// DELETE /system/email/relay — forget the platform's relay (the events
/// server's file, if it names one, is used again).
#[utoipa::path(
    delete,
    path = "/api/v1/system/email/relay",
    tag = "email",
    operation_id = "email_delete_platform_relay",
    responses(
        (status = 200, description = "OK", body = PlatformRelay),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<PlatformRelay>, ApiError> {
    require_platform(&identity)?;
    store(&state)?
        .delete_email_relay(None)
        .await
        .map_err(internal)?;
    Ok(Json(PlatformRelay { relay: None }))
}

/// POST /system/email/relay/test — a test email through the platform's
/// relay, or the one given.
#[utoipa::path(
    post,
    path = "/api/v1/system/email/relay/test",
    tag = "email",
    operation_id = "email_test_platform_relay",
    request_body = RelayTestRequest,
    responses(
        (status = 200, description = "OK", body = RelayTestResult),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_platform_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<RelayTestRequest>,
) -> Result<Json<RelayTestResult>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(test(&state, None, req, &identity.actor()).await?))
}

async fn tenant_view(state: &ApiState, tenant: &TenantId) -> Result<TenantRelay, ApiError> {
    Ok(TenantRelay {
        relay: kept(state, Some(tenant)).await?.map(RelayView::from),
        platform_relay: kept(state, None).await?.is_some(),
    })
}

/// GET /email/relay — the tenant's own relay.
#[utoipa::path(
    get,
    path = "/api/v1/email/relay",
    tag = "email",
    operation_id = "email_get_relay",
    responses(
        (status = 200, description = "OK", body = TenantRelay),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_relay(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
) -> Result<Json<TenantRelay>, ApiError> {
    Ok(Json(tenant_view(&state, &tenant.0).await?))
}

/// PUT /email/relay — keep the tenant's own relay.
#[utoipa::path(
    put,
    path = "/api/v1/email/relay",
    tag = "email",
    operation_id = "email_put_relay",
    request_body = RelayInput,
    responses(
        (status = 200, description = "OK", body = TenantRelay),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(input): Json<RelayInput>,
) -> Result<Json<TenantRelay>, ApiError> {
    put(&state, Some(&tenant.0), input, &identity.actor()).await?;
    Ok(Json(tenant_view(&state, &tenant.0).await?))
}

/// DELETE /email/relay — back to the platform's relay.
#[utoipa::path(
    delete,
    path = "/api/v1/email/relay",
    tag = "email",
    operation_id = "email_delete_relay",
    responses(
        (status = 200, description = "OK", body = TenantRelay),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_relay(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
) -> Result<Json<TenantRelay>, ApiError> {
    store(&state)?
        .delete_email_relay(Some(&tenant.0))
        .await
        .map_err(internal)?;
    Ok(Json(tenant_view(&state, &tenant.0).await?))
}

/// POST /email/relay/test — a test email through the tenant's relay (its
/// own, else the platform's), or the one given.
#[utoipa::path(
    post,
    path = "/api/v1/email/relay/test",
    tag = "email",
    operation_id = "email_test_relay",
    request_body = RelayTestRequest,
    responses(
        (status = 200, description = "OK", body = RelayTestResult),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn test_relay(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<RelayTestRequest>,
) -> Result<Json<RelayTestResult>, ApiError> {
    Ok(Json(
        test(&state, Some(&tenant.0), req, &identity.actor()).await?,
    ))
}
