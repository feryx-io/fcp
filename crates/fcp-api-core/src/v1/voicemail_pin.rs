//! Voicemail PIN policy and lockout (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.1,
//! §2.3, §3): the tenant's policy and the platform's default, a mailbox's
//! lock and its unlock, and "would this PIN do?" for the forms.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::extract::{Path, State};
use axum::{Extension, Json};
use fcp_core::storage::{TenantStore, VoicemailStore};
use fcp_core::voicemail_pin::VoicemailPinPolicy;
use fcp_core::{TenantId, VoicemailMailbox};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// The storage, or an error.
macro_rules! require_storage {
    ($state:expr) => {
        $state.storage.as_ref().ok_or_else(|| {
            ApiError::NotFound("Storage is required but not configured".to_string())
        })?
    };
}

/// `pin` checked against `tenant`'s policy for a mailbox at `extension`,
/// and hashed.
pub(crate) async fn checked_pin(
    state: &ApiState,
    tenant: &TenantId,
    pin: &str,
    extension: &str,
) -> Result<String, ApiError> {
    let storage = require_storage!(state);
    let policy = storage
        .voicemail_pin_policy(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    policy
        .check(pin, Some(extension))
        .map_err(|rule| ApiError::BadRequest(capitalise(&rule.to_string())))?;
    VoicemailMailbox::hashed_pin(pin).map_err(ApiError::BadRequest)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// A mailbox's PIN changed or its lock lifted by `by`: its wrong PINs
/// forgotten, and the lock's lifting told when there was one.
pub(crate) async fn lock_lifted(state: &ApiState, mailbox: &VoicemailMailbox, by: &str) {
    let Some(storage) = state.storage.as_ref() else {
        return;
    };
    if let Ok(true) = storage.clear_pin_lock(&mailbox.id, Some(by)).await {
        tracing::info!(mailbox = %mailbox.id, by, "A voicemail mailbox's lock was lifted");
        state
            .publish_event(fcp_events::PlatformEvent::Voicemail(
                fcp_events::VoicemailEvent::PinUnlocked {
                    tenant_id: mailbox.tenant_id,
                    mailbox_id: mailbox.id.clone(),
                    by: by.to_string(),
                    timestamp: SystemTime::now(),
                },
            ))
            .await;
    }
}

/// A user's hoteling PIN checked against `tenant`'s policy (their
/// extension refused) and hashed (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.8).
pub(crate) async fn checked_user_pin(
    state: &ApiState,
    tenant: &TenantId,
    pin: &str,
    extension: Option<&str>,
) -> Result<String, ApiError> {
    let storage = require_storage!(state);
    let policy = storage
        .voicemail_pin_policy(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    policy
        .check(pin, extension)
        .map_err(|rule| ApiError::BadRequest(capitalise(&rule.to_string())))?;
    VoicemailMailbox::hashed_pin(pin).map_err(ApiError::BadRequest)
}

/// A user's hoteling PIN changed or its lock lifted by `by`: its wrong
/// PINs forgotten, and the lifting told when it was locked.
pub(crate) async fn user_lock_lifted(state: &ApiState, user: &fcp_core::User, by: &str) {
    let Some(storage) = state.storage.as_ref() else {
        return;
    };
    if let Ok(true) = storage
        .clear_user_pin_lock(&user.id.to_string(), Some(by))
        .await
    {
        tracing::info!(user = %user.username, by, "A user's hoteling PIN lock was lifted");
        state
            .publish_event(fcp_events::PlatformEvent::User(
                fcp_events::UserEvent::HotelingPinUnlocked {
                    tenant_id: user.tenant_id,
                    user_id: user.id.to_string(),
                    by: by.to_string(),
                    timestamp: SystemTime::now(),
                },
            ))
            .await;
    }
}

/// Each user's hoteling PIN lock filled in.
pub(crate) async fn with_user_locks(
    state: &ApiState,
    tenant: &TenantId,
    users: &mut [crate::v1::users::UserResponse],
) -> Result<(), ApiError> {
    let storage = require_storage!(state);
    let locks = storage
        .list_user_pin_locks(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let now = SystemTime::now();
    for u in users.iter_mut() {
        if let Some((_, lock)) = locks.iter().find(|(id, _)| *id == u.id) {
            let locked = lock.is_locked(now);
            u.hoteling_pin_locked = locked;
            u.hoteling_pin_locked_until = locked
                .then_some(lock.locked_until)
                .flatten()
                .map(crate::time::format_system_time);
        }
    }
    Ok(())
}

/// POST /users/{username}/pin/unlock — lift a user's hoteling PIN lock and
/// forget its wrong PINs.
#[utoipa::path(
    post,
    path = "/api/v1/users/{username}/pin/unlock",
    tag = "users",
    operation_id = "users_unlock_pin",
    params(("username" = String, Path)),
    responses(
        (status = 200, description = "OK", body = crate::v1::users::UserResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn unlock_user_pin(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(username): Path<String>,
) -> Result<Json<crate::v1::users::UserResponse>, ApiError> {
    let storage = require_storage!(state);
    let user = fcp_core::storage::CredentialStore::get_user_in_tenant(
        storage.as_ref(),
        &username,
        &tenant.0,
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?
    .filter(|u| u.tenant_id == tenant.0)
    .ok_or_else(|| ApiError::NotFound(format!("User '{username}' not found")))?;
    user_lock_lifted(&state, &user, &identity.actor()).await;
    let mut view = [crate::v1::users::UserResponse::from(user)];
    with_user_locks(&state, &tenant.0, &mut view).await?;
    let [view] = view;
    Ok(Json(view))
}

/// Each mailbox's wrong PINs and lock filled in.
pub(crate) async fn with_locks(
    state: &ApiState,
    tenant: &TenantId,
    mailboxes: &mut [crate::v1::voicemail::MailboxResponse],
) -> Result<(), ApiError> {
    let storage = require_storage!(state);
    let locks = storage
        .list_pin_locks(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let now = SystemTime::now();
    for m in mailboxes.iter_mut() {
        if let Some((_, lock)) = locks.iter().find(|(id, _)| *id == m.id) {
            let locked = lock.is_locked(now);
            m.pin_locked = locked;
            m.failed_pin_attempts = if lock.locked && !locked {
                0
            } else {
                lock.failed_attempts
            };
            m.pin_locked_until = locked
                .then_some(lock.locked_until)
                .flatten()
                .map(crate::time::format_system_time);
        }
    }
    Ok(())
}

/// A tenant's PIN policy, and whether it is the platform's.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PinPolicyView {
    pub policy: VoicemailPinPolicy,
    /// The tenant has none of its own: this is the platform's.
    pub inherited: bool,
}

/// GET /voicemail/pin-policy — the policy the tenant's mailboxes are under.
#[utoipa::path(
    get,
    path = "/api/v1/voicemail/pin-policy",
    tag = "voicemail",
    operation_id = "voicemail_get_pin_policy",
    responses(
        (status = 200, description = "OK", body = PinPolicyView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_policy(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
) -> Result<Json<PinPolicyView>, ApiError> {
    let storage = require_storage!(state);
    let own = storage
        .get_tenant(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .and_then(|t| t.voicemail_pin);
    let policy = storage
        .voicemail_pin_policy(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(PinPolicyView {
        policy,
        inherited: own.is_none(),
    }))
}

/// PUT /voicemail/pin-policy — the tenant's own policy.
#[utoipa::path(
    put,
    path = "/api/v1/voicemail/pin-policy",
    tag = "voicemail",
    operation_id = "voicemail_put_pin_policy",
    request_body = VoicemailPinPolicy,
    responses(
        (status = 200, description = "OK", body = PinPolicyView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_policy(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Json(policy): Json<VoicemailPinPolicy>,
) -> Result<Json<PinPolicyView>, ApiError> {
    policy.validate().map_err(ApiError::BadRequest)?;
    set_tenant_policy(&state, &tenant.0, Some(policy.clone())).await?;
    Ok(Json(PinPolicyView {
        policy,
        inherited: false,
    }))
}

/// DELETE /voicemail/pin-policy — back to the platform's.
#[utoipa::path(
    delete,
    path = "/api/v1/voicemail/pin-policy",
    tag = "voicemail",
    operation_id = "voicemail_delete_pin_policy",
    responses(
        (status = 200, description = "OK", body = PinPolicyView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_policy(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
) -> Result<Json<PinPolicyView>, ApiError> {
    set_tenant_policy(&state, &tenant.0, None).await?;
    get_policy(State(state), tenant).await
}

async fn set_tenant_policy(
    state: &ApiState,
    tenant_id: &TenantId,
    policy: Option<VoicemailPinPolicy>,
) -> Result<(), ApiError> {
    let storage = require_storage!(state);
    let mut tenant = storage
        .get_tenant(tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("Tenant {tenant_id} not found")))?;
    tenant.voicemail_pin = policy;
    tenant.updated_at = SystemTime::now();
    storage
        .put_tenant(tenant)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

/// GET /system/voicemail/pin-policy — the platform's default, for tenants
/// without their own.
#[utoipa::path(
    get,
    path = "/api/v1/system/voicemail/pin-policy",
    tag = "voicemail",
    operation_id = "voicemail_get_platform_pin_policy",
    responses(
        (status = 200, description = "OK", body = VoicemailPinPolicy),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_policy(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<VoicemailPinPolicy>, ApiError> {
    require_platform(&identity)?;
    let storage = require_storage!(state);
    Ok(Json(
        storage
            .platform_voicemail_pin_policy()
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .unwrap_or_default(),
    ))
}

/// PUT /system/voicemail/pin-policy
#[utoipa::path(
    put,
    path = "/api/v1/system/voicemail/pin-policy",
    tag = "voicemail",
    operation_id = "voicemail_put_platform_pin_policy",
    request_body = VoicemailPinPolicy,
    responses(
        (status = 200, description = "OK", body = VoicemailPinPolicy),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_platform_policy(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(policy): Json<VoicemailPinPolicy>,
) -> Result<Json<VoicemailPinPolicy>, ApiError> {
    require_platform(&identity)?;
    policy.validate().map_err(ApiError::BadRequest)?;
    let storage = require_storage!(state);
    storage
        .put_platform_voicemail_pin_policy(&policy, Some(&identity.actor()))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(policy))
}

/// POST /voicemail/mailboxes/{id}/unlock — lift a mailbox's lock and
/// forget its wrong PINs.
#[utoipa::path(
    post,
    path = "/api/v1/voicemail/mailboxes/{id}/unlock",
    tag = "voicemail",
    operation_id = "voicemail_unlock_mailbox",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = crate::v1::voicemail::MailboxResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn unlock_mailbox(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    tenant: crate::auth::TenantContext,
    Path(id): Path<String>,
) -> Result<Json<crate::v1::voicemail::MailboxResponse>, ApiError> {
    let mailbox = crate::v1::voicemail::mailbox_in_tenant(&state, &id, &tenant.0).await?;
    lock_lifted(&state, &mailbox, &identity.actor()).await;
    let mut view = [crate::v1::voicemail::MailboxResponse::from(mailbox)];
    with_locks(&state, &tenant.0, &mut view).await?;
    let [view] = view;
    Ok(Json(view))
}

/// A PIN to try against the policy.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PinCheckRequest {
    pub pin: String,
    /// The mailbox it is for (its extension is refused as a PIN).
    #[serde(default)]
    pub mailbox_id: Option<String>,
}

/// Whether a PIN would do, and if not, why.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PinCheckResponse {
    pub ok: bool,
    pub reason: Option<String>,
}

/// POST /voicemail/pin-check — whether a PIN would be taken, for the forms.
#[utoipa::path(
    post,
    path = "/api/v1/voicemail/pin-check",
    tag = "voicemail",
    operation_id = "voicemail_pin_check",
    request_body = PinCheckRequest,
    responses(
        (status = 200, description = "OK", body = PinCheckResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn pin_check(
    State(state): State<ApiState>,
    tenant: crate::auth::TenantContext,
    Json(req): Json<PinCheckRequest>,
) -> Result<Json<PinCheckResponse>, ApiError> {
    let storage = require_storage!(state);
    let extension = match req.mailbox_id.as_deref().filter(|m| !m.is_empty()) {
        Some(id) => Some(
            crate::v1::voicemail::mailbox_in_tenant(&state, id, &tenant.0)
                .await?
                .extension,
        ),
        None => None,
    };
    let policy = storage
        .voicemail_pin_policy(&tenant.0)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(match policy.check(&req.pin, extension.as_deref()) {
        Ok(()) => PinCheckResponse {
            ok: true,
            reason: None,
        },
        Err(rule) => PinCheckResponse {
            ok: false,
            reason: Some(capitalise(&rule.to_string())),
        },
    }))
}
