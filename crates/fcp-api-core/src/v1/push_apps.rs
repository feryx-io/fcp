//! The platform's push apps (`docs/CONFIGURATION_IN_DATABASE.md` C9e): what
//! `[push] apns`, `fcm` and `relay` held on the call managers and
//! registrars. An Apple team's key, a Firebase project's service account, or
//! a site's relay to its link; the key, service account or token is written
//! and never read back. A platform administrator's: every call manager and
//! registrar reads them, a call manager when the change is announced and on
//! its trunk refresh tick, a registrar within fifteen seconds.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::push::{PushApp, PushAppEntry};
use fcp_core::storage::TrunkStore;
use fcp_core::TenantId;
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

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
    state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("push apps are kept in the database".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(format!("push apps: {e}"))
}

/// What the nodes listen for (`fcp_sbc_core::PUSH_APP_ENTITY`).
const ENTITY: &str = "push_app";

async fn announce(state: &ApiState, id: &str) {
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

/// `apns`, `fcm` or `relay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PushProvider {
    Apns,
    Fcm,
    Relay,
}

/// A push app as the API shows it: never its secret, only whether it has
/// one.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PushAppResponse {
    pub id: String,
    pub provider: PushProvider,
    /// APNs: the Apple team.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    /// APNs: the key's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// APNs: the topics the key pushes to (the bundle id with `.voip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topics: Option<Vec<String>>,
    /// APNs: Apple's development service.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<bool>,
    /// FCM: the Firebase project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Relay: the site link's `/push`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Another service to send to (a stand-in, for tests).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Whether its key, service account or token is set.
    pub has_secret: bool,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<&PushApp> for PushAppResponse {
    fn from(app: &PushApp) -> Self {
        let mut r = Self {
            id: app.id.clone(),
            provider: PushProvider::Relay,
            team_id: None,
            key_id: None,
            topics: None,
            sandbox: None,
            project_id: None,
            url: None,
            endpoint: None,
            has_secret: app.secret.as_deref().is_some_and(|s| !s.is_empty()),
            created_at: secs(app.created_at),
            updated_at: secs(app.updated_at),
        };
        match &app.entry {
            PushAppEntry::Apns {
                team_id,
                key_id,
                topics,
                sandbox,
                endpoint,
            } => {
                r.provider = PushProvider::Apns;
                r.team_id = Some(team_id.clone());
                r.key_id = Some(key_id.clone());
                r.topics = Some(topics.clone());
                r.sandbox = Some(*sandbox);
                r.endpoint = endpoint.clone();
            }
            PushAppEntry::Fcm {
                project_id,
                endpoint,
            } => {
                r.provider = PushProvider::Fcm;
                r.project_id = Some(project_id.clone());
                r.endpoint = endpoint.clone();
            }
            PushAppEntry::Relay { url } => r.url = Some(url.clone()),
        }
        r
    }
}

/// A push app, whole: a `PUT` replaces it, keeping its secret when
/// `secret` is left out.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PushAppRequest {
    pub provider: PushProvider,
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub topics: Option<Vec<String>>,
    #[serde(default)]
    pub sandbox: Option<bool>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    /// APNs: the `.p8` key; FCM: the service account's JSON; relay: the
    /// link's push token. Written, never returned; on a `PUT`, left out
    /// keeps the one there, and an empty string clears it.
    #[serde(default)]
    pub secret: Option<String>,
}

fn trimmed(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl PushAppRequest {
    /// The entry, and the secret as the request leaves it: `None` when it
    /// says nothing of one.
    fn into_entry(self) -> Result<(PushAppEntry, Option<Option<String>>), ApiError> {
        let need = |v: Option<String>, what: &str| {
            trimmed(v).ok_or_else(|| ApiError::BadRequest(format!("{what} is required")))
        };
        let entry = match self.provider {
            PushProvider::Apns => PushAppEntry::Apns {
                team_id: need(self.team_id, "team_id")?,
                key_id: trimmed(self.key_id).unwrap_or_default(),
                topics: self
                    .topics
                    .unwrap_or_default()
                    .into_iter()
                    .map(|t| t.trim().to_string())
                    .collect(),
                sandbox: self.sandbox.unwrap_or(false),
                endpoint: trimmed(self.endpoint),
            },
            PushProvider::Fcm => PushAppEntry::Fcm {
                project_id: need(self.project_id, "project_id")?,
                endpoint: trimmed(self.endpoint),
            },
            PushProvider::Relay => PushAppEntry::Relay {
                url: need(self.url, "url")?,
            },
        };
        let secret = self
            .secret
            .map(|s| Some(s).filter(|s| !s.trim().is_empty()));
        Ok((entry, secret))
    }
}

async fn app_by_id(storage: &fcp_core::DynStorage, id: &str) -> Result<PushApp, ApiError> {
    storage
        .get_push_app(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Push app {id} not found")))
}

/// Check `app` beside the others and keep it: one per team, project or
/// relay (409), each entry checked, and the whole as a node would run it —
/// a relay's apps listed without keys, else every app keyed.
async fn save(storage: &fcp_core::DynStorage, app: &PushApp) -> Result<(), ApiError> {
    app.entry
        .validate(app.secret.is_some())
        .map_err(ApiError::BadRequest)?;
    let mut all: Vec<PushApp> = storage
        .list_push_apps()
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|a| a.id != app.id)
        .collect();
    if all.iter().any(|a| {
        a.entry.provider() == app.entry.provider() && a.entry.app_id() == app.entry.app_id()
    }) {
        return Err(ApiError::Conflict(match &app.entry {
            PushAppEntry::Relay { .. } => "There is a relay already".to_string(),
            e => format!("A {} app for {:?} exists", e.provider(), e.app_id()),
        }));
    }
    all.push(app.clone());
    if let Some(push) = fcp_core::push::with_stored(None, &all) {
        push.validate().map_err(|e| {
            ApiError::BadRequest(format!(
                "{e} (a site's apps are listed without keys beside its relay; the cloud's each \
                 have their key)"
            ))
        })?;
    }
    storage.put_push_app(app).await.map_err(internal)
}

/// GET /api/v1/system/push-apps — by provider, then team or project.
#[utoipa::path(
    get,
    path = "/api/v1/system/push-apps",
    tag = "system",
    operation_id = "push_apps_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PushAppResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_push_apps(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let apps: Vec<PushAppResponse> = storage(&state)?
        .list_push_apps()
        .await
        .map_err(internal)?
        .iter()
        .map(PushAppResponse::from)
        .collect();
    Ok(Json(crate::page::paginate(
        apps,
        &page,
        crate::page::Order::Ascending,
        |a| {
            format!(
                "{:?}/{}/{}",
                a.provider,
                a.team_id
                    .as_deref()
                    .or(a.project_id.as_deref())
                    .unwrap_or(""),
                a.id
            )
        },
    )?))
}

/// GET /api/v1/system/push-apps/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/push-apps/{id}",
    tag = "system",
    operation_id = "push_apps_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PushAppResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_push_app(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let app = app_by_id(storage(&state)?, &id).await?;
    Ok(Json(PushAppResponse::from(&app)))
}

/// POST /api/v1/system/push-apps — 409 when the team, project or relay has
/// one.
#[utoipa::path(
    post,
    path = "/api/v1/system/push-apps",
    tag = "system",
    operation_id = "push_apps_create",
    request_body = PushAppRequest,
    responses(
        (status = 201, description = "OK", body = PushAppResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_push_app(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<PushAppRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let (entry, secret) = req.into_entry()?;
    let app = PushApp::new(entry, secret.flatten());
    save(storage, &app).await?;
    announce(&state, &app.id).await;
    Ok((StatusCode::CREATED, Json(PushAppResponse::from(&app))))
}

/// PUT /api/v1/system/push-apps/{id} — replaces it, its secret kept unless
/// the request sets one.
#[utoipa::path(
    put,
    path = "/api/v1/system/push-apps/{id}",
    tag = "system",
    operation_id = "push_apps_update",
    params(("id" = String, Path)),
    request_body = PushAppRequest,
    responses(
        (status = 200, description = "OK", body = PushAppResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_push_app(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<PushAppRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut app = app_by_id(storage, &id).await?;
    let (entry, secret) = req.into_entry()?;
    if entry.provider() != app.entry.provider() {
        return Err(ApiError::BadRequest(
            "an app keeps its provider: make another".into(),
        ));
    }
    app.entry = entry;
    if let Some(secret) = secret {
        app.secret = secret;
    }
    app.updated_at = SystemTime::now();
    save(storage, &app).await?;
    announce(&state, &app.id).await;
    Ok(Json(PushAppResponse::from(&app)))
}

/// DELETE /api/v1/system/push-apps/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/push-apps/{id}",
    tag = "system",
    operation_id = "push_apps_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_push_app(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    if !storage.delete_push_app(&id).await.map_err(internal)? {
        return Err(ApiError::NotFound(format!("Push app {id} not found")));
    }
    announce(&state, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_leaves_a_secret_alone_unless_it_names_one() {
        let req: PushAppRequest = serde_json::from_value(serde_json::json!({
            "provider": "fcm", "project_id": " anvil "
        }))
        .unwrap();
        let (entry, secret) = req.into_entry().unwrap();
        assert_eq!(entry.app_id(), "anvil");
        assert_eq!(secret, None);
        let req: PushAppRequest = serde_json::from_value(serde_json::json!({
            "provider": "relay", "url": "http://link/push", "secret": ""
        }))
        .unwrap();
        assert_eq!(req.into_entry().unwrap().1, Some(None));
        let req: PushAppRequest =
            serde_json::from_value(serde_json::json!({"provider": "apns"})).unwrap();
        assert!(req.into_entry().is_err());
    }
}
