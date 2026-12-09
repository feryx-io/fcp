//! The platform's speech providers (`docs/CONFIGURATION_IN_DATABASE.md`
//! C9e): what the TTS server's `[[tts.providers]]` and `[stt.providers]`
//! held, kept as rows of `speech_accounts` without a tenant, in the shape
//! the file gave them. A provider's `api_key`, `secret_access_key` and
//! `auth_token` are written and never read back. A platform
//! administrator's; the TTS server makes its providers at startup, so a
//! change here is taken at its next start.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::content_import::check_speech_entry;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::speech::{PlatformSpeechProvider, SpeechPurpose, PLATFORM_SECRET_FIELDS};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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

fn store(
    state: &ApiState,
) -> Result<std::sync::Arc<dyn fcp_core::speech::SpeechAccountStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.speech_account_store().cloned())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable("speech providers are kept in the database".into())
        })
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(format!("speech providers: {e}"))
}

/// How the API names a provider: `speech-<uuid>`.
const ID_PREFIX: &str = "speech-";

/// A platform speech provider as the API shows it: its entry without
/// secrets, and which secrets are set.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PlatformSpeechProviderResponse {
    /// `speech-<uuid>`.
    pub id: String,
    /// `tts` (it speaks) or `stt` (it hears).
    pub purpose: SpeechPurpose,
    pub name: String,
    /// Its `type`: `piper`, `local`, `openai`, `google_cloud`, `elevenlabs`,
    /// `azure`, `aws_polly` to speak; `deepgram`, `openai`, `local`,
    /// `remote` to hear.
    #[serde(rename = "type")]
    pub kind: String,
    /// The file's table for it, `type` included, without its secrets.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub entry: Map<String, Value>,
    /// The secret fields set (`api_key`, `secret_access_key`,
    /// `auth_token`); never their values.
    pub secrets_set: Vec<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl From<&PlatformSpeechProvider> for PlatformSpeechProviderResponse {
    fn from(p: &PlatformSpeechProvider) -> Self {
        Self {
            id: format!("{ID_PREFIX}{}", p.id),
            purpose: p.purpose,
            name: p.name.clone(),
            kind: p.kind().to_string(),
            entry: p.public_entry(),
            secrets_set: p.secrets_set(),
            created_at: secs(p.created_at),
            updated_at: secs(p.updated_at),
        }
    }
}

/// A platform speech provider, whole. `entry` is the file's table for it
/// with its `type` (no `name`): `{"type": "openai", "api_key": "…", "model":
/// "tts-1"}`. On a `PUT`, a secret field left out keeps the one there, and
/// an empty string clears it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlatformSpeechProviderRequest {
    pub purpose: SpeechPurpose,
    pub name: String,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub entry: Map<String, Value>,
}

/// The entry checked as the TTS server reads it, `kept`'s secrets carried
/// where the request leaves them out.
fn checked(
    req: PlatformSpeechProviderRequest,
    kept: Option<&PlatformSpeechProvider>,
) -> Result<(SpeechPurpose, String, Map<String, Value>), ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() || name.starts_with(fcp_core::speech::ACCOUNT_PREFIX) {
        return Err(ApiError::BadRequest(
            "name is required, and may not start with `account:`".into(),
        ));
    }
    let mut entry = req.entry;
    entry.remove("name");
    for field in PLATFORM_SECRET_FIELDS {
        match entry.get(*field) {
            Some(Value::String(s)) if s.is_empty() => {
                entry.remove(*field);
            }
            Some(_) => {}
            None => {
                if let Some(v) = kept.and_then(|k| k.entry.get(*field)) {
                    entry.insert(field.to_string(), v.clone());
                }
            }
        }
    }
    let entry =
        check_speech_entry(req.purpose, Some(&name), &Value::Object(entry)).map_err(|e| {
            ApiError::BadRequest(format!("{} provider {name:?}: {e}", req.purpose.as_str()))
        })?;
    Ok((req.purpose, name, entry))
}

async fn by_id(
    store: &dyn fcp_core::speech::SpeechAccountStore,
    id: &str,
) -> Result<PlatformSpeechProvider, ApiError> {
    let not_found = || ApiError::NotFound(format!("Speech provider {id} not found"));
    let uuid: uuid::Uuid = id
        .strip_prefix(ID_PREFIX)
        .unwrap_or(id)
        .parse()
        .map_err(|_| not_found())?;
    store
        .get_platform_speech_provider(&uuid)
        .await
        .map_err(internal)?
        .ok_or_else(not_found)
}

/// Keep `p`, refusing a name another of its purpose has (409).
async fn save(
    store: &dyn fcp_core::speech::SpeechAccountStore,
    p: &PlatformSpeechProvider,
) -> Result<(), ApiError> {
    let taken = store
        .list_platform_speech_providers()
        .await
        .map_err(internal)?
        .into_iter()
        .any(|h| h.id != p.id && h.purpose == p.purpose && h.name == p.name);
    if taken {
        return Err(ApiError::Conflict(format!(
            "A {} provider named {:?} exists",
            p.purpose.as_str(),
            p.name
        )));
    }
    store
        .put_platform_speech_provider(p)
        .await
        .map_err(internal)
}

/// GET /api/v1/system/speech/providers — by purpose, then name.
#[utoipa::path(
    get,
    path = "/api/v1/system/speech/providers",
    tag = "speech",
    operation_id = "platform_speech_providers_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<PlatformSpeechProviderResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_platform_speech_providers(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let rows: Vec<PlatformSpeechProviderResponse> = store(&state)?
        .list_platform_speech_providers()
        .await
        .map_err(internal)?
        .iter()
        .map(PlatformSpeechProviderResponse::from)
        .collect();
    Ok(Json(crate::page::paginate(
        rows,
        &page,
        crate::page::Order::Ascending,
        |p| format!("{}/{}/{}", p.purpose.as_str(), p.name, p.id),
    )?))
}

/// GET /api/v1/system/speech/providers/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/speech/providers/{id}",
    tag = "speech",
    operation_id = "platform_speech_providers_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = PlatformSpeechProviderResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_platform_speech_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    let p = by_id(store.as_ref(), &id).await?;
    Ok(Json(PlatformSpeechProviderResponse::from(&p)))
}

/// POST /api/v1/system/speech/providers — 409 when its purpose has the
/// name.
#[utoipa::path(
    post,
    path = "/api/v1/system/speech/providers",
    tag = "speech",
    operation_id = "platform_speech_providers_create",
    request_body = PlatformSpeechProviderRequest,
    responses(
        (status = 201, description = "OK", body = PlatformSpeechProviderResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_platform_speech_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<PlatformSpeechProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    let (purpose, name, entry) = checked(req, None)?;
    let p = PlatformSpeechProvider::new(purpose, name, entry);
    save(store.as_ref(), &p).await?;
    Ok((
        StatusCode::CREATED,
        Json(PlatformSpeechProviderResponse::from(&p)),
    ))
}

/// PUT /api/v1/system/speech/providers/{id} — replaces it; its purpose
/// stays.
#[utoipa::path(
    put,
    path = "/api/v1/system/speech/providers/{id}",
    tag = "speech",
    operation_id = "platform_speech_providers_update",
    params(("id" = String, Path)),
    request_body = PlatformSpeechProviderRequest,
    responses(
        (status = 200, description = "OK", body = PlatformSpeechProviderResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_platform_speech_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<PlatformSpeechProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    let mut p = by_id(store.as_ref(), &id).await?;
    if req.purpose != p.purpose {
        return Err(ApiError::BadRequest(
            "a provider keeps its purpose: make another".into(),
        ));
    }
    let (_, name, entry) = checked(req, Some(&p))?;
    p.name = name;
    p.entry = entry;
    p.updated_at = SystemTime::now();
    save(store.as_ref(), &p).await?;
    Ok(Json(PlatformSpeechProviderResponse::from(&p)))
}

/// DELETE /api/v1/system/speech/providers/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/speech/providers/{id}",
    tag = "speech",
    operation_id = "platform_speech_providers_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_platform_speech_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let store = store(&state)?;
    let p = by_id(store.as_ref(), &id).await?;
    store
        .delete_platform_speech_provider(&p.id)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_read_as_the_server_reads_it_and_keeps_its_secrets() {
        let req = |entry: Value| PlatformSpeechProviderRequest {
            purpose: SpeechPurpose::Tts,
            name: "cloud".into(),
            entry: entry.as_object().unwrap().clone(),
        };
        let (_, name, entry) = checked(
            req(serde_json::json!({"type": "openai", "api_key": "k"})),
            None,
        )
        .unwrap();
        let kept = PlatformSpeechProvider::new(SpeechPurpose::Tts, name, entry);
        let (_, _, entry) = checked(
            req(serde_json::json!({"type": "openai", "model": "tts-1-hd"})),
            Some(&kept),
        )
        .unwrap();
        assert_eq!(entry["api_key"], "k");
        let (_, _, entry) = checked(
            req(serde_json::json!({"type": "openai", "api_key": ""})),
            Some(&kept),
        )
        .unwrap();
        assert!(!entry.contains_key("api_key"));
        assert!(checked(req(serde_json::json!({"type": "nope"})), None).is_err());
        assert!(checked(req(serde_json::json!({"type": "openai", "bogus": 1})), None).is_err());
        let stt = PlatformSpeechProviderRequest {
            purpose: SpeechPurpose::Stt,
            name: "dg".into(),
            entry: serde_json::json!({"type": "deepgram"})
                .as_object()
                .unwrap()
                .clone(),
        };
        assert!(checked(stt, None).is_err(), "deepgram needs its api_key");
    }
}
