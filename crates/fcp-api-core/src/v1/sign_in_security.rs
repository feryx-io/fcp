//! Sign-in security (`docs/SIGN_IN_SECURITY.md` S2): the platform's limits
//! on SIP authentication failures and web sign-in, the SIP sources blocked
//! now across the cluster and their history, allow and deny rules, and the
//! accounts locked now. Platform administrators only.
//!
//! The settings and rules are kept in Postgres and handed to every node
//! through the admin's Redis ([`SignInSecurityHub`]); without one they are
//! kept, and nodes keep their configured limits.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::page::{Page, PageQuery};
use crate::state::ApiState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use fcp_core::sign_in_security::{
    unix, BlockReason, LockoutKind, RuleAction, SignInSecuritySettings, SignInSecurityStore,
    SipBlockSettings, SourceRule, StoredRule, WebLockoutSettings, ACCESS_RULE_SERVICES,
};
use fcp_events::{PlatformEvent, SystemEvent};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How the admin reaches every node's block table (its Redis).
#[async_trait::async_trait]
pub trait SignInSecurityHub: Send + Sync {
    /// Hand the limits to every node.
    async fn publish_settings(&self, sip: &SipBlockSettings) -> Result<(), String>;
    /// Hand the rules in force to every node.
    async fn publish_rules(&self, rules: &[SourceRule]) -> Result<(), String>;
    /// Lift a source's block on every node.
    async fn unblock(&self, source: IpAddr) -> Result<(), String>;
    /// The sources blocked now across the cluster, with each block's end
    /// (unix seconds).
    async fn blocked(&self) -> Result<Vec<(IpAddr, u64)>, String>;
}

fn require_platform(identity: &AuthIdentity) -> Result<(), ApiError> {
    if identity.is_platform_admin() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("Platform admin access required".into()))
    }
}

fn store(state: &ApiState) -> Result<&Arc<dyn SignInSecurityStore>, ApiError> {
    state
        .storage
        .as_ref()
        .and_then(|s| s.sign_in_security_store())
        .ok_or_else(|| ApiError::ServiceUnavailable("Sign-in security is not stored here".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(e.to_string())
}

fn rfc3339(secs: u64) -> String {
    crate::time::format_system_time(UNIX_EPOCH + Duration::from_secs(secs))
}

/// The settings in force: stored, else the defaults with the configured
/// web lockout.
pub async fn current(state: &ApiState) -> Result<SignInSecuritySettings, ApiError> {
    if let Some(stored) = store(state)?
        .get_sign_in_security()
        .await
        .map_err(internal)?
    {
        return Ok(stored);
    }
    Ok(SignInSecuritySettings {
        sip: SipBlockSettings::default(),
        web: WebLockoutSettings {
            max_failed_attempts: state.security_policy.max_failed_attempts,
            lockout_secs: state.security_policy.lockout_duration_secs,
            ..WebLockoutSettings::default()
        },
    })
}

/// The rules still in force, for the nodes.
async fn rules_in_force(state: &ApiState) -> Result<Vec<SourceRule>, ApiError> {
    let now = SystemTime::now();
    Ok(store(state)?
        .list_source_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .filter(StoredRule::is_sign_in)
        .map(|r| r.rule)
        .filter(|r| r.expires_at.is_none_or(|end| unix(now) < end))
        .collect())
}

/// Hand the stored settings and rules to every node (the admin at start).
pub async fn publish_all(state: &ApiState) -> Result<(), ApiError> {
    let settings = current(state).await?;
    *state.web_lockout.write().unwrap_or_else(|e| e.into_inner()) = Some(settings.web.clone());
    if let Some(hub) = &state.sign_in_hub {
        hub.publish_settings(&settings.sip)
            .await
            .map_err(ApiError::Internal)?;
        hub.publish_rules(&rules_in_force(state).await?)
            .await
            .map_err(ApiError::Internal)?;
    }
    Ok(())
}

/// A source blocked `settings.deny_after_blocks` times within the repeat
/// window is given a deny rule for `deny_secs` (`docs/SIGN_IN_SECURITY.md`
/// §2.1), unless a rule names it already. Asked by the admin as it records
/// each block (`block`, just recorded); the blocks counted are the history's,
/// every node's and every site's, back to the window's start or the last
/// one lifted by hand. Returns the rule made and the blocks counted; the
/// caller hands the rules to the nodes.
pub async fn deny_if_repeated(
    store: &dyn SignInSecurityStore,
    settings: &SipBlockSettings,
    block: &fcp_core::sign_in_security::BlockRecord,
) -> anyhow::Result<Option<(StoredRule, u32)>> {
    // An address no trunk names may be a carrier missing from its trunk:
    // its blocks escalate but never become a rule (§2.3), and they do not
    // count toward another reason's deny.
    if settings.deny_after_blocks == 0 || block.reason == BlockReason::NoTrunk {
        return Ok(None);
    }
    let since = block.at.saturating_sub(settings.repeat_window_secs);
    let source = block.source.to_string();
    let recent = store
        .list_blocks(Some(&source), None, settings.deny_after_blocks as i64 * 4)
        .await?;
    let blocks = recent
        .iter()
        .take_while(|b| b.record.at >= since && b.unblocked_at.is_none())
        .filter(|b| b.record.reason != BlockReason::NoTrunk)
        .count() as u32;
    if !settings.denies_after(blocks) {
        return Ok(None);
    }
    let now = SystemTime::now();
    let rules = store.list_source_rules().await?;
    if rules
        .iter()
        .filter(|r| r.is_sign_in())
        .any(|r| r.rule.matches(block.source, now))
    {
        // Denied already, or allowed by someone who meant it.
        return Ok(None);
    }
    let made = unix(now);
    let hours = settings.repeat_window_secs / 3600;
    let rule = StoredRule {
        id: uuid::Uuid::new_v4(),
        rule: SourceRule {
            network: ipnetwork::IpNetwork::from(block.source),
            action: RuleAction::Deny,
            expires_at: Some(made + settings.deny_secs),
        },
        note: Some(
            format!(
                "Automatic: blocked {blocks} times within {hours} h (usernames tried: {})",
                if block.usernames.is_empty() {
                    "none given".to_string()
                } else {
                    block.usernames.join(", ")
                }
            )
            .chars()
            .take(500)
            .collect(),
        ),
        created_by: Some(fcp_core::sign_in_security::AUTOMATIC_RULE_MAKER.to_string()),
        created_at: made,
        service: None,
    };
    store.put_source_rule(&rule).await?;
    Ok(Some((rule, blocks)))
}

// ── Settings ───────────────────────────────────────────────────────────────

/// GET /system/sign-in-security
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security",
    tag = "sign-in-security",
    operation_id = "sign_in_security_get",
    responses(
        (status = 200, description = "OK", body = SignInSecuritySettings),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<SignInSecuritySettings>, ApiError> {
    require_platform(&identity)?;
    Ok(Json(current(&state).await?))
}

/// PUT /system/sign-in-security — every node takes the SIP limits within a
/// few seconds, keeping its blocks; the web lockout applies to the next
/// sign-in.
#[utoipa::path(
    put,
    path = "/api/v1/system/sign-in-security",
    tag = "sign-in-security",
    operation_id = "sign_in_security_put",
    request_body = SignInSecuritySettings,
    responses(
        (status = 200, description = "OK", body = SignInSecuritySettings),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn put_settings(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(settings): Json<SignInSecuritySettings>,
) -> Result<Json<SignInSecuritySettings>, ApiError> {
    require_platform(&identity)?;
    settings.sip.validate().map_err(ApiError::BadRequest)?;
    settings.web.validate().map_err(ApiError::BadRequest)?;
    store(&state)?
        .put_sign_in_security(&settings, Some(&identity.actor()))
        .await
        .map_err(internal)?;
    *state.web_lockout.write().unwrap_or_else(|e| e.into_inner()) = Some(settings.web.clone());
    if let Some(hub) = &state.sign_in_hub {
        hub.publish_settings(&settings.sip)
            .await
            .map_err(ApiError::Internal)?;
    }
    Ok(Json(settings))
}

// ── Blocks ─────────────────────────────────────────────────────────────────

/// A block, now or in the history.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockView {
    /// `sipblk-<n>` for a recorded block; the address for one not recorded
    /// yet.
    pub id: String,
    pub source: String,
    /// The node that made it (its service id), when recorded.
    pub node: Option<String>,
    pub site_id: Option<String>,
    pub failures: Option<u32>,
    /// The distinct usernames tried, most recent last.
    pub usernames: Vec<String>,
    pub realm: Option<String>,
    pub blocked_at: Option<String>,
    pub until: String,
    /// Seconds left, for a block running now.
    pub secs_left: Option<u64>,
    pub unblocked_at: Option<String>,
    pub unblocked_by: Option<String>,
    /// Blocks of this source within the repeat window before this one; each
    /// doubled the block when escalating.
    pub repeat: u32,
    /// Why it was blocked: wrong credentials, or challenges it never
    /// answered (`failures` then counts those).
    pub reason: fcp_core::sign_in_security::BlockReason,
    /// The allow or deny rule naming this source now, if there is one: a
    /// deny before an allow.
    pub rule: Option<RuleCover>,
}

/// A rule that names a block's source.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RuleCover {
    /// `siprule-<uuid>`.
    pub id: String,
    pub network: String,
    pub action: RuleAction,
}

/// The rule in force that names `source`, a deny before an allow.
fn cover(rules: &[StoredRule], source: &str, now: SystemTime) -> Option<RuleCover> {
    let ip: IpAddr = source.parse().ok()?;
    let mut matching = rules.iter().filter(|r| r.rule.matches(ip, now));
    let mut found = None;
    for r in matching.by_ref() {
        let hit = RuleCover {
            id: format!("siprule-{}", r.id),
            network: r.rule.network.to_string(),
            action: r.rule.action,
        };
        if r.rule.action == RuleAction::Deny {
            return Some(hit);
        }
        found.get_or_insert(hit);
    }
    found
}

/// Fill in each view's covering rule.
async fn with_rules(state: &ApiState, views: &mut [BlockView]) -> Result<(), ApiError> {
    let rules: Vec<StoredRule> = store(state)?
        .list_source_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .filter(StoredRule::is_sign_in)
        .collect();
    let now = SystemTime::now();
    for v in views {
        v.rule = cover(&rules, &v.source, now);
    }
    Ok(())
}

fn view(b: fcp_core::sign_in_security::RecordedBlock, now: u64) -> BlockView {
    BlockView {
        id: format!("sipblk-{}", b.id),
        source: b.record.source.to_string(),
        node: Some(b.record.node),
        site_id: b.site_id,
        failures: Some(b.record.failures),
        usernames: b.record.usernames,
        realm: b.record.realm,
        blocked_at: Some(rfc3339(b.record.at)),
        until: rfc3339(b.record.until),
        secs_left: (b.unblocked_at.is_none() && b.record.until > now).then(|| b.record.until - now),
        unblocked_at: b.unblocked_at.map(rfc3339),
        unblocked_by: b.unblocked_by,
        repeat: b.record.repeat,
        reason: b.record.reason,
        rule: None,
    }
}

/// GET /system/sign-in-security/blocked — the sources refused now on every
/// node, each with what its block's record says.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/blocked",
    tag = "sign-in-security",
    operation_id = "sign_in_security_blocked",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<BlockView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn blocked(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<BlockView>>, ApiError> {
    require_platform(&identity)?;
    let now = unix(SystemTime::now());
    let mut views = Vec::new();
    if let Some(hub) = &state.sign_in_hub {
        let store = store(&state)?;
        for (source, until) in hub.blocked().await.map_err(ApiError::Internal)? {
            let latest = store
                .list_blocks(Some(&source.to_string()), None, 1)
                .await
                .map_err(internal)?
                .into_iter()
                .next();
            views.push(match latest {
                Some(b) => {
                    let mut v = view(b, now);
                    v.until = rfc3339(until);
                    v.secs_left = Some(until.saturating_sub(now));
                    v
                }
                None => BlockView {
                    id: source.to_string(),
                    source: source.to_string(),
                    node: None,
                    site_id: None,
                    failures: None,
                    usernames: Vec::new(),
                    realm: None,
                    blocked_at: None,
                    until: rfc3339(until),
                    secs_left: Some(until.saturating_sub(now)),
                    unblocked_at: None,
                    unblocked_by: None,
                    repeat: 0,
                    reason: Default::default(),
                    rule: None,
                },
            });
        }
    }
    with_rules(&state, &mut views).await?;
    crate::page::paginate(views, &page, crate::page::Order::Ascending, |v| {
        v.source.clone()
    })
    .map(Json)
}

/// DELETE /system/sign-in-security/blocked/{source} — lifted on every node.
#[utoipa::path(
    delete,
    path = "/api/v1/system/sign-in-security/blocked/{source}",
    tag = "sign-in-security",
    operation_id = "sign_in_security_unblock",
    params(("source" = String, Path, description = "The blocked address")),
    responses(
        (status = 204, description = "Lifted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn unblock(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(source): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    let ip: IpAddr = source
        .parse()
        .map_err(|_| ApiError::BadRequest(format!("{source:?} is not an address")))?;
    if let Some(hub) = &state.sign_in_hub {
        hub.unblock(ip).await.map_err(ApiError::Internal)?;
    }
    store(&state)?
        .mark_unblocked(&ip.to_string(), Some(&identity.actor()))
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The addresses a trunk's hosts name: literal addresses as written, names
/// as they resolve now (best effort, two seconds).
async fn trunk_addresses(hosts: &[String]) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for host in hosts {
        let host = host.trim();
        // `[v6]:port`, `v6`, `v4:port`, `name:port`, `name`.
        let bare = if let Some(rest) = host.strip_prefix('[') {
            rest.split(']').next().unwrap_or(rest)
        } else if host.matches(':').count() == 1 {
            host.split(':').next().unwrap_or(host)
        } else {
            host
        };
        if let Ok(ip) = bare.parse::<IpAddr>() {
            out.push(ip);
            continue;
        }
        if bare.is_empty() {
            continue;
        }
        if let Ok(Ok(found)) = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::lookup_host((bare, 5060)),
        )
        .await
        {
            out.extend(found.map(|a| a.ip()));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// A trunk was saved naming `hosts`: lift any block on their addresses,
/// since a carrier refused while its address was missing is now admitted
/// (§2.3). Best effort; the trunk is saved whatever happens here.
pub async fn lift_for_trunk(state: &ApiState, hosts: &[String], actor: &str) {
    let Some(hub) = &state.sign_in_hub else {
        return;
    };
    let Ok(blocked) = hub.blocked().await else {
        return;
    };
    if blocked.is_empty() {
        return;
    }
    for ip in trunk_addresses(hosts).await {
        if !blocked.iter().any(|(b, _)| *b == ip) {
            continue;
        }
        if let Err(e) = hub.unblock(ip).await {
            tracing::warn!(source = %ip, error = %e, "Could not lift a trunk address's block");
            continue;
        }
        if let Some(store) = state
            .storage
            .as_ref()
            .and_then(|s| s.sign_in_security_store())
        {
            let _ = store.mark_unblocked(&ip.to_string(), Some(actor)).await;
        }
        tracing::info!(source = %ip, "A block was lifted: a trunk now names the address");
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// One address's blocks.
    pub source: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

/// GET /system/sign-in-security/history — past and running blocks, newest
/// first, kept 90 days.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/history",
    tag = "sign-in-security",
    operation_id = "sign_in_security_history",
    params(HistoryQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<BlockView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn history(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<Page<BlockView>>, ApiError> {
    require_platform(&identity)?;
    let limit = PageQuery {
        limit: q.limit,
        cursor: None,
    }
    .limit()?;
    let before = match q.cursor.as_deref() {
        None => None,
        Some(c) => Some(
            c.strip_prefix("sipblk-")
                .and_then(|n| n.parse::<i64>().ok())
                .ok_or_else(|| ApiError::BadRequest("cursor is not one this list gave".into()))?,
        ),
    };
    let source = q.source.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let mut rows = store(&state)?
        .list_blocks(source, before, limit as i64 + 1)
        .await
        .map_err(internal)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let now = unix(SystemTime::now());
    let mut data: Vec<BlockView> = rows.into_iter().map(|b| view(b, now)).collect();
    with_rules(&state, &mut data).await?;
    let next_cursor = more.then(|| data.last().map(|v| v.id.clone())).flatten();
    let total = store(&state)?
        .count_blocks(source)
        .await
        .map_err(internal)?;
    Ok(Json(Page {
        data,
        next_cursor,
        total: Some(total),
    }))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryExportQuery {
    /// One address's blocks.
    pub source: Option<String>,
    /// `csv` (the default) or `jsonl`.
    pub format: Option<String>,
}

/// Rows read per query while exporting.
pub(crate) const EXPORT_PAGE: i64 = 1000;

pub(crate) fn export_format(format: Option<&str>) -> Result<bool, ApiError> {
    match format.unwrap_or("csv") {
        "csv" => Ok(false),
        "jsonl" => Ok(true),
        other => Err(ApiError::BadRequest(format!(
            "format is csv or jsonl, not {other}"
        ))),
    }
}

/// A CSV field, quoted when it must be.
fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

pub(crate) fn csv_line(fields: &[String]) -> String {
    let mut line = fields
        .iter()
        .map(|f| csv_field(f))
        .collect::<Vec<_>>()
        .join(",");
    line.push('\n');
    line
}

pub(crate) fn export_response(name: &str, jsonl: bool, body: String) -> axum::response::Response {
    use axum::http::header;
    use axum::response::IntoResponse;
    let (content_type, extension) = if jsonl {
        ("application/x-ndjson", "jsonl")
    } else {
        ("text/csv; charset=utf-8", "csv")
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}.{extension}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response()
}

/// GET /system/sign-in-security/history/export — every block the history
/// holds (90 days), newest first, as CSV or JSON Lines.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/history/export",
    tag = "sign-in-security",
    operation_id = "sign_in_security_history_export",
    params(HistoryExportQuery),
    responses(
        (status = 200, description = "The blocks as CSV or JSON Lines", content_type = "text/csv", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn history_export(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<HistoryExportQuery>,
) -> Result<axum::response::Response, ApiError> {
    require_platform(&identity)?;
    let jsonl = export_format(q.format.as_deref())?;
    let source = q.source.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let store = store(&state)?;
    let now = unix(SystemTime::now());
    let mut body = String::new();
    if !jsonl {
        body.push_str(
            "id,source,reason,node,site_id,failures,usernames,realm,blocked_at,until,repeat,unblocked_at,unblocked_by\n",
        );
    }
    let mut before = None;
    loop {
        let rows = store
            .list_blocks(source, before, EXPORT_PAGE)
            .await
            .map_err(internal)?;
        let last = rows.last().map(|b| b.id);
        let full = rows.len() as i64 == EXPORT_PAGE;
        for b in rows {
            let v = view(b, now);
            if jsonl {
                body.push_str(&serde_json::to_string(&v).unwrap_or_default());
                body.push('\n');
            } else {
                let opt = |o: &Option<String>| o.clone().unwrap_or_default();
                body.push_str(&csv_line(&[
                    v.id.clone(),
                    v.source.clone(),
                    v.reason.as_str().to_string(),
                    opt(&v.node),
                    opt(&v.site_id),
                    v.failures.map(|f| f.to_string()).unwrap_or_default(),
                    v.usernames.join(" "),
                    opt(&v.realm),
                    opt(&v.blocked_at),
                    v.until.clone(),
                    v.repeat.to_string(),
                    opt(&v.unblocked_at),
                    opt(&v.unblocked_by),
                ]));
            }
        }
        match last.filter(|_| full) {
            Some(id) => before = Some(id),
            None => break,
        }
    }
    Ok(export_response("sign-in-blocks", jsonl, body))
}

// ── Rules ──────────────────────────────────────────────────────────────────

/// An allow or deny rule.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RuleView {
    /// `siprule-<uuid>`.
    pub id: String,
    /// An address or a network (CIDR).
    pub network: String,
    pub action: RuleAction,
    pub note: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    /// RFC 3339; none is permanent.
    pub expires_at: Option<String>,
    /// Whether it applies now.
    pub active: bool,
    /// The service whose SIP port it is an access rule for (`sbc`,
    /// `call-manager`); none is a sign-in rule.
    pub service: Option<String>,
}

/// A rule as made or changed.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct RuleRequest {
    pub network: String,
    pub action: RuleAction,
    #[serde(default)]
    pub note: Option<String>,
    /// RFC 3339; none is permanent.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// `sbc` or `call-manager` for an access rule at that service's SIP
    /// port: a deny refuses the address there, an allow only admits it.
    /// None (the default) is a sign-in rule: a deny blocks, an allow
    /// exempts from blocking, at every node.
    #[serde(default)]
    pub service: Option<String>,
}

fn rule_view(r: StoredRule) -> RuleView {
    let now = unix(SystemTime::now());
    RuleView {
        id: format!("siprule-{}", r.id),
        network: r.rule.network.to_string(),
        action: r.rule.action,
        note: r.note,
        created_by: r.created_by,
        created_at: rfc3339(r.created_at),
        expires_at: r.rule.expires_at.map(rfc3339),
        active: r.rule.expires_at.is_none_or(|end| now < end),
        service: r.service,
    }
}

fn rule_id(id: &str) -> Result<uuid::Uuid, ApiError> {
    id.strip_prefix("siprule-")
        .unwrap_or(id)
        .parse()
        .map_err(|_| ApiError::NotFound(format!("Rule {id} not found")))
}

/// The service a request names, checked.
fn service_from(service: Option<&str>) -> Result<Option<String>, ApiError> {
    match service.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if ACCESS_RULE_SERVICES.contains(&s) => Ok(Some(s.to_string())),
        Some(s) => Err(ApiError::BadRequest(format!(
            "service {s:?} is not one with access rules ({})",
            ACCESS_RULE_SERVICES.join(", ")
        ))),
    }
}

/// Tell the nodes their access rules changed
/// (`docs/CONFIGURATION_IN_DATABASE.md` C9d2).
pub async fn announce_access_rules(state: &ApiState, id: &str) {
    let _ = state
        .event_bus
        .publish(PlatformEvent::System(SystemEvent::ConfigChanged {
            entity_type: fcp_sip::access_rules::ENTITY.to_string(),
            entity_id: id.to_string(),
            tenant_id: fcp_core::TenantId::nil(),
            timestamp: SystemTime::now(),
        }))
        .await;
}

fn rule_from(req: RuleRequest) -> Result<(SourceRule, Option<String>), ApiError> {
    let network: ipnetwork::IpNetwork = req.network.trim().parse().map_err(|_| {
        ApiError::BadRequest(format!(
            "{:?} is not an address or a network (CIDR)",
            req.network
        ))
    })?;
    let expires_at = match req.expires_at.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(t) => {
            let t = chrono::DateTime::parse_from_rfc3339(t)
                .map_err(|_| ApiError::BadRequest("expires_at is RFC 3339".into()))?;
            Some(t.timestamp().max(0) as u64)
        }
    };
    let note = req
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if note.as_ref().is_some_and(|n| n.len() > 500) {
        return Err(ApiError::BadRequest(
            "a note is at most 500 characters".into(),
        ));
    }
    Ok((
        SourceRule {
            network,
            action: req.action,
            expires_at,
        },
        note,
    ))
}

async fn republish_rules(state: &ApiState) -> Result<(), ApiError> {
    if let Some(hub) = &state.sign_in_hub {
        hub.publish_rules(&rules_in_force(state).await?)
            .await
            .map_err(ApiError::Internal)?;
    }
    Ok(())
}

/// GET /system/sign-in-security/rules
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/rules",
    tag = "sign-in-security",
    operation_id = "sign_in_security_rules",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<RuleView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_rules(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<RuleView>>, ApiError> {
    require_platform(&identity)?;
    let rules: Vec<RuleView> = store(&state)?
        .list_source_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .map(rule_view)
        .collect();
    crate::page::paginate(rules, &page, crate::page::Order::Ascending, |r| {
        r.id.clone()
    })
    .map(Json)
}

/// POST /system/sign-in-security/rules
#[utoipa::path(
    post,
    path = "/api/v1/system/sign-in-security/rules",
    tag = "sign-in-security",
    operation_id = "sign_in_security_create_rule",
    request_body = RuleRequest,
    responses(
        (status = 201, description = "Made", body = RuleView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<RuleRequest>,
) -> Result<(StatusCode, Json<RuleView>), ApiError> {
    require_platform(&identity)?;
    let service = service_from(req.service.as_deref())?;
    let (rule, note) = rule_from(req)?;
    let stored = StoredRule {
        id: uuid::Uuid::new_v4(),
        rule,
        note,
        created_by: Some(identity.actor()),
        created_at: unix(SystemTime::now()),
        service,
    };
    store(&state)?
        .put_source_rule(&stored)
        .await
        .map_err(internal)?;
    if stored.service.is_some() {
        announce_access_rules(&state, &format!("siprule-{}", stored.id)).await;
    } else {
        republish_rules(&state).await?;
    }
    Ok((StatusCode::CREATED, Json(rule_view(stored))))
}

/// PUT /system/sign-in-security/rules/{id}
#[utoipa::path(
    put,
    path = "/api/v1/system/sign-in-security/rules/{id}",
    tag = "sign-in-security",
    operation_id = "sign_in_security_update_rule",
    params(("id" = String, Path, description = "The rule")),
    request_body = RuleRequest,
    responses(
        (status = 200, description = "OK", body = RuleView),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<RuleRequest>,
) -> Result<Json<RuleView>, ApiError> {
    require_platform(&identity)?;
    let id = rule_id(&id)?;
    let existing = store(&state)?
        .list_source_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| ApiError::NotFound(format!("Rule siprule-{id} not found")))?;
    let service = service_from(req.service.as_deref())?;
    let (rule, note) = rule_from(req)?;
    let was_access = existing.service.is_some();
    let stored = StoredRule {
        rule,
        note,
        service,
        ..existing
    };
    store(&state)?
        .put_source_rule(&stored)
        .await
        .map_err(internal)?;
    if was_access || stored.service.is_some() {
        announce_access_rules(&state, &format!("siprule-{}", stored.id)).await;
    }
    if !was_access || stored.service.is_none() {
        republish_rules(&state).await?;
    }
    Ok(Json(rule_view(stored)))
}

/// DELETE /system/sign-in-security/rules/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/system/sign-in-security/rules/{id}",
    tag = "sign-in-security",
    operation_id = "sign_in_security_delete_rule",
    params(("id" = String, Path, description = "The rule")),
    responses(
        (status = 204, description = "Removed"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    let id = rule_id(&id)?;
    let access = store(&state)?
        .list_source_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .any(|r| r.id == id && r.service.is_some());
    if !store(&state)?
        .delete_source_rule(&id)
        .await
        .map_err(internal)?
    {
        return Err(ApiError::NotFound(format!("Rule siprule-{id} not found")));
    }
    if access {
        announce_access_rules(&state, &format!("siprule-{id}")).await;
    } else {
        republish_rules(&state).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ── Locked accounts ────────────────────────────────────────────────────────

/// An account locked for failing web sign-in.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LockedAccount {
    pub user_id: String,
    pub username: String,
    pub tenant_id: String,
    pub failed_attempts: i32,
    /// RFC 3339.
    pub locked_until: String,
    /// The addresses the failures that locked it came from, most recent
    /// last.
    pub source_ips: Vec<String>,
}

/// GET /system/sign-in-security/locked-accounts — every tenant's accounts
/// locked now; `POST /users/{username}/unlock` lifts one.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/locked-accounts",
    tag = "sign-in-security",
    operation_id = "sign_in_security_locked_accounts",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<LockedAccount>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn locked_accounts(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<LockedAccount>>, ApiError> {
    use fcp_core::storage::CredentialStore;
    require_platform(&identity)?;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("No storage".into()))?;
    let now = SystemTime::now();
    let mut locked: Vec<LockedAccount> = storage
        .list_users()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .into_iter()
        .filter_map(|u| {
            let until = u.account_locked_until.filter(|t| *t > now)?;
            Some(LockedAccount {
                user_id: u.id.to_string(),
                username: u.username.clone(),
                tenant_id: u.tenant_id.to_string(),
                failed_attempts: u.failed_login_attempts,
                locked_until: crate::time::format_system_time(until),
                source_ips: crate::v1::sign_in_sources::name_sources(
                    Some(&u.tenant_id),
                    &u.username,
                ),
            })
        })
        .collect();
    // An admin restarted since has the addresses only in the lockout's row.
    if let Ok(store) = store(&state) {
        for account in locked.iter_mut().filter(|a| a.source_ips.is_empty()) {
            if let Ok(rows) = store
                .list_lockouts(Some(LockoutKind::Account), Some(&account.username), None, 5)
                .await
            {
                if let Some(row) = rows.into_iter().find(|r| {
                    r.record.tenant_id.map(|t| t.to_string()).as_deref() == Some(&account.tenant_id)
                }) {
                    account.source_ips = row.record.source_ips;
                }
            }
        }
    }
    crate::page::paginate(locked, &page, crate::page::Order::Ascending, |a| {
        a.user_id.clone()
    })
    .map(Json)
}

// ── Lockouts (`docs/SIGN_IN_SECURITY.md` §2.4) ────────────────────────────

/// A web sign-in lockout as kept.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LockoutView {
    /// `lockout-<n>`.
    pub id: String,
    pub kind: LockoutKind,
    pub tenant_id: Option<String>,
    pub user_id: Option<String>,
    /// The name locked (accounts and unknown names).
    pub username: Option<String>,
    /// The addresses the failures came from, most recent last.
    pub source_ips: Vec<String>,
    /// For an address, the names it tried.
    pub usernames: Vec<String>,
    pub attempts: u32,
    pub locked_at: String,
    /// None: until someone unlocks it (a PIN policy's `lockout_secs` of 0).
    pub locked_until: Option<String>,
    /// Running now: not run out and not lifted.
    pub running: bool,
    /// Seconds left, for a lockout running now with an end.
    pub secs_left: Option<u64>,
    pub unlocked_at: Option<String>,
    pub unlocked_by: Option<String>,
    /// The site it happened at, for one shipped up its link.
    pub site_id: Option<String>,
}

fn lockout_view(l: fcp_core::sign_in_security::RecordedLockout, now: u64) -> LockoutView {
    let r = l.record;
    LockoutView {
        id: format!("lockout-{}", l.id),
        kind: r.kind,
        tenant_id: r.tenant_id.map(|t| t.to_string()),
        user_id: r
            .user_id
            .map(|u| fcp_core::UserId::from_uuid(u).to_string()),
        username: r.username,
        source_ips: r.source_ips,
        usernames: r.usernames,
        attempts: r.attempts,
        locked_at: rfc3339(r.locked_at),
        locked_until: r.locked_until.map(rfc3339),
        running: l.unlocked_at.is_none() && r.locked_until.is_none_or(|until| until > now),
        secs_left: r
            .locked_until
            .filter(|until| l.unlocked_at.is_none() && *until > now)
            .map(|until| until - now),
        unlocked_at: l.unlocked_at.map(rfc3339),
        unlocked_by: l.unlocked_by,
        site_id: l.site_id,
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LockoutQuery {
    /// `account`, `unknown_account`, `source`, `voicemail_pin` or
    /// `hoteling_pin`.
    pub kind: Option<String>,
    /// One name (any case) or one address.
    pub subject: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    /// For the export: `csv` (the default) or `jsonl`.
    pub format: Option<String>,
}

fn lockout_kind(kind: Option<&str>) -> Result<Option<LockoutKind>, ApiError> {
    match kind.map(str::trim).filter(|k| !k.is_empty()) {
        None => Ok(None),
        Some(k) => LockoutKind::parse(k).map(Some).ok_or_else(|| {
            ApiError::BadRequest(
                "kind is account, unknown_account, source, voicemail_pin or hoteling_pin".into(),
            )
        }),
    }
}

/// GET /system/sign-in-security/lockouts — every web sign-in lockout kept
/// (90 days), newest first.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/lockouts",
    tag = "sign-in-security",
    operation_id = "sign_in_security_lockouts",
    params(LockoutQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<LockoutView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn lockouts(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<LockoutQuery>,
) -> Result<Json<Page<LockoutView>>, ApiError> {
    require_platform(&identity)?;
    let kind = lockout_kind(q.kind.as_deref())?;
    let subject = q
        .subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = PageQuery {
        limit: q.limit,
        cursor: None,
    }
    .limit()?;
    let before = match q.cursor.as_deref() {
        None => None,
        Some(c) => Some(
            c.strip_prefix("lockout-")
                .and_then(|n| n.parse::<i64>().ok())
                .ok_or_else(|| ApiError::BadRequest("cursor is not one this list gave".into()))?,
        ),
    };
    let store = store(&state)?;
    let mut rows = store
        .list_lockouts(kind, subject, before, limit as i64 + 1)
        .await
        .map_err(internal)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let now = unix(SystemTime::now());
    let data: Vec<LockoutView> = rows.into_iter().map(|l| lockout_view(l, now)).collect();
    let next_cursor = more.then(|| data.last().map(|v| v.id.clone())).flatten();
    let total = store
        .count_lockouts(kind, subject)
        .await
        .map_err(internal)?;
    Ok(Json(Page {
        data,
        next_cursor,
        total: Some(total),
    }))
}

/// GET /system/sign-in-security/lockouts/export — every lockout the
/// filters match, newest first, as CSV or JSON Lines.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/lockouts/export",
    tag = "sign-in-security",
    operation_id = "sign_in_security_lockouts_export",
    params(LockoutQuery),
    responses(
        (status = 200, description = "The lockouts as CSV or JSON Lines", content_type = "text/csv", body = String),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn lockouts_export(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(q): Query<LockoutQuery>,
) -> Result<axum::response::Response, ApiError> {
    require_platform(&identity)?;
    let jsonl = export_format(q.format.as_deref())?;
    let kind = lockout_kind(q.kind.as_deref())?;
    let subject = q
        .subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let store = store(&state)?;
    let now = unix(SystemTime::now());
    let mut body = String::new();
    if !jsonl {
        body.push_str(
            "id,kind,tenant_id,username,source_ips,usernames_tried,attempts,locked_at,locked_until,unlocked_at,unlocked_by,site_id\n",
        );
    }
    let mut before = None;
    loop {
        let rows = store
            .list_lockouts(kind, subject, before, EXPORT_PAGE)
            .await
            .map_err(internal)?;
        let last = rows.last().map(|l| l.id);
        let full = rows.len() as i64 == EXPORT_PAGE;
        for l in rows {
            let v = lockout_view(l, now);
            if jsonl {
                body.push_str(&serde_json::to_string(&v).unwrap_or_default());
                body.push('\n');
            } else {
                let opt = |o: &Option<String>| o.clone().unwrap_or_default();
                body.push_str(&csv_line(&[
                    v.id.clone(),
                    v.kind.as_str().to_string(),
                    opt(&v.tenant_id),
                    opt(&v.username),
                    v.source_ips.join(" "),
                    v.usernames.join(" "),
                    v.attempts.to_string(),
                    v.locked_at.clone(),
                    opt(&v.locked_until),
                    opt(&v.unlocked_at),
                    opt(&v.unlocked_by),
                    opt(&v.site_id),
                ]));
            }
        }
        match last.filter(|_| full) {
            Some(id) => before = Some(id),
            None => break,
        }
    }
    Ok(export_response("sign-in-lockouts", jsonl, body))
}

/// An account's, a name's or an address's lockouts taken together.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LockoutSummaryView {
    pub kind: LockoutKind,
    pub tenant_id: Option<String>,
    /// The name (lower-cased) or the address.
    pub subject: String,
    /// How many times it was locked in the history kept (90 days).
    pub times: u64,
    pub last_locked_at: String,
    /// Every address its failures came from.
    pub source_ips: Vec<String>,
    /// For an address, every name it tried.
    pub usernames: Vec<String>,
}

/// GET /system/sign-in-security/lockouts/summary — lockouts taken together
/// by what was locked, most recently locked first. The cursor is
/// `lsum-<offset>`.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/lockouts/summary",
    tag = "sign-in-security",
    operation_id = "sign_in_security_lockout_summary",
    params(PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<LockoutSummaryView>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn lockout_summary(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Page<LockoutSummaryView>>, ApiError> {
    require_platform(&identity)?;
    let limit = page.limit()?;
    let offset = match page.cursor.as_deref() {
        None => 0,
        Some(c) => c
            .strip_prefix("lsum-")
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| *n >= 0)
            .ok_or_else(|| ApiError::BadRequest("cursor is not one this list gave".into()))?,
    };
    let store = store(&state)?;
    let mut rows = store
        .lockout_summary(offset, limit as i64 + 1)
        .await
        .map_err(internal)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next_cursor = more.then(|| format!("lsum-{}", offset + limit as i64));
    let data = rows
        .into_iter()
        .map(|r| LockoutSummaryView {
            kind: r.kind,
            tenant_id: r.tenant_id.map(|t| t.to_string()),
            subject: r.subject,
            times: r.times,
            last_locked_at: rfc3339(r.last_locked_at),
            source_ips: r.source_ips,
            usernames: r.usernames,
        })
        .collect();
    let total = store.count_lockout_summary().await.map_err(internal)?;
    Ok(Json(Page {
        data,
        next_cursor,
        total: Some(total),
    }))
}

// ── Addresses blocked from web sign-in ─────────────────────────────────────

/// An address refused web sign-in now for failing too often.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockedWebSource {
    pub source: String,
    pub failures: u32,
    /// The names it tried, most recent last.
    pub usernames: Vec<String>,
    pub until: String,
    pub secs_left: u64,
}

/// GET /system/sign-in-security/web-sources — the addresses refused web
/// sign-in now by this admin; `DELETE …/web-sources/{source}` lifts one.
#[utoipa::path(
    get,
    path = "/api/v1/system/sign-in-security/web-sources",
    tag = "sign-in-security",
    operation_id = "sign_in_security_web_sources",
    responses(
        (status = 200, description = "OK", body = crate::page::Page<BlockedWebSource>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn web_sources(
    Extension(identity): Extension<AuthIdentity>,
) -> Result<Json<Page<BlockedWebSource>>, ApiError> {
    require_platform(&identity)?;
    let now = SystemTime::now();
    let data: Vec<BlockedWebSource> = crate::v1::sign_in_sources::blocked(now)
        .into_iter()
        .map(|b| BlockedWebSource {
            source: b.ip,
            failures: b.failures,
            usernames: b.usernames,
            until: crate::time::format_system_time(b.until),
            secs_left: b
                .until
                .duration_since(now)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        })
        .collect();
    let total = data.len() as u64;
    Ok(Json(Page {
        data,
        next_cursor: None,
        total: Some(total),
    }))
}

/// DELETE /system/sign-in-security/web-sources/{source} — let an address
/// sign in again.
#[utoipa::path(
    delete,
    path = "/api/v1/system/sign-in-security/web-sources/{source}",
    tag = "sign-in-security",
    operation_id = "sign_in_security_unblock_web_source",
    params(("source" = String, Path)),
    responses(
        (status = 204, description = "Done"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn unblock_web_source(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(source): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_platform(&identity)?;
    let ip: IpAddr = source
        .trim()
        .parse()
        .map_err(|_| ApiError::BadRequest(format!("{source} is not an address")))?;
    let ip = ip.to_string();
    if !crate::v1::sign_in_sources::unblock(&ip, SystemTime::now()) {
        return Err(ApiError::NotFound(format!("{ip} is not blocked")));
    }
    let actor = identity.actor();
    if let Ok(store) = store(&state) {
        let _ = store
            .mark_lockout_lifted(LockoutKind::Source, None, &ip, Some(&actor))
            .await;
    }
    tracing::info!(source = %ip, by = %actor, "An address may sign in again");
    Ok(StatusCode::NO_CONTENT)
}
