//! Email deliveries (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6, §3): every
//! email sent, its status, attempts and last error — all of them for a
//! platform administrator, a tenant's own for the tenant.

use crate::auth::{AuthIdentity, TenantContext};
use crate::error::ApiError;
use crate::page::{Page, PageQuery};
use crate::state::ApiState;
use crate::v1::sign_in_security::{csv_line, export_format, export_response, EXPORT_PAGE};
use axum::extract::{Query, State};
use axum::{Extension, Json};
use fcp_core::email_delivery::{
    DeliveryFilter, DeliveryKind, DeliveryScope, DeliveryStatus, EmailDelivery, EmailDeliveryStore,
};
use fcp_core::TenantId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

fn store(state: &ApiState) -> Result<&Arc<dyn EmailDeliveryStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.email_delivery_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Email deliveries are not kept here".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

/// An email as the API shows it.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeliveryView {
    /// `email-<n>`.
    pub id: String,
    /// `null` for the platform's own mail.
    pub tenant_id: Option<String>,
    pub kind: DeliveryKind,
    /// What it is about: the voicemail message's id.
    pub reference: Option<String>,
    pub to: String,
    pub subject: String,
    pub status: DeliveryStatus,
    pub attempts: u32,
    /// What the last attempt was told.
    pub error: Option<String>,
    /// Waiting for the message's transcription.
    pub awaiting_transcription: bool,
    pub created_at: String,
    /// When it is tried next, while it is pending or retrying.
    pub next_attempt_at: Option<String>,
    pub sent_at: Option<String>,
}

fn view(d: EmailDelivery) -> DeliveryView {
    let open = matches!(d.status, DeliveryStatus::Pending | DeliveryStatus::Retrying);
    DeliveryView {
        id: format!("email-{}", d.id),
        tenant_id: d.tenant_id.map(|t| t.to_string()),
        kind: d.kind,
        reference: d.reference,
        to: d.to_address,
        subject: d.subject,
        status: d.status,
        attempts: d.attempts,
        error: d.error,
        awaiting_transcription: d.awaiting_transcription,
        created_at: crate::time::format_system_time(d.created_at),
        next_attempt_at: d
            .next_attempt_at
            .filter(|_| open)
            .map(crate::time::format_system_time),
        sent_at: d.sent_at.map(crate::time::format_system_time),
    }
}

/// The filters of a list of deliveries.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeliveryQuery {
    /// `pending`, `retrying`, `sent` or `failed`.
    pub status: Option<String>,
    /// `voicemail` or `test`.
    pub kind: Option<String>,
    /// A platform administrator's: one tenant's id, or `platform` for the
    /// platform's own; every tenant's when absent.
    pub tenant: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    /// For the export: `csv` (the default) or `jsonl`.
    pub format: Option<String>,
}

fn filter(q: &DeliveryQuery, scope: DeliveryScope) -> Result<DeliveryFilter, ApiError> {
    let status = match q.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(DeliveryStatus::parse(s).ok_or_else(|| {
            ApiError::BadRequest("status is pending, retrying, sent or failed".into())
        })?),
    };
    let kind = match q.kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(k) => Some(
            DeliveryKind::parse(k)
                .ok_or_else(|| ApiError::BadRequest("kind is voicemail or test".into()))?,
        ),
    };
    Ok(DeliveryFilter {
        scope,
        status,
        kind,
    })
}

fn platform_scope(q: &DeliveryQuery) -> Result<DeliveryScope, ApiError> {
    match q.tenant.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(DeliveryScope::All),
        Some("platform") => Ok(DeliveryScope::Platform),
        Some(t) => t
            .parse::<TenantId>()
            .map(DeliveryScope::Tenant)
            .map_err(|_| ApiError::BadRequest(format!("{t} is not a tenant id"))),
    }
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

async fn page(
    state: &ApiState,
    q: &DeliveryQuery,
    filter: DeliveryFilter,
) -> Result<Page<DeliveryView>, ApiError> {
    let limit = PageQuery {
        limit: q.limit,
        cursor: None,
    }
    .limit()?;
    let before = match q.cursor.as_deref() {
        None => None,
        Some(c) => Some(
            c.strip_prefix("email-")
                .and_then(|n| n.parse::<i64>().ok())
                .ok_or_else(|| ApiError::BadRequest("cursor is not one this list gave".into()))?,
        ),
    };
    let store = store(state)?;
    let mut rows = store
        .list_email_deliveries(&filter, before, limit as i64 + 1)
        .await
        .map_err(internal)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let data: Vec<DeliveryView> = rows.into_iter().map(view).collect();
    let next_cursor = more.then(|| data.last().map(|v| v.id.clone())).flatten();
    let total = store
        .count_email_deliveries(&filter)
        .await
        .map_err(internal)?;
    Ok(Page {
        data,
        next_cursor,
        total: Some(total),
    })
}

async fn export(
    state: &ApiState,
    q: &DeliveryQuery,
    filter: DeliveryFilter,
) -> Result<axum::response::Response, ApiError> {
    let jsonl = export_format(q.format.as_deref())?;
    let store = store(state)?;
    let mut body = String::new();
    if !jsonl {
        body.push_str(
            "id,tenant_id,kind,reference,to,subject,status,attempts,error,created_at,sent_at\n",
        );
    }
    let mut before = None;
    loop {
        let rows = store
            .list_email_deliveries(&filter, before, EXPORT_PAGE)
            .await
            .map_err(internal)?;
        let last = rows.last().map(|d| d.id);
        let full = rows.len() as i64 == EXPORT_PAGE;
        for d in rows {
            let v = view(d);
            if jsonl {
                body.push_str(&serde_json::to_string(&v).unwrap_or_default());
                body.push('\n');
            } else {
                let opt = |o: &Option<String>| o.clone().unwrap_or_default();
                body.push_str(&csv_line(&[
                    v.id.clone(),
                    opt(&v.tenant_id),
                    v.kind.as_str().to_string(),
                    opt(&v.reference),
                    v.to.clone(),
                    v.subject.clone(),
                    v.status.as_str().to_string(),
                    v.attempts.to_string(),
                    opt(&v.error),
                    v.created_at.clone(),
                    opt(&v.sent_at),
                ]));
            }
        }
        match last.filter(|_| full) {
            Some(id) => before = Some(id),
            None => break,
        }
    }
    Ok(export_response("email-deliveries", jsonl, body))
}

/// GET /system/email/deliveries — every email sent, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/system/email/deliveries",
    tag = "email",
    operation_id = "email_platform_deliveries",
    params(DeliveryQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<DeliveryView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn platform_deliveries(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<DeliveryQuery>,
) -> Result<Json<Page<DeliveryView>>, ApiError> {
    require_platform(&identity)?;
    let filter = filter(&q, platform_scope(&q)?)?;
    Ok(Json(page(&state, &q, filter).await?))
}

/// GET /system/email/deliveries/export — every email the filters match,
/// newest first, as CSV or JSON Lines.
#[utoipa::path(
    get,
    path = "/api/v1/system/email/deliveries/export",
    tag = "email",
    operation_id = "email_platform_deliveries_export",
    params(DeliveryQuery),
    responses(
        (status = 200, description = "The deliveries as CSV or JSON Lines", content_type = "text/csv", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn platform_deliveries_export(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<DeliveryQuery>,
) -> Result<axum::response::Response, ApiError> {
    require_platform(&identity)?;
    let filter = filter(&q, platform_scope(&q)?)?;
    export(&state, &q, filter).await
}

/// GET /email/deliveries — the tenant's emails, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/email/deliveries",
    tag = "email",
    operation_id = "email_deliveries",
    params(DeliveryQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<DeliveryView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn deliveries(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Query(q): Query<DeliveryQuery>,
) -> Result<Json<Page<DeliveryView>>, ApiError> {
    let filter = filter(&q, DeliveryScope::Tenant(tenant.0))?;
    Ok(Json(page(&state, &q, filter).await?))
}

/// GET /email/deliveries/export — the tenant's emails as CSV or JSON Lines.
#[utoipa::path(
    get,
    path = "/api/v1/email/deliveries/export",
    tag = "email",
    operation_id = "email_deliveries_export",
    params(DeliveryQuery),
    responses(
        (status = 200, description = "The deliveries as CSV or JSON Lines", content_type = "text/csv", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn deliveries_export(
    State(state): State<ApiState>,
    tenant: TenantContext,
    Query(q): Query<DeliveryQuery>,
) -> Result<axum::response::Response, ApiError> {
    let filter = filter(&q, DeliveryScope::Tenant(tenant.0))?;
    export(&state, &q, filter).await
}
