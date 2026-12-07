//! Self-service API endpoints for end users.
//!
//! All endpoints are scoped to the authenticated user via JWT claims.
//! Route prefix: `/api/v1/me/*`

use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::auth_session::{Claims, Me};
use axum::{
    extract::{Multipart, Path, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use fcp_core::{
    storage::{password, ConferenceStore, VoicemailStore},
    CredentialStore, GreetingType, MessageStatus, UserId, VoicemailGreeting,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::SystemTime;
use tracing::info;

/// Helper macro to get storage or return error.
macro_rules! require_storage {
    ($state:expr) => {
        $state
            .storage
            .as_ref()
            .ok_or_else(|| ApiError::Internal("Storage not configured".to_string()))?
    };
}

pub(crate) async fn load_claims_user(
    storage: &std::sync::Arc<fcp_core::DynStorage>,
    claims: &Claims,
    state: &ApiState,
) -> Result<fcp_core::User, ApiError> {
    let tenant_id = resolve_tenant_from_claims(claims, state);
    storage
        .get_user_in_tenant(&claims.sub, &tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("User not found".to_string()))
}

// ---- Profile Endpoints ----

/// Profile response (limited fields for end users).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProfileResponse {
    pub username: String,
    /// The name the user is shown by: their display name, else their first
    /// and last name.
    pub display_name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub phone_number: Option<String>,
    pub extension: Option<String>,
    pub department: Option<String>,
    pub job_title: Option<String>,
    pub location: Option<String>,
    pub language: String,
    pub timezone: String,
    pub role: String,
    pub has_profile_picture: bool,
    /// Listed in the tenant's directory for its users.
    pub directory_listed: bool,
    /// The tenant lets its users take themselves out of the directory, or
    /// put themselves back (`directory_listed` on `PUT /me/profile`).
    pub may_change_directory_listing: bool,
}

/// Whether `user`'s tenant lets its users change their own listing; a
/// tenant with no row does not.
pub(crate) async fn may_change_listing(
    storage: &std::sync::Arc<fcp_core::DynStorage>,
    user: &fcp_core::User,
) -> Result<bool, ApiError> {
    use fcp_core::TenantStore;
    Ok(storage
        .get_tenant(&user.tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .is_some_and(|t| t.directory.users_may_unlist))
}

fn profile_of(user: fcp_core::User, may_change_directory_listing: bool) -> ProfileResponse {
    ProfileResponse {
        has_profile_picture: user.profile_picture.is_some(),
        role: crate::v1::auth_session::role_to_string(&user.role),
        directory_listed: user.directory_listed,
        may_change_directory_listing,
        display_name: user.shown_name(),
        username: user.username,
        first_name: user.first_name,
        last_name: user.last_name,
        email: user.email,
        phone_number: user.phone_number,
        extension: user.extension,
        department: user.department,
        job_title: user.job_title,
        location: user.location,
        language: user.language,
        timezone: user.timezone,
    }
}

/// GET /me/profile
#[utoipa::path(
    get,
    path = "/api/v1/me/profile",
    tag = "self_service",
    operation_id = "self_service_get_profile",
    responses(
        (status = 200, description = "OK", body = ProfileResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_profile(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);

    let user = load_claims_user(storage, &claims, &state).await?;
    let may_change = may_change_listing(storage, &user).await?;
    Ok(Json(profile_of(user, may_change)))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateProfileRequest {
    /// One that is only the first and last name is not kept, so the user
    /// goes on reading as their names.
    pub display_name: Option<String>,
    /// An empty string clears it; refused (403) for a user the tenant's
    /// SCIM provisioner keeps.
    #[serde(default)]
    pub first_name: Option<String>,
    /// As `first_name`.
    #[serde(default)]
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub phone_number: Option<String>,
    pub timezone: Option<String>,
    pub language: Option<String>,
    /// Listed in the tenant's directory, or not: 403 unless the tenant
    /// lets its users change it (`directory.users_may_unlist`).
    #[serde(default)]
    pub directory_listed: Option<bool>,
}

/// PUT /me/profile
#[utoipa::path(
    put,
    path = "/api/v1/me/profile",
    tag = "self_service",
    operation_id = "self_service_update_profile",
    request_body = UpdateProfileRequest,
    responses(
        (status = 200, description = "OK", body = ProfileResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_profile(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);

    let mut user = load_claims_user(storage, &claims, &state).await?;
    let before = user.clone();
    crate::validation::validate_display_name(&body.display_name)?;
    crate::validation::validate_person_name("first_name", &body.first_name)?;
    crate::validation::validate_person_name("last_name", &body.last_name)?;

    if let Some(display_name) = body.display_name {
        user.display_name = Some(display_name);
    }
    let named = |n: String| Some(n.trim().to_string()).filter(|n| !n.is_empty());
    if let Some(first_name) = body.first_name {
        user.first_name = named(first_name);
    }
    if let Some(last_name) = body.last_name {
        user.last_name = named(last_name);
    }
    if user.scim_managed
        && (user.first_name != before.first_name || user.last_name != before.last_name)
    {
        return Err(ApiError::Forbidden(
            "Your name comes from your organization's directory".to_string(),
        ));
    }
    crate::greeting::settle_display_name(&mut user);
    if let Some(email) = body.email {
        user.email = Some(email);
    }
    if let Some(phone_number) = body.phone_number {
        user.phone_number = Some(phone_number);
    }
    if let Some(timezone) = body.timezone {
        user.timezone = timezone;
    }
    if let Some(language) = body.language {
        user.language = language;
    }
    let may_change = may_change_listing(storage, &user).await?;
    if let Some(listed) = body
        .directory_listed
        .filter(|l| *l != user.directory_listed)
    {
        if !may_change {
            return Err(ApiError::Forbidden(
                "Your administrator sets whether you are listed in the directory".to_string(),
            ));
        }
        user.directory_listed = listed;
        info!(username = %claims.sub, listed, "User changed their directory listing");
    }
    user.updated_at = SystemTime::now();

    storage
        .put_user(user.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    crate::greeting::user_renamed(&state, &before, &user);
    info!(username = %claims.sub, "User updated own profile");

    Ok(Json(profile_of(user, may_change)))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// PUT /me/password
#[utoipa::path(
    put,
    path = "/api/v1/me/password",
    tag = "self_service",
    operation_id = "self_service_change_password",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn change_password(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    // A password is changed by its owner, signed in: not by a token.
    if claims.personal {
        return Err(ApiError::Forbidden(
            "Sign in to change your password".to_string(),
        ));
    }
    let storage = require_storage!(state);

    let mut user = load_claims_user(storage, &claims, &state).await?;

    // Verify current password
    let valid = password::verify_password(&body.current_password, &user.password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if !valid {
        return Err(ApiError::Unauthorized(
            "Current password is incorrect".to_string(),
        ));
    }

    // Hash new password
    let password_hash = password::hash_password(&body.new_password)
        .map_err(|e| ApiError::BadRequest(format!("Password validation failed: {}", e)))?;

    user.password = password_hash;
    if user.digest_password.is_none() {
        // Over the SIP name, which a rename keeps (`docs/USERS.md` §6).
        user.sip_ha1_hash = Some(password::compute_ha1(
            user.sip_name(),
            &state.realm(),
            &body.new_password,
        ));
        user.sip_provisioning_password = None;
    }
    user.password_last_reset = Some(SystemTime::now());
    // Failures against the old password do not count toward the new one.
    user.failed_login_attempts = 0;
    user.updated_at = SystemTime::now();

    let user_id = user.id;
    storage
        .put_user(user)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    // Everywhere else this user is signed in, they are signed out.
    let keep = claims.sid.as_deref().and_then(|s| s.parse().ok());
    crate::v1::auth_session::revoke_sessions(&state, &user_id, keep.as_ref(), "password changed")
        .await;

    info!(username = %claims.sub, "User changed own password");

    Ok(StatusCode::NO_CONTENT)
}

// ---- Voicemail Endpoints ----

/// Mailbox response (reuse same shape as admin).
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = me::MailboxResponse)]
pub struct MailboxResponse {
    pub id: String,
    pub extension: String,
    pub enabled: bool,
    pub max_message_duration: u32,
    pub max_messages: u32,
    pub email_notification: bool,
    pub email_address: Option<String>,
    pub attach_audio: bool,
    /// A message is deleted once it has been emailed.
    pub delete_after_email: bool,
    pub retention_days: Option<u32>,
    /// The greeting chosen: `standard`, `personalized` or `own`; `null` is
    /// the default — personalized with a first and last name, standard
    /// otherwise.
    pub greeting_choice: Option<String>,
    /// The name a personalized greeting says: `full_name`, `display_name`
    /// or `recorded`.
    pub greeting_name: String,
    /// What callers hear now: `standard`, `personalized` or `own`.
    pub greeting_heard: String,
    /// Locked after too many wrong PINs at the phone; setting a new PIN
    /// here unlocks it (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.3).
    pub pin_locked: bool,
    /// When the lock ends (RFC 3339); none while locked: until a new PIN or
    /// an administrator.
    pub pin_locked_until: Option<String>,
}

impl MailboxResponse {
    /// With the mailbox's lock, as it is now.
    async fn with_lock(mut self, state: &ApiState) -> Self {
        if let Some(storage) = state.storage.as_ref() {
            if let Ok(Some(lock)) = storage.pin_lock(&self.id).await {
                if lock.is_locked(SystemTime::now()) {
                    self.pin_locked = true;
                    self.pin_locked_until = lock.locked_until.map(crate::time::format_system_time);
                }
            }
        }
        self
    }
}

impl From<fcp_core::VoicemailMailbox> for MailboxResponse {
    fn from(mailbox: fcp_core::VoicemailMailbox) -> Self {
        Self {
            greeting_choice: mailbox.greeting_choice.map(|c| c.to_string()),
            greeting_name: mailbox.greeting_name.to_string(),
            greeting_heard: crate::v1::voicemail::greeting_heard(&mailbox).to_string(),
            id: mailbox.id,
            extension: mailbox.extension,
            enabled: mailbox.enabled,
            max_message_duration: mailbox.max_message_duration,
            max_messages: mailbox.max_messages,
            email_notification: mailbox.email_notification,
            email_address: mailbox.email_address,
            attach_audio: mailbox.attach_audio,
            delete_after_email: mailbox.delete_after_email,
            retention_days: mailbox.retention_days,
            pin_locked: false,
            pin_locked_until: None,
        }
    }
}

/// GET /me/voicemail
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail",
    tag = "self_service",
    operation_id = "self_service_get_voicemail",
    responses(
        (status = 200, description = "OK", body = MailboxResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_voicemail(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    Ok(Json(MailboxResponse::from(mailbox).with_lock(&state).await))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateVoicemailRequest {
    pub pin: Option<String>,
    pub email_notification: Option<bool>,
    pub email_address: Option<String>,
    pub attach_audio: Option<bool>,
    /// Delete a message once it has been emailed.
    pub delete_after_email: Option<bool>,
    /// `standard`, `personalized` or `own`; empty returns to the default.
    #[serde(default)]
    pub greeting_choice: Option<String>,
    /// `full_name`, `display_name` or `recorded`.
    #[serde(default)]
    pub greeting_name: Option<String>,
}

/// PUT /me/voicemail
#[utoipa::path(
    put,
    path = "/api/v1/me/voicemail",
    tag = "self_service",
    operation_id = "self_service_update_voicemail",
    request_body = UpdateVoicemailRequest,
    responses(
        (status = 200, description = "OK", body = MailboxResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_voicemail(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<UpdateVoicemailRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mut mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let pin_set = body.pin.is_some();
    if let Some(pin) = body.pin {
        mailbox.pin = crate::v1::voicemail_pin::checked_pin(
            &state,
            &mailbox.tenant_id,
            &pin,
            &mailbox.extension,
        )
        .await?;
    }
    if let Some(email_notification) = body.email_notification {
        mailbox.email_notification = email_notification;
    }
    if let Some(email_address) = body.email_address {
        let email_address = email_address.trim().to_string();
        if !email_address.is_empty() && !fcp_core::email_relay::looks_like_address(&email_address) {
            return Err(ApiError::BadRequest(format!(
                "{email_address} is not an email address"
            )));
        }
        mailbox.email_address = (!email_address.is_empty()).then_some(email_address);
    }
    if let Some(attach_audio) = body.attach_audio {
        mailbox.attach_audio = attach_audio;
    }
    if let Some(delete_after_email) = body.delete_after_email {
        mailbox.delete_after_email = delete_after_email;
    }
    if let Some(choice) = &body.greeting_choice {
        mailbox.greeting_choice = crate::v1::voicemail::parse_greeting_choice(Some(choice))?;
    }
    if let Some(name) = &body.greeting_name {
        mailbox.greeting_name = crate::v1::voicemail::parse_greeting_name(name)?;
    }
    mailbox.updated_at = SystemTime::now();

    storage
        .put_mailbox(mailbox.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let mailbox = crate::v1::voicemail::refresh_greeting(&state, mailbox).await?;

    // The owner's new PIN lifts a lock.
    if pin_set {
        crate::v1::voicemail_pin::lock_lifted(&state, &mailbox, &claims.sub).await;
    }

    info!(username = %claims.sub, "User updated own voicemail settings");

    Ok(Json(MailboxResponse::from(mailbox).with_lock(&state).await))
}

/// Mailbox stats response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = me::MailboxStatsResponse)]
pub struct MailboxStatsResponse {
    pub mailbox_id: String,
    pub total_messages: usize,
    pub new_messages: usize,
    pub heard_messages: usize,
    pub saved_messages: usize,
}

/// GET /me/voicemail/stats
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail/stats",
    tag = "self_service",
    operation_id = "self_service_get_voicemail_stats",
    responses(
        (status = 200, description = "OK", body = MailboxStatsResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_voicemail_stats(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let messages = storage
        .list_messages(&mailbox.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let total = messages.len();
    let new_count = messages
        .iter()
        .filter(|m| m.status == MessageStatus::New)
        .count();
    let heard = messages
        .iter()
        .filter(|m| m.status == MessageStatus::Heard)
        .count();
    let saved = messages
        .iter()
        .filter(|m| m.status == MessageStatus::Saved)
        .count();

    Ok(Json(MailboxStatsResponse {
        mailbox_id: mailbox.id,
        total_messages: total,
        new_messages: new_count,
        heard_messages: heard,
        saved_messages: saved,
    }))
}

/// Message response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = me::MessageResponse)]
pub struct MessageResponse {
    pub id: String,
    pub mailbox_id: String,
    pub caller: String,
    pub caller_name: Option<String>,
    pub status: String,
    pub priority: String,
    pub duration: u32,
    pub recording_path: String,
    pub transcription: Option<String>,
    #[serde(with = "crate::time::epoch_secs_f64")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: f64,
    #[serde(default, with = "crate::time::epoch_secs_f64_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub accessed_at: Option<f64>,
}

/// GET /me/voicemail/messages
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail/messages",
    tag = "self_service",
    operation_id = "self_service_list_voicemail_messages",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<MessageResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_voicemail_messages(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let messages = storage
        .list_messages(&mailbox.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let responses: Vec<MessageResponse> = messages.into_iter().map(message_to_response).collect();
    Ok(Json(crate::page::paginate(
        responses,
        &page,
        crate::page::Order::Descending,
        |r| format!("{:024.6}/{}", r.created_at, r.id),
    )?))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[schema(as = me::UpdateMessageRequest)]
pub struct UpdateMessageRequest {
    pub status: Option<String>,
}

/// PUT /me/voicemail/messages/:id
#[utoipa::path(
    put,
    path = "/api/v1/me/voicemail/messages/{id}",
    tag = "self_service",
    operation_id = "self_service_update_voicemail_message",
    params(("id" = String, Path)),
    request_body = UpdateMessageRequest,
    responses(
        (status = 200, description = "OK", body = MessageResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_voicemail_message(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(message_id): Path<String>,
    Json(body): Json<UpdateMessageRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let mut message = storage
        .get_message(&message_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Message not found".to_string()))?;

    // Verify ownership
    // Someone else's is not found, as a message that does not exist.
    if message.mailbox_id != mailbox.id {
        return Err(ApiError::NotFound("Message not found".to_string()));
    }

    if let Some(status_str) = body.status {
        message.status = match status_str.as_str() {
            "heard" => MessageStatus::Heard,
            "saved" => MessageStatus::Saved,
            "new" => MessageStatus::New,
            _ => {
                return Err(ApiError::BadRequest(format!(
                    "Invalid status '{}'. Must be: new, heard, saved",
                    status_str
                )));
            }
        };
        message.accessed_at = Some(SystemTime::now());
    }

    storage
        .put_message(message.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    super::voicemail::announce_counts(&state, mailbox.tenant_id, &mailbox.id).await;

    Ok(Json(message_to_response(message)))
}

/// DELETE /me/voicemail/messages/:id
#[utoipa::path(
    delete,
    path = "/api/v1/me/voicemail/messages/{id}",
    tag = "self_service",
    operation_id = "self_service_delete_voicemail_message",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_voicemail_message(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(message_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let message = storage
        .get_message(&message_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Message not found".to_string()))?;

    // Verify ownership
    // Someone else's is not found, as a message that does not exist.
    if message.mailbox_id != mailbox.id {
        return Err(ApiError::NotFound("Message not found".to_string()));
    }

    storage
        .delete_message(&message_id)
        .await
        .map_err(ApiError::storage)?;
    super::voicemail::announce_counts(&state, mailbox.tenant_id, &mailbox.id).await;

    info!(username = %claims.sub, message_id = %message_id, "User deleted voicemail message");

    Ok(StatusCode::NO_CONTENT)
}

/// GET /me/voicemail/messages/:id/audio
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail/messages/{id}/audio",
    tag = "self_service",
    operation_id = "self_service_get_message_audio",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "The audio", content_type = "audio/wav", body = Vec<u8>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_message_audio(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(message_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let message = storage
        .get_message(&message_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Message not found".to_string()))?;

    // Verify ownership
    // Someone else's is not found, as a message that does not exist.
    if message.mailbox_id != mailbox.id {
        return Err(ApiError::NotFound("Message not found".to_string()));
    }

    let data = message_audio(&state, &message, mailbox.tenant_id).await?;

    Ok((
        StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, "audio/wav"),
            (axum::http::header::CONTENT_DISPOSITION, "inline"),
        ],
        data,
    ))
}

/// A message's audio, wherever it is kept: a message a site holds is
/// fetched through the site's link (`docs/HYBRID_CONTROL_PLANE.md` §3.3).
pub(crate) async fn message_audio(
    state: &ApiState,
    message: &fcp_core::VoicemailMessage,
    tenant: fcp_core::TenantId,
) -> Result<Vec<u8>, ApiError> {
    match message.site_id {
        Some(site) => {
            let files = state.site_files.as_ref().ok_or_else(|| {
                ApiError::ServiceUnavailable(
                    "the message is at a site and no link runs here".to_string(),
                )
            })?;
            files
                .fetch(
                    site,
                    tenant,
                    "voicemail",
                    &message.recording_path.to_string_lossy(),
                )
                .await
                .map_err(|e| ApiError::ServiceUnavailable(format!("the site did not answer: {e}")))
        }
        None => tokio::fs::read(&message.recording_path)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to read recording file: {}", e))),
    }
}

/// GET /internal/voicemail/messages/{id}/audio — a message's audio for the
/// events server, which emails it (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6).
/// Its token is the one this admin holds for it (`[events] auth_token`);
/// nothing else is let in, and with no such token the route is closed.
pub async fn internal_message_audio(
    State(state): State<ApiState>,
    headers: axum::http::HeaderMap,
    Path(message_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let expected = state
        .events_server_auth_token
        .as_deref()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| ApiError::NotFound("Not found".to_string()))?;
    let given = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !fcp_core::secret::constant_time_eq(given, expected) {
        return Err(ApiError::Unauthorized(
            "Not the events server's token".to_string(),
        ));
    }
    let storage = require_storage!(state);
    let message = storage
        .get_message(&message_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Message not found".to_string()))?;
    let mailbox = storage
        .get_mailbox(&message.mailbox_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Message not found".to_string()))?;
    let data = message_audio(&state, &message, mailbox.tenant_id).await?;
    Ok((
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "audio/wav")],
        data,
    ))
}

// ---- Voicemail Greetings Endpoints ----

/// Greeting response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = me::GreetingResponse)]
pub struct GreetingResponse {
    pub greeting_type: String,
    pub is_active: bool,
    #[serde(with = "crate::time::epoch_secs_f64")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: f64,
    #[serde(default, with = "crate::time::epoch_secs_f64_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub expires_at: Option<f64>,
}

/// GET /me/voicemail/greetings
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail/greetings",
    tag = "self_service",
    operation_id = "self_service_list_voicemail_greetings",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<GreetingResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_voicemail_greetings(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let responses: Vec<GreetingResponse> = mailbox
        .greetings
        .into_iter()
        .map(|g| GreetingResponse {
            greeting_type: g.greeting_type.to_string(),
            is_active: g.is_active,
            created_at: system_time_to_epoch_secs(g.created_at),
            expires_at: g.expires_at.map(system_time_to_epoch_secs),
        })
        .collect();

    Ok(Json(crate::page::paginate(
        responses,
        &page,
        crate::page::Order::Ascending,
        |r| r.greeting_type.clone(),
    )?))
}

/// POST /me/voicemail/greetings
#[utoipa::path(
    post,
    path = "/api/v1/me/voicemail/greetings",
    tag = "self_service",
    operation_id = "self_service_upload_voicemail_greeting",
    request_body(content = crate::v1::uploads::MyGreetingUpload, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "OK", body = GreetingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn upload_voicemail_greeting(
    State(state): State<ApiState>,
    Me(claims): Me,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let greetings_dir = require_greetings_dir(&state)?;
    let (mut mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    // Parse multipart fields
    let mut greeting_type_str: Option<String> = None;
    let mut audio_data: Option<Vec<u8>> = None;
    let mut expires_in_str: Option<String> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::BadRequest(format!("Failed to read multipart field: {}", e)))?
    {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "greeting_type" => {
                greeting_type_str = Some(field.text().await.map_err(|e| {
                    ApiError::BadRequest(format!("Failed to read greeting_type: {}", e))
                })?);
            }
            "audio" => {
                let bytes = field.bytes().await.map_err(|e| {
                    ApiError::BadRequest(format!("Failed to read audio data: {}", e))
                })?;
                audio_data = Some(bytes.to_vec());
            }
            "expires_in" => {
                expires_in_str = Some(field.text().await.map_err(|e| {
                    ApiError::BadRequest(format!("Failed to read expires_in: {}", e))
                })?);
            }
            _ => {}
        }
    }

    let greeting_type_str = greeting_type_str
        .ok_or_else(|| ApiError::BadRequest("Missing 'greeting_type' field".to_string()))?;
    let audio_data =
        audio_data.ok_or_else(|| ApiError::BadRequest("Missing 'audio' file field".to_string()))?;
    if audio_data.is_empty() {
        return Err(ApiError::BadRequest("Audio file is empty".to_string()));
    }

    let greeting_type = parse_greeting_type(&greeting_type_str)?;
    let expires_at = greeting_expiry(
        expires_in_str
            .map(|h| {
                h.trim().parse::<u64>().map_err(|_| {
                    ApiError::BadRequest("expires_in must be a number of hours".to_string())
                })
            })
            .transpose()?,
    )?;

    // Create directory for this mailbox's greetings
    let mailbox_dir = greetings_dir.join(&mailbox.id);
    tokio::fs::create_dir_all(&mailbox_dir)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create greetings directory: {}", e)))?;

    // Write audio file
    let file_path = mailbox_dir.join(format!("{}.wav", greeting_type));
    tokio::fs::write(&file_path, &audio_data)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to write greeting file: {}", e)))?;

    // Create greeting (with optional expiration for temporary greetings)
    let greeting = match expires_at {
        Some(expires_at) => {
            VoicemailGreeting::with_expiration(greeting_type, file_path, expires_at)
        }
        None => VoicemailGreeting::new(greeting_type, file_path),
    };

    mailbox.take_recorded(greeting.clone());

    storage
        .put_mailbox(mailbox.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    crate::v1::voicemail::name_changed(&state, mailbox, greeting_type).await?;

    info!(username = %claims.sub, greeting_type = %greeting_type_str, "User uploaded voicemail greeting");

    Ok((
        StatusCode::CREATED,
        Json(GreetingResponse {
            greeting_type: greeting.greeting_type.to_string(),
            is_active: greeting.is_active,
            created_at: system_time_to_epoch_secs(greeting.created_at),
            expires_at: greeting.expires_at.map(system_time_to_epoch_secs),
        }),
    ))
}

/// POST /me/voicemail/greetings/synthesize
///
/// Synthesize a greeting from text using TTS.
#[utoipa::path(
    post,
    path = "/api/v1/me/voicemail/greetings/synthesize",
    tag = "self_service",
    operation_id = "self_service_synthesize_voicemail_greeting",
    request_body = SynthesizeGreetingRequest,
    responses(
        (status = 201, description = "OK", body = GreetingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn synthesize_voicemail_greeting(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<SynthesizeGreetingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let greetings_dir = require_greetings_dir(&state)?;
    let (mut mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let tts_service = state
        .tts_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("TTS service is not configured".to_string()))?;

    let greeting_type = parse_greeting_type(&body.greeting_type)?;

    if body.text.trim().is_empty() {
        return Err(ApiError::BadRequest("Text must not be empty".to_string()));
    }
    if body.text.chars().count() > MAX_GREETING_TEXT {
        return Err(ApiError::BadRequest(format!(
            "Text must not exceed {MAX_GREETING_TEXT} characters"
        )));
    }
    let expires_at = greeting_expiry(body.expires_in_hours)?;

    let language = body.language.as_deref().unwrap_or("en-US");
    let voice = body.voice.as_deref();

    // Synthesize audio via TTS
    let tenant = resolve_tenant_from_claims(&claims, &state);
    let cached_path = tts_service
        .synthesize_for(&body.text, Some(language), voice, Some(&tenant))
        .await
        .map_err(|e| ApiError::ServiceUnavailable(format!("TTS synthesis failed: {}", e)))?;

    // Copy to greeting file location
    let mailbox_dir = greetings_dir.join(&mailbox.id);
    tokio::fs::create_dir_all(&mailbox_dir)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create greetings directory: {}", e)))?;

    let file_path = mailbox_dir.join(format!("{}.wav", greeting_type));
    tokio::fs::copy(&cached_path, &file_path)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to copy synthesized audio: {}", e)))?;

    // Create greeting (with optional expiration for temporary greetings)
    let greeting = match expires_at {
        Some(expires_at) => {
            VoicemailGreeting::with_expiration(greeting_type, file_path, expires_at)
        }
        None => VoicemailGreeting::new(greeting_type, file_path),
    };

    mailbox.take_recorded(greeting.clone());

    storage
        .put_mailbox(mailbox.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    crate::v1::voicemail::name_changed(&state, mailbox, greeting_type).await?;

    info!(
        username = %claims.sub,
        greeting_type = %body.greeting_type,
        voice = ?voice,
        "User synthesized voicemail greeting via TTS"
    );

    Ok((
        StatusCode::CREATED,
        Json(GreetingResponse {
            greeting_type: greeting.greeting_type.to_string(),
            is_active: greeting.is_active,
            created_at: system_time_to_epoch_secs(greeting.created_at),
            expires_at: greeting.expires_at.map(system_time_to_epoch_secs),
        }),
    ))
}

/// The longest text a greeting is spoken from.
const MAX_GREETING_TEXT: usize = 2000;
/// The longest a temporary greeting lasts, in hours: a year.
const MAX_GREETING_HOURS: u64 = 24 * 365;

/// When a temporary greeting given `hours` ends: an absurd lifetime is
/// refused, not overflowed.
fn greeting_expiry(hours: Option<u64>) -> Result<Option<SystemTime>, ApiError> {
    match hours {
        None => Ok(None),
        Some(hours) if hours == 0 || hours > MAX_GREETING_HOURS => Err(ApiError::BadRequest(
            format!("A temporary greeting lasts between 1 and {MAX_GREETING_HOURS} hours"),
        )),
        Some(hours) => Ok(Some(
            SystemTime::now() + std::time::Duration::from_secs(hours * 3600),
        )),
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SynthesizeGreetingRequest {
    pub greeting_type: String,
    pub text: String,
    pub language: Option<String>,
    pub voice: Option<String>,
    pub expires_in_hours: Option<u64>,
}

/// DELETE /me/voicemail/greetings/:type
#[utoipa::path(
    delete,
    path = "/api/v1/me/voicemail/greetings/{greeting_type}",
    tag = "self_service",
    operation_id = "self_service_delete_voicemail_greeting",
    params(("greeting_type" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_voicemail_greeting(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(greeting_type_str): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mut mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let greeting_type = parse_greeting_type(&greeting_type_str)?;

    let had_greeting = mailbox
        .greetings
        .iter()
        .any(|g| g.greeting_type == greeting_type);
    if !had_greeting {
        return Err(ApiError::NotFound(format!(
            "Greeting '{}' not found",
            greeting_type_str
        )));
    }

    // Try to remove the audio file (best-effort)
    if let Some(g) = mailbox
        .greetings
        .iter()
        .find(|g| g.greeting_type == greeting_type)
    {
        let _ = tokio::fs::remove_file(&g.audio_path).await;
    }

    mailbox
        .greetings
        .retain(|g| g.greeting_type != greeting_type);
    mailbox.updated_at = SystemTime::now();

    storage
        .put_mailbox(mailbox.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    crate::v1::voicemail::name_changed(&state, mailbox, greeting_type).await?;

    info!(username = %claims.sub, greeting_type = %greeting_type_str, "User deleted voicemail greeting");

    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[schema(as = me::SetGreetingActiveRequest)]
pub struct SetGreetingActiveRequest {
    pub active: bool,
}

/// PUT /me/voicemail/greetings/:type/active
#[utoipa::path(
    put,
    path = "/api/v1/me/voicemail/greetings/{greeting_type}/active",
    tag = "self_service",
    operation_id = "self_service_set_voicemail_greeting_active",
    params(("greeting_type" = String, Path)),
    request_body = SetGreetingActiveRequest,
    responses(
        (status = 200, description = "OK", body = serde_json::Value),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn set_voicemail_greeting_active(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(greeting_type_str): Path<String>,
    Json(body): Json<SetGreetingActiveRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mut mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    let greeting_type = parse_greeting_type(&greeting_type_str)?;

    if !mailbox
        .greetings
        .iter()
        .any(|g| g.greeting_type == greeting_type)
    {
        return Err(ApiError::NotFound(format!(
            "Greeting '{}' not found",
            greeting_type_str
        )));
    }

    mailbox.set_greeting_active(greeting_type, body.active);

    storage
        .put_mailbox(mailbox)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "greeting_type": greeting_type_str,
        "is_active": body.active,
    })))
}

/// GET /me/voicemail/greetings/:type/audio
#[utoipa::path(
    get,
    path = "/api/v1/me/voicemail/greetings/{greeting_type}/audio",
    tag = "self_service",
    operation_id = "self_service_download_voicemail_greeting_audio",
    params(("greeting_type" = String, Path)),
    responses(
        (status = 200, description = "The audio", content_type = "audio/wav", body = Vec<u8>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn download_voicemail_greeting_audio(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(greeting_type_str): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let (mailbox, _user_id) = get_user_mailbox(
        &claims.sub,
        &resolve_tenant_from_claims(&claims, &state),
        storage,
    )
    .await?;

    // The personalized greeting is heard here too, though never uploaded.
    let greeting_type = match greeting_type_str.to_lowercase().as_str() {
        "personalized" => GreetingType::Personalized,
        other => parse_greeting_type(other)?,
    };

    let greeting = mailbox
        .greetings
        .iter()
        .find(|g| g.greeting_type == greeting_type)
        .ok_or_else(|| ApiError::NotFound(format!("Greeting '{}' not found", greeting_type_str)))?;

    let data = tokio::fs::read(&greeting.audio_path)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read greeting file: {}", e)))?;

    Ok((
        StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, "audio/wav"),
            (axum::http::header::CONTENT_DISPOSITION, "inline"),
        ],
        data,
    ))
}

// ─── Where I am (docs/E911_BLOCK_2.md §6.4) ──────────────────────────────

/// A user's declared location: where they are when no network places them.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DeclaredLocationResponse {
    pub address: crate::v1::phone_numbers::E911AddressResponse,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub declared_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: u64,
    /// False once it has expired: the platform stops using it.
    pub current: bool,
}

#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct DeclareLocationRequest {
    pub address1: String,
    pub address2: Option<String>,
    pub city: String,
    pub state: String,
    pub postal_code: String,
    #[serde(default)]
    pub country: Option<String>,
    /// RFC 5139 civic elements, as `/v1/locations` takes them.
    #[serde(flatten, default)]
    pub civic: fcp_core::phone_number::CivicElements,
}

fn unix_secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn emergency_store(
    state: &ApiState,
) -> Result<&std::sync::Arc<dyn fcp_core::e911::EmergencyStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.emergency_store())
        .ok_or_else(|| ApiError::NotFound("Emergency storage is not configured".to_string()))
}

/// `GET /v1/me/location` — where I last said I was.
#[utoipa::path(
    get,
    path = "/api/v1/me/location",
    tag = "self_service",
    operation_id = "self_service_get_my_location",
    responses(
        (status = 200, description = "OK", body = DeclaredLocationResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_my_location(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let declared = emergency_store(&state)?
        .get_declared_location(&user.tenant_id, &user.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let Some(declared) = declared else {
        return Err(ApiError::NotFound(
            "You have not declared a location".to_string(),
        ));
    };
    Ok(Json(DeclaredLocationResponse {
        current: declared.is_current(std::time::SystemTime::now()),
        address: declared.address.into(),
        declared_at: unix_secs(declared.declared_at),
        expires_at: unix_secs(declared.expires_at),
    }))
}

/// `PUT /v1/me/location` — say where I am, for emergency calls. The
/// address is validated like any other; it stands for the tenant's
/// `declared_location_ttl_secs` (a day by default).
#[utoipa::path(
    put,
    path = "/api/v1/me/location",
    tag = "self_service",
    operation_id = "self_service_declare_my_location",
    request_body = DeclareLocationRequest,
    responses(
        (status = 200, description = "OK", body = DeclaredLocationResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn declare_my_location(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<DeclareLocationRequest>,
) -> Result<axum::response::Response, ApiError> {
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;

    let problems = body.civic.problems();
    if !problems.is_empty() {
        return Err(ApiError::BadRequest(problems.join("; ")));
    }
    let address = fcp_core::E911Address {
        address1: body.address1,
        address2: body.address2,
        city: body.city,
        state: body.state,
        postal_code: body.postal_code,
        country: body.country.unwrap_or_else(|| "US".to_string()),
        validated: false,
        validated_at: None,
        validated_by: None,
        provider_reference: None,
        civic: body.civic,
    };
    let validation = state
        .e911_validator
        .validate(&address)
        .await
        .map_err(|e| ApiError::Internal(format!("Address validation failed: {e}")))?;
    if !validation.valid {
        // The same 422 the admin address-validation routes answer with.
        return Ok((
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "error": "The address could not be validated",
                "code": "unprocessable_entity",
                "issues": validation.issues,
                "notes": validation.notes,
                "validator": validation.validator,
            })),
        )
            .into_response());
    }
    let address = validation.validated_address(std::time::SystemTime::now());

    let ttl = emergency_store(&state)?
        .get_emergency_config(&user.tenant_id)
        .await
        .ok()
        .flatten()
        .map(|c| c.declared_location_ttl)
        .unwrap_or(fcp_core::e911::DEFAULT_DECLARED_LOCATION_TTL);
    let now = std::time::SystemTime::now();
    let declared = fcp_core::e911::DeclaredLocation {
        user_id: user.id,
        tenant_id: user.tenant_id,
        address,
        declared_at: now,
        expires_at: now + ttl,
    };
    emergency_store(&state)?
        .put_declared_location(&declared)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    tracing::info!(
        user = %user.username,
        tenant_id = %user.tenant_id,
        expires_in_secs = ttl.as_secs(),
        "User declared where they are"
    );
    Ok(Json(DeclaredLocationResponse {
        current: true,
        address: declared.address.into(),
        declared_at: unix_secs(declared.declared_at),
        expires_at: unix_secs(declared.expires_at),
    })
    .into_response())
}

/// `DELETE /v1/me/location` — I am no longer there.
#[utoipa::path(
    delete,
    path = "/api/v1/me/location",
    tag = "self_service",
    operation_id = "self_service_clear_my_location",
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn clear_my_location(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    emergency_store(&state)?
        .delete_declared_location(&user.tenant_id, &user.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// GET /me/calling — the user's own calling settings
/// (`docs/ENTERPRISE_CALLING.md` §3.1).
#[utoipa::path(
    get,
    path = "/api/v1/me/calling",
    tag = "self_service",
    operation_id = "self_service_get_my_calling",
    responses(
        (status = 200, description = "OK", body = crate::v1::calling::CallingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_my_calling(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let settings = crate::v1::calling::settings_of(&state, &user).await?;
    Ok(Json(crate::v1::calling::CallingResponse::of(
        &user, &settings,
    )))
}

/// PUT /me/calling
#[utoipa::path(
    put,
    path = "/api/v1/me/calling",
    tag = "self_service",
    operation_id = "self_service_update_my_calling",
    request_body = crate::v1::calling::UpdateCallingRequest,
    responses(
        (status = 200, description = "OK", body = crate::v1::calling::CallingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_my_calling(
    State(state): State<ApiState>,
    Me(claims): Me,
    Json(body): Json<crate::v1::calling::UpdateCallingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let settings = crate::v1::calling::apply(&state, &user, body, "self").await?;
    Ok(Json(crate::v1::calling::CallingResponse::of(
        &user, &settings,
    )))
}

/// An executive the user assists (`docs/ENTERPRISE_CALLING.md` §3.10).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MyExecutive {
    pub user_id: String,
    pub username: String,
    pub display_name: Option<String>,
    /// Whether the user takes this executive's calls.
    pub opted_in: bool,
    /// Whether the executive has their assistants' handling on.
    pub enabled: bool,
    pub filter: fcp_core::ExecutiveFilter,
}

/// GET /me/executives — the executives the user assists.
#[utoipa::path(
    get,
    path = "/api/v1/me/executives",
    tag = "self_service",
    operation_id = "self_service_get_my_executives",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<MyExecutive>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_my_executives(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    use fcp_core::CallingStore;
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let mut executives = Vec::new();
    for settings in storage
        .list_calling_settings(&user.tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
    {
        let (Some(executive), Some(me)) = (&settings.executive, settings.assistant(&user.id))
        else {
            continue;
        };
        let Some(row) = storage.get_user_by_id(&settings.user_id).await? else {
            continue;
        };
        executives.push(MyExecutive {
            user_id: row.id.to_string(),
            username: row.username,
            display_name: row.display_name,
            opted_in: me.opted_in,
            enabled: executive.enabled,
            filter: executive.filter,
        });
    }
    Ok(Json(crate::page::paginate(
        executives,
        &page,
        crate::page::Order::Ascending,
        |r| r.username.clone(),
    )?))
}

/// What an assistant changes of their own part in an executive's handling.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateMyExecutive {
    pub opted_in: bool,
}

/// PUT /me/executives/:user_id — take an executive's calls, or not.
#[utoipa::path(
    put,
    path = "/api/v1/me/executives/{user_id}",
    tag = "self_service",
    operation_id = "self_service_update_my_executive",
    params(("user_id" = String, Path)),
    request_body = UpdateMyExecutive,
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_my_executive(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(executive_id): Path<String>,
    Json(body): Json<UpdateMyExecutive>,
) -> Result<impl IntoResponse, ApiError> {
    use fcp_core::CallingStore;
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let executive_id = executive_id
        .parse::<fcp_core::UserId>()
        .map_err(|_| ApiError::BadRequest(format!("not a user id: {executive_id}")))?;
    let not_found = || ApiError::NotFound("Not an assistant of that user".to_string());
    let mut settings = storage
        .get_calling_settings(&user.tenant_id, &executive_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(not_found)?;
    let assistant = settings
        .executive
        .as_mut()
        .and_then(|e| e.assistants.iter_mut().find(|a| a.user_id == user.id))
        .ok_or_else(not_found)?;
    assistant.opted_in = body.opted_in;
    settings.updated_at = std::time::SystemTime::now();
    storage
        .put_calling_settings(settings)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    tracing::info!(assistant = %user.username, executive = %executive_id, opted_in = body.opted_in, "An assistant opted in or out");
    let _ = state
        .event_bus
        .publish(fcp_events::PlatformEvent::User(
            fcp_events::UserEvent::CallingChanged {
                user_id: executive_id.to_string(),
                username: String::new(),
                tenant_id: user.tenant_id,
                timestamp: std::time::SystemTime::now(),
            },
        ))
        .await;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// GET /me/hoteling — the host phone the user is logged in on, or `null`
/// (`docs/ENTERPRISE_CALLING.md` §3.8).
#[utoipa::path(
    get,
    path = "/api/v1/me/hoteling",
    tag = "self_service",
    operation_id = "self_service_get_my_hoteling",
    responses(
        (status = 200, description = "The caller's session, or null", body = Option<crate::v1::hoteling::SessionResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_my_hoteling(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    use fcp_core::HotelingStore;
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let session = storage
        .hoteling_session_for_user(&user.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let response = match session {
        Some(session) => Some(crate::v1::hoteling::session_response(storage, session).await),
        None => None,
    };
    Ok(Json(response))
}

/// DELETE /me/hoteling — log out of the host phone.
#[utoipa::path(
    delete,
    path = "/api/v1/me/hoteling",
    tag = "self_service",
    operation_id = "self_service_logout_my_hoteling",
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn logout_my_hoteling(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    use fcp_core::HotelingStore;
    let storage = require_storage!(state);
    let user = load_claims_user(storage, &claims, &state).await?;
    let session = storage
        .hoteling_session_for_user(&user.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Not logged in on a host phone".to_string()))?;
    if !crate::v1::hoteling::end_session(&state, storage, &session, fcp_core::SessionEnd::Logout)
        .await?
    {
        return Err(ApiError::NotFound(
            "Not logged in on a host phone".to_string(),
        ));
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}

// ---- Helper Functions ----

/// Get the authenticated user's mailbox, verifying ownership.
async fn get_user_mailbox(
    username: &str,
    tenant_id: &fcp_core::TenantId,
    storage: &std::sync::Arc<fcp_core::DynStorage>,
) -> Result<(fcp_core::VoicemailMailbox, UserId), ApiError> {
    let user = storage
        .get_user_in_tenant(username, tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("User not found".to_string()))?;

    let mailbox = storage
        .get_mailbox_by_user(&user.id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::NotFound("No voicemail mailbox found for your account".to_string())
        })?;

    Ok((mailbox, user.id))
}

/// Parse a greeting type string.
fn parse_greeting_type(s: &str) -> Result<GreetingType, ApiError> {
    match s.to_lowercase().as_str() {
        "unavailable" => Ok(GreetingType::Unavailable),
        "busy" => Ok(GreetingType::Busy),
        "name" => Ok(GreetingType::Name),
        "temporary" => Ok(GreetingType::Temporary),
        _ => Err(ApiError::BadRequest(format!(
            "Invalid greeting type '{}'. Must be one of: unavailable, busy, name, temporary",
            s
        ))),
    }
}

// ---- Profile Picture (Avatar) Endpoints ----

/// Get the profile pictures directory or return an error.
fn require_profile_pictures_dir(state: &ApiState) -> Result<&PathBuf, ApiError> {
    state.profile_pictures_dir.as_ref().ok_or_else(|| {
        ApiError::Internal("Profile pictures directory is not configured".to_string())
    })
}

const MAX_AVATAR_SIZE: usize = 2 * 1024 * 1024; // 2 MB

/// POST /me/profile/avatar
#[utoipa::path(
    post,
    path = "/api/v1/me/profile/avatar",
    tag = "self_service",
    operation_id = "self_service_upload_avatar",
    request_body(content = crate::v1::uploads::AvatarUpload, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "Stored"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn upload_avatar(
    State(state): State<ApiState>,
    Me(claims): Me,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let pictures_dir = require_profile_pictures_dir(&state)?;

    let mut user = load_claims_user(storage, &claims, &state).await?;

    let mut image_data: Option<Vec<u8>> = None;
    let mut content_type: Option<String> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::BadRequest(format!("Failed to read multipart field: {}", e)))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "avatar" || name == "file" {
            content_type = field.content_type().map(|s| s.to_string());
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::BadRequest(format!("Failed to read file data: {}", e)))?;
            if bytes.len() > MAX_AVATAR_SIZE {
                return Err(ApiError::BadRequest(format!(
                    "File too large ({} bytes). Maximum is {} bytes.",
                    bytes.len(),
                    MAX_AVATAR_SIZE
                )));
            }
            image_data = Some(bytes.to_vec());
        }
    }

    let image_data = image_data
        .ok_or_else(|| ApiError::BadRequest("Missing 'avatar' file field".to_string()))?;
    if image_data.is_empty() {
        return Err(ApiError::BadRequest("Image file is empty".to_string()));
    }

    // Determine extension from content type
    let ext = match content_type.as_deref() {
        Some("image/jpeg") | Some("image/jpg") => "jpg",
        Some("image/png") => "png",
        Some("image/webp") => "webp",
        _ => {
            return Err(ApiError::BadRequest(
                "Unsupported image type. Must be JPEG, PNG, or WebP.".to_string(),
            ));
        }
    };

    // Create directory if needed
    tokio::fs::create_dir_all(pictures_dir)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to create pictures directory: {}", e)))?;

    // Remove old avatar if it exists (different extension)
    if let Some(ref old_filename) = user.profile_picture {
        let old_path = pictures_dir.join(old_filename);
        let _ = tokio::fs::remove_file(&old_path).await;
    }

    // Write new file
    let filename = format!("{}.{}", user.id, ext);
    let file_path = pictures_dir.join(&filename);
    tokio::fs::write(&file_path, &image_data)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to write avatar file: {}", e)))?;

    // Update user record
    user.profile_picture = Some(filename);
    user.updated_at = SystemTime::now();

    storage
        .put_user(user)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!(username = %claims.sub, "User uploaded profile picture");

    Ok(StatusCode::CREATED)
}

/// GET /me/profile/avatar
#[utoipa::path(
    get,
    path = "/api/v1/me/profile/avatar",
    tag = "self_service",
    operation_id = "self_service_get_avatar",
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = Vec<u8>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_avatar(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let pictures_dir = require_profile_pictures_dir(&state)?;

    let user = load_claims_user(storage, &claims, &state).await?;

    let filename = user
        .profile_picture
        .ok_or_else(|| ApiError::NotFound("No profile picture set".to_string()))?;

    let file_path = pictures_dir.join(&filename);
    let data = tokio::fs::read(&file_path)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to read avatar file: {}", e)))?;

    let content_type = if filename.ends_with(".png") {
        "image/png"
    } else if filename.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    };

    Ok((
        StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        data,
    ))
}

/// DELETE /me/profile/avatar
#[utoipa::path(
    delete,
    path = "/api/v1/me/profile/avatar",
    tag = "self_service",
    operation_id = "self_service_delete_avatar",
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_avatar(
    State(state): State<ApiState>,
    Me(claims): Me,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let pictures_dir = require_profile_pictures_dir(&state)?;

    let mut user = load_claims_user(storage, &claims, &state).await?;

    if let Some(ref filename) = user.profile_picture {
        let file_path = pictures_dir.join(filename);
        let _ = tokio::fs::remove_file(&file_path).await;
    }

    user.profile_picture = None;
    user.updated_at = SystemTime::now();

    storage
        .put_user(user)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!(username = %claims.sub, "User deleted profile picture");

    Ok(StatusCode::NO_CONTENT)
}

// ---- Conference Self-Service Endpoints ----

/// GET /me/conferences -- List conferences owned by the current user
#[utoipa::path(
    get,
    path = "/api/v1/me/conferences",
    tag = "self_service",
    operation_id = "self_service_list_my_conferences",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<super::conferences::MeetingResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_my_conferences(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(&claims, &state);

    let meetings = storage
        .list_meetings_by_owner(&tenant_id, &claims.sub)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let responses: Vec<super::conferences::MeetingResponse> = meetings
        .into_iter()
        .map(super::conferences::MeetingResponse::from)
        .collect();

    Ok(Json(crate::page::paginate(
        responses,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{:>20}/{}", r.room_number, r.id),
    )?))
}

/// GET /me/conferences/:id -- Get a specific conference owned by the current user
#[utoipa::path(
    get,
    path = "/api/v1/me/conferences/{id}",
    tag = "self_service",
    operation_id = "self_service_get_my_conference",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = crate::v1::conferences::MeetingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_my_conference(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(&claims, &state);

    let meeting_id = fcp_core::MeetingId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid meeting ID: {}", e)))?;

    let meeting = storage
        .get_meeting(&meeting_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Conference not found".to_string()))?;

    // Verify ownership
    if meeting.tenant_id != tenant_id || meeting.owner_id.as_deref() != Some(&claims.sub) {
        return Err(ApiError::NotFound("Conference not found".to_string()));
    }

    Ok(Json(super::conferences::MeetingResponse::from(meeting)))
}

/// One of the current user's own meetings, by id: anyone else's is not
/// found.
async fn my_meeting(
    state: &ApiState,
    claims: &crate::v1::auth_session::Claims,
    id: &str,
) -> Result<fcp_core::Meeting, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(claims, state);
    let meeting_id = fcp_core::MeetingId::from_str(id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid meeting ID: {}", e)))?;
    storage
        .get_meeting(&meeting_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .filter(|m| m.tenant_id == tenant_id && m.owner_id.as_deref() == Some(&claims.sub))
        .ok_or_else(|| ApiError::NotFound("Conference not found".to_string()))
}

/// GET /me/conferences/:id/sittings -- each run of one of the user's own
/// meetings, newest first, for its host (`docs/WEBINARS.md` W8).
#[utoipa::path(
    get,
    path = "/api/v1/me/conferences/{id}/sittings",
    tag = "self_service",
    operation_id = "self_service_my_conference_sittings",
    params(("id" = String, Path), crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<crate::v1::webinars::SittingResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn my_conference_sittings(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<Json<crate::page::Page<crate::v1::webinars::SittingResponse>>, ApiError> {
    let meeting = my_meeting(&state, &claims, &id).await?;
    crate::v1::webinars::sittings_page(&state, &meeting, &page)
        .await
        .map(Json)
}

/// GET /me/conferences/:id/attendance -- who came to a sitting of one of
/// the user's own meetings, how long, and who watched its stream, for its
/// host: the report an administrator reads at
/// `/conferences/meetings/{id}/attendance`.
#[utoipa::path(
    get,
    path = "/api/v1/me/conferences/{id}/attendance",
    tag = "self_service",
    operation_id = "self_service_my_conference_attendance",
    params(("id" = String, Path), crate::v1::webinars::AttendanceQuery),
    responses(
        (status = 200, description = "OK", body = crate::v1::webinars::AttendanceResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn my_conference_attendance(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<crate::v1::webinars::AttendanceQuery>,
) -> Result<Json<crate::v1::webinars::AttendanceResponse>, ApiError> {
    let meeting = my_meeting(&state, &claims, &id).await?;
    crate::v1::webinars::attendance_report(&state, &meeting, q.sitting.as_deref())
        .await
        .map(Json)
}

/// POST /me/conferences/:id/dial-out -- Invite someone into a conference
/// owned by the current user, through the conference server.
#[utoipa::path(
    post,
    path = "/api/v1/me/conferences/{id}/dial-out",
    tag = "self_service",
    operation_id = "self_service_dial_out_my_conference",
    params(("id" = String, Path)),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "The conference server's answer, passed through", body = serde_json::Value),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn dial_out_my_conference(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
    req: axum::extract::Request,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(&claims, &state);

    let meeting_id = fcp_core::MeetingId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid meeting ID: {}", e)))?;

    let meeting = storage
        .get_meeting(&meeting_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Conference not found".to_string()))?;

    // Verify ownership
    if meeting.tenant_id != tenant_id || meeting.owner_id.as_deref() != Some(&claims.sub) {
        return Err(ApiError::NotFound("Conference not found".to_string()));
    }

    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .map_err(|e| ApiError::BadRequest(format!("Invalid body: {}", e)))?;
    let body: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::BadRequest(format!("Invalid JSON body: {}", e)))?;

    super::conferences_live::dial_out_meeting(&state, &meeting, body).await
}

/// POST /me/conferences/:id/join-tokens -- Mint a browser join token for a
/// conference owned by the current user.
#[utoipa::path(
    post,
    path = "/api/v1/me/conferences/{id}/join-tokens",
    tag = "self_service",
    operation_id = "self_service_mint_my_join_token",
    params(("id" = String, Path)),
    responses(
        (status = 201, description = "Minted", body = crate::v1::join_tokens::JoinTokenResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn mint_my_join_token(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
    req: axum::extract::Request,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(&claims, &state);

    let meeting_id = fcp_core::MeetingId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid meeting ID: {}", e)))?;

    let meeting = storage
        .get_meeting(&meeting_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Conference not found".to_string()))?;

    if meeting.tenant_id != tenant_id {
        return Err(ApiError::NotFound("Conference not found".to_string()));
    }
    let owner = meeting.owner_id.as_deref() == Some(&claims.sub);
    // A webinar's panelist mints a panelist token for themselves, under
    // their own name (docs/WEBINARS.md §2.1).
    let panelist = if owner || !meeting.is_webinar() {
        None
    } else {
        let me = storage
            .get_user_in_tenant(&claims.sub, &tenant_id)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .filter(|u| u.may_use_services());
        me.filter(|u| meeting.panelists.contains(&u.id.to_string()))
    };
    if !owner && panelist.is_none() {
        return Err(ApiError::NotFound("Conference not found".to_string()));
    }

    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .map_err(|e| ApiError::BadRequest(format!("Invalid body: {}", e)))?;
    let mut body: super::join_tokens::MintJoinTokenRequest = if bytes.is_empty() {
        Default::default()
    } else {
        serde_json::from_slice(&bytes)
            .map_err(|e| ApiError::BadRequest(format!("Invalid JSON body: {}", e)))?
    };
    if let Some(me) = &panelist {
        if !matches!(
            body.role,
            fcp_core::JoinRole::Guest | fcp_core::JoinRole::Panelist
        ) {
            return Err(ApiError::Forbidden(
                "a panelist may mint only a panelist token".to_string(),
            ));
        }
        body.role = fcp_core::JoinRole::Panelist;
        if body.display_name.is_none() {
            body.display_name = Some(
                me.display_name
                    .clone()
                    .unwrap_or_else(|| me.username.clone()),
            );
        }
    }

    let minted = super::join_tokens::mint_for_meeting(&state, &meeting, body)?;
    Ok((axum::http::StatusCode::CREATED, Json(minted)))
}

/// PATCH /me/conferences/:id -- Update a conference owned by the current user
#[utoipa::path(
    patch,
    path = "/api/v1/me/conferences/{id}",
    tag = "self_service",
    operation_id = "self_service_update_my_conference",
    params(("id" = String, Path)),
    request_body = UpdateMyConferenceRequest,
    responses(
        (status = 200, description = "OK", body = crate::v1::conferences::MeetingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_my_conference(
    State(state): State<ApiState>,
    Me(claims): Me,
    Path(id): Path<String>,
    Json(req): Json<UpdateMyConferenceRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let tenant_id = resolve_tenant_from_claims(&claims, &state);

    let meeting_id = fcp_core::MeetingId::from_str(&id)
        .map_err(|e| ApiError::BadRequest(format!("Invalid meeting ID: {}", e)))?;

    let mut meeting = storage
        .get_meeting(&meeting_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Conference not found".to_string()))?;

    // Verify ownership
    if meeting.tenant_id != tenant_id || meeting.owner_id.as_deref() != Some(&claims.sub) {
        return Err(ApiError::NotFound("Conference not found".to_string()));
    }

    // Apply allowed updates
    if let Some(name) = req.name {
        meeting.name = name;
    }
    if let Some(v) = req.guest_pin {
        meeting.guest_pin = v;
    }
    if let Some(v) = req.host_pin {
        meeting.host_pin = v;
    }
    if let Some(v) = req.require_guest_pin {
        meeting.require_guest_pin = v;
    }
    if let Some(v) = req.max_participants {
        meeting.max_participants = v;
    }
    if let Some(v) = req.wait_for_moderator {
        meeting.wait_for_moderator = v;
    }
    if let Some(v) = req.auto_record {
        meeting.auto_record = v;
    }
    if let Some(v) = req.default_locked {
        meeting.default_locked = v;
    }
    if let Some(v) = req.welcome_tts {
        meeting.welcome_tts = v;
    }
    if let Some(v) = req.kind {
        meeting.kind = v;
    }
    if let Some(v) = req.panelist_pin {
        meeting.panelist_pin = v;
    }
    if let Some(v) = req.panelists {
        meeting.panelists = super::conferences::panelists_of(&state, &tenant_id, &v).await?;
    }
    meeting.validate_roles().map_err(ApiError::BadRequest)?;
    meeting.updated_at = SystemTime::now();

    storage
        .put_meeting(meeting.clone())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(super::conferences::MeetingResponse::from(meeting)))
}

/// What an owner may change on their meeting; anything else is refused
/// (an administrator's, on `/conferences/meetings/{id}`). `null` clears a
/// PIN or the welcome.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMyConferenceRequest {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "super::conferences::double_option")]
    pub guest_pin: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::conferences::double_option")]
    pub host_pin: Option<Option<String>>,
    pub require_guest_pin: Option<bool>,
    pub max_participants: Option<usize>,
    pub wait_for_moderator: Option<bool>,
    pub auto_record: Option<bool>,
    pub default_locked: Option<bool>,
    #[serde(default, deserialize_with = "super::conferences::double_option")]
    pub welcome_tts: Option<Option<String>>,
    /// `meeting` or `webinar`.
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "super::conferences::double_option")]
    pub panelist_pin: Option<Option<String>>,
    /// A webinar's panelists, users of the tenant by username or id.
    pub panelists: Option<Vec<String>>,
}

/// Resolve the tenant ID from JWT claims, falling back to the default tenant.
pub(crate) fn resolve_tenant_from_claims(
    claims: &crate::v1::auth_session::Claims,
    state: &ApiState,
) -> fcp_core::TenantId {
    if !claims.tenant_id.is_empty() {
        if let Ok(tid) = claims.tenant_id.parse::<fcp_core::TenantId>() {
            return tid;
        }
    }
    state.default_tenant_id
}

/// Get the greetings directory or return an error.
fn require_greetings_dir(state: &ApiState) -> Result<&PathBuf, ApiError> {
    state.voicemail_greetings_dir.as_ref().ok_or_else(|| {
        ApiError::Internal("Voicemail greetings directory is not configured".to_string())
    })
}

/// Convert SystemTime to epoch seconds (f64).
fn system_time_to_epoch_secs(time: SystemTime) -> f64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Convert a VoicemailMessage into a MessageResponse.
fn message_to_response(msg: fcp_core::VoicemailMessage) -> MessageResponse {
    MessageResponse {
        id: msg.id,
        mailbox_id: msg.mailbox_id,
        caller: msg.caller,
        caller_name: msg.caller_name,
        status: msg.status.to_string(),
        priority: match msg.priority {
            fcp_core::MessagePriority::Normal => "normal".to_string(),
            fcp_core::MessagePriority::Urgent => "urgent".to_string(),
        },
        duration: msg.duration,
        recording_path: msg.recording_path.to_string_lossy().to_string(),
        transcription: msg.transcription,
        created_at: system_time_to_epoch_secs(msg.created_at),
        accessed_at: msg.accessed_at.map(system_time_to_epoch_secs),
    }
}
