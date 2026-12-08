//! The platform's header manipulation rules
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d): what `[core.header_manipulation]
//! rules` (SBC) and `[header_manipulation] rules` (call manager) held. A
//! trunk's `header_rules` names them; each node runs the ones its trunks
//! name while its own `header_manipulation.enabled` is on. A platform
//! administrator's: the SBC and the call manager read them with the trunks,
//! so a change applies within a trunk refresh.

use crate::auth::AuthIdentity;
use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Extension, Json,
};
use fcp_core::header_rules::{
    HmrAction, HmrActionType, HmrCondition, HmrDirection, HmrMessageType, HmrRule, StoredHeaderRule,
};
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
        .ok_or_else(|| ApiError::ServiceUnavailable("header rules are kept in the database".into()))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::Internal(format!("header rules: {e}"))
}

/// A header rule as the API shows it: the rule, the trunks that name it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HeaderRuleResponse {
    pub id: String,
    pub name: String,
    /// Lower runs first.
    pub priority: u32,
    pub enabled: bool,
    pub direction: HmrDirection,
    pub message_type: HmrMessageType,
    /// SIP methods it applies to; empty is every one.
    pub methods: Vec<String>,
    /// All must match for the rule to fire.
    pub conditions: Vec<HmrCondition>,
    /// Run in order when it fires.
    pub actions: Vec<HmrAction>,
    /// The stored trunks (any tenant's or the platform's) that name it.
    pub trunks: Vec<String>,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: u64,
    #[serde(with = "crate::time::epoch_secs")]
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: u64,
}

impl HeaderRuleResponse {
    fn new(stored: StoredHeaderRule, trunks: Vec<String>) -> Self {
        let r = stored.rule;
        Self {
            id: stored.id,
            name: r.name,
            priority: r.priority,
            enabled: r.enabled,
            direction: r.direction,
            message_type: r.message_type,
            methods: r.methods,
            conditions: r.conditions,
            actions: r.actions,
            trunks,
            created_at: secs(stored.created_at),
            updated_at: secs(stored.updated_at),
        }
    }
}

/// A header rule, whole: a `PUT` replaces it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HeaderRuleRequest {
    pub name: String,
    /// Lower runs first, 0 to 10,000. Default 100.
    #[serde(default)]
    pub priority: Option<u32>,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub direction: HmrDirection,
    #[serde(default)]
    pub message_type: HmrMessageType,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub conditions: Vec<HmrCondition>,
    pub actions: Vec<HmrAction>,
}

impl HeaderRuleRequest {
    fn into_rule(self) -> HmrRule {
        HmrRule {
            name: self.name.trim().to_string(),
            priority: self.priority.unwrap_or(100),
            enabled: self.enabled.unwrap_or(true),
            direction: self.direction,
            message_type: self.message_type,
            methods: self
                .methods
                .iter()
                .map(|m| m.trim().to_ascii_uppercase())
                .filter(|m| !m.is_empty())
                .collect(),
            conditions: self.conditions,
            actions: self.actions,
        }
    }
}

/// Everything about `rule` a node would refuse, before it is kept: what
/// [`HmrRule::validate`] checks, every pattern compiled as the engine
/// compiles it, and methods that are tokens.
pub fn check(rule: &HmrRule, context: &str) -> Result<(), String> {
    rule.validate(context)?;
    let name = &rule.name;
    for (j, cond) in rule.conditions.iter().enumerate() {
        regex::Regex::new(&cond.pattern).map_err(|e| {
            format!("{context} {name:?} conditions[{j}]: the pattern does not compile: {e}")
        })?;
    }
    for (j, action) in rule.actions.iter().enumerate() {
        if action.action_type == HmrActionType::Modify {
            if let Some(pattern) = &action.pattern {
                regex::Regex::new(pattern).map_err(|e| {
                    format!("{context} {name:?} actions[{j}]: the pattern does not compile: {e}")
                })?;
            }
        }
    }
    if let Some(m) = rule
        .methods
        .iter()
        .find(|m| !m.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return Err(format!("{context} {name:?}: {m:?} is not a SIP method"));
    }
    Ok(())
}

/// The stored trunks naming each rule, by rule name.
async fn naming(
    storage: &fcp_core::DynStorage,
) -> Result<std::collections::HashMap<String, Vec<String>>, ApiError> {
    let mut by_rule: std::collections::HashMap<String, Vec<String>> = Default::default();
    for trunk in storage.list_all_trunks().await.map_err(internal)? {
        for rule in &trunk.header_rules {
            by_rule
                .entry(rule.clone())
                .or_default()
                .push(trunk.name.clone());
        }
    }
    for trunks in by_rule.values_mut() {
        trunks.sort();
        trunks.dedup();
    }
    Ok(by_rule)
}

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

/// What the trunk refresh listens for (`fcp_sbc_core::HEADER_RULE_ENTITY`).
const ENTITY: &str = "header_rule";

async fn rule_by_id(
    storage: &fcp_core::DynStorage,
    id: &str,
) -> Result<StoredHeaderRule, ApiError> {
    storage
        .get_header_rule(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Header rule {id} not found")))
}

/// Check `rule` and keep it, refusing a name another rule has (409).
async fn save(storage: &fcp_core::DynStorage, stored: &StoredHeaderRule) -> Result<(), ApiError> {
    check(&stored.rule, "header rule").map_err(ApiError::BadRequest)?;
    let taken = storage
        .list_header_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .any(|r| r.id != stored.id && r.rule.name == stored.rule.name);
    if taken {
        return Err(ApiError::Conflict(format!(
            "A header rule named {:?} exists",
            stored.rule.name
        )));
    }
    storage.put_header_rule(stored).await.map_err(internal)
}

/// GET /api/v1/system/header-rules — by priority, then name.
#[utoipa::path(
    get,
    path = "/api/v1/system/header-rules",
    tag = "trunks",
    operation_id = "header_rules_list",
    params(crate::page::PageQuery),
    responses(
        (status = 200, description = "OK", body = crate::page::Page<HeaderRuleResponse>),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn list_header_rules(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    axum::extract::Query(page): axum::extract::Query<crate::page::PageQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut naming = naming(storage).await?;
    let rules: Vec<HeaderRuleResponse> = storage
        .list_header_rules()
        .await
        .map_err(internal)?
        .into_iter()
        .map(|r| {
            let trunks = naming.remove(&r.rule.name).unwrap_or_default();
            HeaderRuleResponse::new(r, trunks)
        })
        .collect();
    Ok(Json(crate::page::paginate(
        rules,
        &page,
        crate::page::Order::Ascending,
        |r| format!("{:05}/{}/{}", r.priority, r.name, r.id),
    )?))
}

/// GET /api/v1/system/header-rules/{id}
#[utoipa::path(
    get,
    path = "/api/v1/system/header-rules/{id}",
    tag = "trunks",
    operation_id = "header_rules_get",
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "OK", body = HeaderRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn get_header_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let rule = rule_by_id(storage, &id).await?;
    let trunks = naming(storage)
        .await?
        .remove(&rule.rule.name)
        .unwrap_or_default();
    Ok(Json(HeaderRuleResponse::new(rule, trunks)))
}

/// POST /api/v1/system/header-rules — 409 when the name is taken.
#[utoipa::path(
    post,
    path = "/api/v1/system/header-rules",
    tag = "trunks",
    operation_id = "header_rules_create",
    request_body = HeaderRuleRequest,
    responses(
        (status = 201, description = "OK", body = HeaderRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn create_header_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Json(req): Json<HeaderRuleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let stored = StoredHeaderRule::new(req.into_rule());
    save(storage, &stored).await?;
    announce(&state, &stored.id).await;
    let trunks = naming(storage)
        .await?
        .remove(&stored.rule.name)
        .unwrap_or_default();
    Ok((
        StatusCode::CREATED,
        Json(HeaderRuleResponse::new(stored, trunks)),
    ))
}

/// PUT /api/v1/system/header-rules/{id} — replaces it whole. A rule a trunk
/// names keeps its name (409): rename it once no trunk names it.
#[utoipa::path(
    put,
    path = "/api/v1/system/header-rules/{id}",
    tag = "trunks",
    operation_id = "header_rules_update",
    params(("id" = String, Path)),
    request_body = HeaderRuleRequest,
    responses(
        (status = 200, description = "OK", body = HeaderRuleResponse),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn update_header_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
    Json(req): Json<HeaderRuleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let mut stored = rule_by_id(storage, &id).await?;
    let rule = req.into_rule();
    let mut naming = naming(storage).await?;
    if rule.name != stored.rule.name {
        if let Some(trunks) = naming.get(&stored.rule.name) {
            return Err(ApiError::Conflict(format!(
                "Header rule {:?} is named by the trunks {}: it keeps its name",
                stored.rule.name,
                trunks.join(", ")
            )));
        }
    }
    stored.rule = rule;
    stored.updated_at = SystemTime::now();
    save(storage, &stored).await?;
    announce(&state, &stored.id).await;
    let trunks = naming.remove(&stored.rule.name).unwrap_or_default();
    Ok(Json(HeaderRuleResponse::new(stored, trunks)))
}

/// DELETE /api/v1/system/header-rules/{id} — 409 while a trunk names it.
#[utoipa::path(
    delete,
    path = "/api/v1/system/header-rules/{id}",
    tag = "trunks",
    operation_id = "header_rules_delete",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = "default", description = "An error", body = crate::error::ErrorResponse),
    ),
)]
pub async fn delete_header_rule(
    State(state): State<ApiState>,
    Extension(identity): Extension<AuthIdentity>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_platform(&identity)?;
    let storage = storage(&state)?;
    let stored = rule_by_id(storage, &id).await?;
    if let Some(trunks) = naming(storage).await?.get(&stored.rule.name) {
        return Err(ApiError::Conflict(format!(
            "Header rule {:?} is named by the trunks {}",
            stored.rule.name,
            trunks.join(", ")
        )));
    }
    storage.delete_header_rule(&id).await.map_err(internal)?;
    announce(&state, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(json: serde_json::Value) -> HmrRule {
        serde_json::from_value::<HeaderRuleRequest>(json)
            .unwrap()
            .into_rule()
    }

    #[test]
    fn a_rule_is_checked_as_a_node_would_compile_it() {
        let ok = request(serde_json::json!({
            "name": " strip ", "methods": ["invite"],
            "conditions": [{"header_name": "From", "pattern": "^<sip:"}],
            "actions": [{"action_type": "Remove", "header_name": "Server"}]
        }));
        assert_eq!(ok.name, "strip");
        assert_eq!(ok.methods, ["INVITE"]);
        assert_eq!((ok.priority, ok.enabled), (100, true));
        assert!(check(&ok, "r").is_ok());
        let mut bad = ok.clone();
        bad.conditions[0].pattern = "(".into();
        assert!(check(&bad, "r").unwrap_err().contains("does not compile"));
        let mut bad = ok.clone();
        bad.methods = vec!["IN VITE".into()];
        assert!(check(&bad, "r").is_err());
        let mut bad = ok;
        bad.actions[0] = HmrAction {
            action_type: HmrActionType::Modify,
            header_name: "To".into(),
            value: Some("x".into()),
            pattern: Some("[".into()),
        };
        assert!(check(&bad, "r").is_err());
    }
}
