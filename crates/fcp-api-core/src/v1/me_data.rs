//! What a user sees of their own calls and of the people they work with
//! (`docs/SOFTPHONE.md` §2.7, phase F4): `GET /me/calls`, their call
//! history, and `GET /me/directory`, the tenant's people and extensions
//! with each one's presence.

use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::auth_session::Me;
use axum::{
    extract::{Query, State},
    response::IntoResponse,
    Json,
};
use fcp_core::legal_hold::{self, SubjectIdentifier};
use fcp_core::storage::{
    CallDetailRecord, CallDisposition, CdrCursor, CdrKind, CdrQuery, CdrStore, CredentialStore,
    ExtensionStore, TenantStore, UserFilter,
};
use serde::{Deserialize, Serialize};
use std::time::UNIX_EPOCH;

macro_rules! require_storage {
    ($state:expr) => {
        $state.storage.as_ref().ok_or_else(|| {
            ApiError::NotFound("Storage is required but not configured".to_string())
        })?
    };
}

fn epoch(t: std::time::SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One of the user's calls, from their side.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MyCallResponse {
    /// The record's id, as `/cdrs` names it.
    pub cdr_id: String,
    pub call_id: String,
    /// `outgoing` when the user placed it, else `incoming`.
    pub direction: &'static str,
    /// The other party's address.
    pub other_party: String,
    pub other_party_name: Option<String>,
    /// `answered`, `busy`, `no_answer`, `failed` or `cancelled`.
    pub disposition: String,
    /// An incoming call nobody answered.
    pub missed: bool,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub start_time: u64,
    #[serde(with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub answer_time: Option<u64>,
    #[serde(with = "crate::time::epoch_secs_opt")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub end_time: Option<u64>,
    /// Talk time, from the answer.
    pub duration_seconds: Option<u64>,
    /// How the call went, when the user's phone reported it
    /// (`docs/CALL_DIAGNOSTICS.md` §2).
    pub quality: Option<crate::v1::call_quality::MyCallQuality>,
}

fn my_call(cdr: CallDetailRecord, outgoing: bool) -> MyCallResponse {
    let disposition = serde_json::to_value(cdr.disposition)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    let (other_party, other_party_name) = if outgoing {
        (cdr.to_uri, cdr.to_display_name)
    } else {
        (cdr.from_uri, cdr.from_display_name)
    };
    MyCallResponse {
        cdr_id: cdr.cdr_id.to_string(),
        call_id: cdr.call_id.to_string(),
        direction: if outgoing { "outgoing" } else { "incoming" },
        other_party,
        other_party_name,
        missed: !outgoing && cdr.disposition != CallDisposition::Answered,
        disposition,
        start_time: epoch(cdr.start_time),
        answer_time: cdr.answer_time.map(epoch),
        end_time: cdr.end_time.map(epoch),
        duration_seconds: cdr.call_duration_ms.map(|ms| ms / 1000),
        quality: None,
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MyCallsQuery {
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    /// Only the incoming calls nobody answered.
    #[serde(default)]
    pub missed: bool,
}

/// GET /me/calls — the user's calls, newest first: the records whose
/// caller or callee is one of their names, extensions, numbers or
/// addresses, as a subject export finds them.
#[utoipa::path(
    get,
    path = "/api/v1/me/calls",
    tag = "self_service",
    operation_id = "self_service_list_my_calls",
    params(MyCallsQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<MyCallResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_my_calls(
    State(state): State<ApiState>,
    Me(claims): Me,
    Query(query): Query<MyCallsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let user = crate::v1::self_service::load_claims_user(storage, &claims, &state).await?;
    let limit = crate::page::PageQuery {
        limit: query.limit,
        cursor: None,
    }
    .limit()?;
    let mut cursor = match &query.cursor {
        Some(c) => Some(
            CdrCursor::decode(&crate::page::decode(c)?)
                .ok_or_else(|| ApiError::BadRequest("Invalid cursor".into()))?,
        ),
        None => None,
    };
    let expansion = legal_hold::expand(
        storage,
        &user.tenant_id,
        &[SubjectIdentifier::User {
            username: user.username.clone(),
        }],
    )
    .await?;
    let keys: Vec<String> = expansion
        .keys()
        .into_iter()
        .filter(|k| !k.starts_with("mailbox:"))
        .collect();
    let matcher = expansion.matcher();

    // The keys find candidates through the index; the matcher keeps the
    // user's own. Read in batches until a page is full or the records end.
    let batch = (limit * 2).max(50);
    let mut calls = Vec::new();
    let mut more = false;
    'read: loop {
        let records = storage
            .query_cdrs(CdrQuery {
                tenant_id: Some(user.tenant_id),
                kind: Some(CdrKind::Call),
                subject_keys: Some(keys.clone()),
                cursor,
                limit: Some(batch),
                ..Default::default()
            })
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let exhausted = records.len() < batch;
        for cdr in records {
            cursor = Some(CdrCursor::after(&cdr));
            let outgoing = matcher.matches(&cdr.from_uri);
            if !outgoing && !matcher.matches(&cdr.to_uri) {
                continue;
            }
            let call = my_call(cdr, outgoing);
            if query.missed && !call.missed {
                continue;
            }
            if calls.len() == limit {
                more = true;
                break 'read;
            }
            calls.push((call, cursor.expect("set above")));
        }
        if exhausted {
            break;
        }
    }
    let next = more
        .then(|| calls.last().map(|(_, c)| c.encode()))
        .flatten();
    // What the user's phones said of these calls: the lowest score each.
    if let Some(quality) = storage.call_quality_store() {
        let ids: Vec<fcp_core::CallId> = calls
            .iter()
            .filter_map(|(c, _)| c.call_id.parse().ok())
            .collect();
        for q in quality.call_qualities_of_user(&user.id, &ids).await? {
            let id = q.call_id.to_string();
            for (call, _) in calls.iter_mut().filter(|(c, _)| c.call_id == id) {
                let worse = call.quality.as_ref().is_none_or(|had| {
                    q.worst_mos() < had.far_mos.map_or(had.mos, |f| f.min(had.mos))
                });
                if worse {
                    call.quality = Some((&q).into());
                }
            }
        }
    }
    Ok(Json(crate::page::Page::new(
        calls.into_iter().map(|(c, _)| c).collect(),
        next,
        None,
    )))
}

/// Someone, or something, in the tenant's directory.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DirectoryEntry {
    /// `user`, or `extension` for one that rings no user (a queue, a
    /// flow, a number).
    pub kind: &'static str,
    /// The user's id; unset for an extension.
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub extension: Option<String>,
    /// What the signed-in user dials to reach them: the extension, or — in
    /// a tenant numbering by location, at another location — the site
    /// prefix, its site code and the extension
    /// (`docs/LOCATION_DIAL_PLANS.md` L3). Unset when there is nothing to
    /// dial, or its location has no site code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dial: Option<String>,
    /// The extension's location's name, numbering by location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub email: Option<String>,
    pub department: Option<String>,
    pub job_title: Option<String>,
    /// What others see of them (`docs/PRESENCE.md`): for a user,
    /// `available`, `away`, `busy`, `dnd`, `ringing`, `on_call` or
    /// `offline`; for an extension, its SIP presence (`open`, `closed`,
    /// `away`, `busy`, `on_the_phone`, `ringing`); unset when nothing is
    /// known.
    pub presence: Option<String>,
    /// A user's own status's label ("WFH").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_label: Option<String>,
    pub presence_note: Option<String>,
    /// A user shown away because their apps say they are idle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub presence_idle: bool,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirectoryQuery {
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    /// A word in a name, username, email or extension.
    pub q: Option<String>,
}

/// GET /me/directory — the tenant's people and the extensions that ring
/// no one person, each with its presence, while the tenant lets its users
/// see them (`directory.visible_to_users`; 403 otherwise). A user taken out
/// of the directory (`directory_listed`) is not among them.
#[utoipa::path(
    get,
    path = "/api/v1/me/directory",
    tag = "self_service",
    operation_id = "self_service_list_directory",
    params(DirectoryQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<DirectoryEntry>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_directory(
    State(state): State<ApiState>,
    Me(claims): Me,
    Query(query): Query<DirectoryQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let storage = require_storage!(state);
    let me = crate::v1::self_service::load_claims_user(storage, &claims, &state).await?;
    let tenant = storage
        .get_tenant(&me.tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Tenant not found".to_string()))?;
    if !tenant.directory.visible_to_users {
        return Err(ApiError::Forbidden(
            "The tenant does not show its directory to its users".to_string(),
        ));
    }

    // Presence by the user part of each address the presence service holds.
    let mut presence = std::collections::HashMap::new();
    if let Some(pm) = &state.presence_manager {
        for p in pm.get_presences_by_tenant(&me.tenant_id) {
            let user_part = p
                .aor
                .trim_start_matches("sips:")
                .trim_start_matches("sip:")
                .split('@')
                .next()
                .unwrap_or_default()
                .to_lowercase();
            let state = serde_json::to_value(p.state)
                .ok()
                .and_then(|v| v.as_str().map(String::from));
            presence.entry(user_part).or_insert((state, p.note));
        }
    }
    let presence_of = |names: &[Option<&str>]| {
        names
            .iter()
            .flatten()
            .find_map(|n| presence.get(&n.to_lowercase()).cloned())
            .unwrap_or((None, None))
    };

    let needle = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let found = |fields: &[Option<&str>]| match &needle {
        None => true,
        Some(n) => fields
            .iter()
            .flatten()
            .any(|f| f.to_lowercase().contains(n.as_str())),
    };

    // A person's presence from the admin's reckoning, where it is kept.
    let people = match &state.people_presence {
        Some(p) => Some(p.tenant_presence(&me.tenant_id).await),
        None => None,
    };
    let extensions = storage
        .list_extensions(&me.tenant_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let numbering = Numbering::read(storage, &me.tenant_id, &extensions, &me).await?;
    let mut entries = Vec::new();
    let users = storage
        .list_users_in_tenant(&me.tenant_id, &UserFilter::default())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    // An unlisted user is left out; they still ring on their extension.
    for u in users
        .iter()
        .filter(|u| u.may_use_services() && u.directory_listed)
    {
        let shown = u.shown_name();
        let fields = [
            Some(u.username.as_str()),
            shown.as_deref(),
            u.email.as_deref(),
            u.extension.as_deref(),
        ];
        if !found(&fields) {
            continue;
        }
        let (state, label, note, idle) = match &people {
            Some(people) => match people.get(&u.id) {
                Some(p) => (
                    Some(p.state.as_str().to_string()),
                    p.label.clone(),
                    p.note.clone(),
                    p.idle,
                ),
                None => (None, None, None, false),
            },
            None => {
                let (state, note) =
                    presence_of(&[Some(u.sip_name()), numbering.watched(u).as_deref()]);
                (state, None, note, false)
            }
        };
        let (dial, location) = numbering.of_user(u);
        entries.push(DirectoryEntry {
            kind: "user",
            user_id: Some(u.id.to_string()),
            username: Some(u.username.clone()),
            display_name: u.shown_name(),
            extension: u.extension.clone(),
            dial,
            location,
            email: u.email.clone(),
            department: u.department.clone(),
            job_title: u.job_title.clone(),
            presence: state,
            presence_label: label,
            presence_note: note,
            presence_idle: idle,
        });
    }
    for x in extensions.iter().filter(|x| x.enabled) {
        if matches!(x.target, fcp_core::ExtensionTarget::User(_)) {
            continue;
        }
        if !found(&[Some(x.number.as_str()), x.description.as_deref()]) {
            continue;
        }
        let (dial, location) = numbering.of(x);
        let watched = numbering.anywhere(x);
        let (state, note) = presence_of(&[watched.as_deref()]);
        entries.push(DirectoryEntry {
            kind: "extension",
            user_id: None,
            username: None,
            display_name: x.description.clone(),
            extension: Some(x.number.clone()),
            dial,
            location,
            email: None,
            department: None,
            job_title: None,
            presence: state,
            presence_label: None,
            presence_note: note,
            presence_idle: false,
        });
    }
    let page = crate::page::PageQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(crate::page::paginate(
        entries,
        &page,
        crate::page::Order::Ascending,
        |e| {
            format!(
                "{}/{}/{}",
                e.display_name
                    .as_deref()
                    .or(e.username.as_deref())
                    .unwrap_or_default()
                    .to_lowercase(),
                e.extension.as_deref().unwrap_or_default(),
                e.user_id.as_deref().unwrap_or_default()
            )
        },
    )?))
}

/// How the directory's numbers are dialed from where the signed-in user
/// is (`docs/LOCATION_DIAL_PLANS.md` L3).
struct Numbering<'a> {
    plan: fcp_core::dial_plan::TenantDialPlan,
    plans: Vec<(fcp_core::LocationId, fcp_core::dial_plan::LocationDialPlan)>,
    names: std::collections::HashMap<fcp_core::LocationId, String>,
    extensions: &'a [fcp_core::Extension],
    here: Option<fcp_core::LocationId>,
}

impl<'a> Numbering<'a> {
    async fn read(
        storage: &fcp_core::DynStorage,
        tenant: &fcp_core::TenantId,
        extensions: &'a [fcp_core::Extension],
        me: &fcp_core::User,
    ) -> Result<Numbering<'a>, ApiError> {
        use fcp_core::storage::SiteLocationStore;
        let internal = |e: anyhow::Error| ApiError::Internal(e.to_string());
        let (plan, plans) = match storage.dial_plan_store() {
            Some(store) => {
                let plan = store.get_tenant_dial_plan(tenant).await.map_err(internal)?;
                let plans = if plan.numbering == fcp_core::dial_plan::Numbering::Location {
                    store
                        .list_location_dial_plans(tenant)
                        .await
                        .map_err(internal)?
                } else {
                    Vec::new()
                };
                (plan, plans)
            }
            None => Default::default(),
        };
        let mut numbering = Numbering {
            plan,
            plans,
            names: Default::default(),
            extensions,
            here: None,
        };
        if numbering.by_location() {
            numbering.names = storage
                .list_locations(tenant)
                .await
                .map_err(internal)?
                .into_iter()
                .map(|l| (l.id, l.name))
                .collect();
            numbering.here = numbering.own(me).map_or(me.location_id, |e| e.location_id);
        }
        Ok(numbering)
    }

    fn by_location(&self) -> bool {
        self.plan.numbering == fcp_core::dial_plan::Numbering::Location
    }

    /// A user's own extension row.
    fn own(&self, user: &fcp_core::User) -> Option<&'a fcp_core::Extension> {
        let number = user.extension.as_deref()?;
        let mine = fcp_core::ExtensionTarget::User(user.id);
        let theirs = || {
            self.extensions
                .iter()
                .filter(|e| e.number == number && e.target == mine)
        };
        theirs()
            .find(|e| e.location_id == user.location_id)
            .or_else(|| theirs().next())
    }

    /// What to dial for `ext` from here, and its location's name.
    fn of(&self, ext: &fcp_core::Extension) -> (Option<String>, Option<String>) {
        if !self.by_location() {
            return (Some(ext.number.clone()), None);
        }
        (
            fcp_core::dial_plan::dial_string(
                &self.plan,
                &self.plans,
                self.here.as_ref(),
                &ext.number,
                ext.location_id.as_ref(),
            ),
            ext.location_id.and_then(|l| self.names.get(&l).cloned()),
        )
    }

    fn of_user(&self, user: &fcp_core::User) -> (Option<String>, Option<String>) {
        match (self.by_location(), self.own(user)) {
            (true, Some(ext)) => self.of(ext),
            (true, None) => (None, None),
            (false, _) => (user.extension.clone(), None),
        }
    }

    /// The name an extension's presence is laid on: its number, or —
    /// numbering by location, at a location — its site code form.
    fn anywhere(&self, ext: &fcp_core::Extension) -> Option<String> {
        if !self.by_location() {
            return Some(ext.number.clone());
        }
        fcp_core::dial_plan::dial_string(
            &self.plan,
            &self.plans,
            None,
            &ext.number,
            ext.location_id.as_ref(),
        )
    }

    fn watched(&self, user: &fcp_core::User) -> Option<String> {
        match (self.by_location(), self.own(user)) {
            (true, Some(ext)) => self.anywhere(ext),
            (true, None) => None,
            (false, _) => user.extension.clone(),
        }
    }
}

/// Put a recording request for `user`, a party to the call, to the node
/// holding it (`docs/RECORD_AND_CONTACTS.md` §2), and answer what it
/// answered without the file's path.
async fn my_recording(
    state: &ApiState,
    claims: &crate::v1::auth_session::Claims,
    call_id: &str,
    action: &'static str,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::StatusCode;

    let storage = require_storage!(state);
    let me = crate::v1::self_service::load_claims_user(storage, claims, state).await?;
    if !me.media_preferences.record_on_demand {
        return Err(ApiError::Forbidden(
            "Recording calls is not turned on for this user".to_string(),
        ));
    }
    let supervisor = state.call_supervisor.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("no call manager can be reached".to_string())
    })?;
    let (status, body) = supervisor
        .supervise(
            me.tenant_id,
            call_id,
            crate::SupervisionRequest::Control {
                action,
                body: serde_json::json!({ "for_user": me.id }),
            },
        )
        .await
        .map_err(ApiError::ServiceUnavailable)?;
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    if !status.is_success() {
        let error = crate::error::ErrorResponse::from_upstream(status, &body);
        return Ok((status, Json(error)).into_response());
    }
    let mut answer: crate::v1::media::RecordingResponse = serde_json::from_value(body)
        .map_err(|e| ApiError::Internal(format!("the node's answer did not parse: {e}")))?;
    answer.path = None;
    Ok((status, Json(answer)).into_response())
}

/// POST /me/calls/:call_id/recording/start — record a call the user is on,
/// when an administrator lets them (`record_on_demand`; 403 otherwise).
/// The tenant's consent announcement plays to both parties first; this
/// returns once the recorder runs. 404 for a call that is not theirs, 409
/// when it is not anchored or already recorded.
#[utoipa::path(
    post,
    path = "/api/v1/me/calls/{call_id}/recording/start",
    tag = "self_service",
    operation_id = "self_service_start_my_recording",
    params(("call_id" = String, Path, description = "FCP's id for the call (`X-FCP-Call-Id`)")),
    responses(
        (status = 200, description = "Recording", body = crate::v1::media::RecordingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn start_my_recording(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Path(call_id): axum::extract::Path<String>,
) -> Result<axum::response::Response, ApiError> {
    my_recording(&state, &claims, &call_id, "recording/start").await
}

/// POST /me/calls/:call_id/recording/stop — stop a recording the user
/// started on demand. Any other recording of the call goes on (409).
#[utoipa::path(
    post,
    path = "/api/v1/me/calls/{call_id}/recording/stop",
    tag = "self_service",
    operation_id = "self_service_stop_my_recording",
    params(("call_id" = String, Path, description = "FCP's id for the call (`X-FCP-Call-Id`)")),
    responses(
        (status = 200, description = "Stopped", body = crate::v1::media::RecordingResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn stop_my_recording(
    State(state): State<ApiState>,
    Me(claims): Me,
    axum::extract::Path(call_id): axum::extract::Path<String>,
) -> Result<axum::response::Response, ApiError> {
    my_recording(&state, &claims, &call_id, "recording/stop").await
}
